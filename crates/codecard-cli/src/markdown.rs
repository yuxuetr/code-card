//! Markdown / Slidev / Marp / DioxusPress fenced `codecard` pipeline (`codecard md`).
//!
//! Scans `.md` / `.mdx` documents for fenced ` ```codecard ` blocks, validates every IR
//! payload, incrementally renders deterministic assets (`svg`, `png`, `svg-anim`, `apng`,
//! `html-player` iframe) with optional light/dark `dual-theme` `<picture>` output (skipping
//! unchanged byte writes), and maintains idempotent `<!-- codecard:rendered ... -->` blocks.
//!
//! `--check` provides a zero-write CI freshness gate that fails if any rendered asset or
//! Markdown link/embed is missing, stale, or fails validation.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use clap::{Args, ValueEnum};
use codecard_core::animate::{
  CompiledStoryboard, DEFAULT_FRAME_BATCH_SIZE, build_storyboard, export_animated_svg, export_apng,
};
use codecard_core::export::html_player::{HtmlPlayerOptions, export_storyboard_html_player};
use codecard_core::ir::{Document, ThemePreset};
use codecard_core::lint::validate_document;
use codecard_core::render::{SvgTarget, render_document_step_png, render_document_step_svg};
use codecard_core::text::{TextEngine, TextRenderMode};
use serde::Serialize;
use serde_json::json;

use crate::format_report_human;
use crate::mcp::write_file_creating_parents;

const MARKER_PREFIX: &str = "<!-- codecard:rendered ";
const MARKER_END: &str = "<!-- /codecard:rendered -->";

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum MdAssetFormat {
  Svg,
  Png,
  #[value(name = "svg-anim")]
  SvgAnim,
  Apng,
  #[value(name = "html-player")]
  HtmlPlayer,
}

impl MdAssetFormat {
  #[must_use]
  pub const fn ext(self) -> &'static str {
    match self {
      Self::Svg | Self::SvgAnim => "svg",
      Self::Png => "png",
      Self::Apng => "apng",
      Self::HtmlPlayer => "html",
    }
  }

  #[must_use]
  pub fn parse_str(raw: &str) -> Option<Self> {
    match raw.trim().to_ascii_lowercase().as_str() {
      "svg" => Some(Self::Svg),
      "png" => Some(Self::Png),
      "svg-anim" | "animated-svg" => Some(Self::SvgAnim),
      "apng" => Some(Self::Apng),
      "html-player" | "html" => Some(Self::HtmlPlayer),
      _ => None,
    }
  }
}

#[derive(Debug, Args)]
pub struct MdArgs {
  /// One or more `.md` / `.mdx` files or directories to scan recursively.
  #[arg(required = true)]
  pub paths: Vec<PathBuf>,
  /// Write rendered assets and update Markdown `<!-- codecard:rendered -->` links in-place.
  #[arg(long)]
  pub write: bool,
  /// CI freshness gate: exit non-zero if any block fails lint or any asset/link is stale.
  #[arg(long)]
  pub check: bool,
  /// Relative asset output directory next to each Markdown file (default `codecards`).
  #[arg(long, default_value = "codecards")]
  pub assets_dir: String,
  /// Default output format for blocks without an explicit `format=` fence attribute.
  #[arg(long, value_enum, default_value_t = MdAssetFormat::Svg)]
  pub format: MdAssetFormat,
  /// Render light + dark asset pairs and emit `<picture>` with `prefers-color-scheme: dark`.
  #[arg(long)]
  pub dual_theme: bool,
  /// Theme preset used for the light asset when `dual-theme` is active (default `github-light`).
  #[arg(long, default_value = "github-light")]
  pub light_theme: String,
  /// Theme preset used for the dark asset when `dual-theme` is active (default `tokyo-night`).
  #[arg(long, default_value = "tokyo-night")]
  pub dark_theme: String,
  /// PNG / APNG scale factor (default `2.0` for PNG; clamped <= 1.5 for APNG unless overridden).
  #[arg(long, default_value_t = 2.0)]
  pub scale: f32,
  /// Export assets only without inserting or modifying Markdown image/embed links.
  #[arg(long)]
  pub assets_only: bool,
  /// Fail when any block emits lint warnings (in addition to errors).
  #[arg(long)]
  pub strict: bool,
  /// Emit machine-readable JSON summary.
  #[arg(long)]
  pub json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedBlock {
  start_line: usize,
  fence_end_line: usize,
  marker_end_line: Option<usize>,
  body: String,
  out_attr: Option<String>,
  format_attr: Option<MdAssetFormat>,
  scale_attr: Option<String>,
  fps_attr: Option<u16>,
  height_attr: Option<u32>,
  step_attr: usize,
  dual_theme_attr: Option<bool>,
  light_theme_attr: Option<String>,
  dark_theme_attr: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct BlockOutcome {
  file: String,
  line: usize,
  slug: String,
  asset_path: String,
  #[serde(skip_serializing_if = "Vec::is_empty")]
  asset_paths: Vec<String>,
  status: String,
  #[serde(skip_serializing_if = "Option::is_none")]
  message: Option<String>,
}

struct RenderedPayload {
  bytes: Vec<u8>,
  canvas_w: f32,
  canvas_h: f32,
}

/// Runs `codecard md` in either `--write` or `--check` mode.
pub fn run_md(
  args: MdArgs,
  theme_policy: crate::ThemePolicy,
  engine: &mut TextEngine,
) -> Result<Option<String>, String> {
  if !args.write && !args.check {
    return Err(
      "specify either `--write` (render & update) or `--check` (CI freshness gate)".to_owned(),
    );
  }
  if args.write && args.check {
    return Err("cannot pass both `--write` and `--check` at the same time".to_owned());
  }

  let default_light = ThemePreset::parse(&args.light_theme)
    .ok_or_else(|| format!("unknown `--light-theme` preset '{}'", args.light_theme))?;
  let default_dark = ThemePreset::parse(&args.dark_theme)
    .ok_or_else(|| format!("unknown `--dark-theme` preset '{}'", args.dark_theme))?;

  let files = collect_markdown_files(&args.paths)?;
  if files.is_empty() {
    return Err("no `.md` or `.mdx` files found in the provided paths".to_owned());
  }

  let mut outcomes: Vec<BlockOutcome> = Vec::new();
  let mut updated_assets = 0usize;
  let mut skipped_assets = 0usize;
  let mut updated_docs = 0usize;
  let mut stale_or_errors = 0usize;

  for md_path in &files {
    let raw = fs::read_to_string(md_path)
      .map_err(|e| format!("failed to read '{}': {e}", md_path.display()))?;
    let blocks = parse_codecard_blocks(&raw);
    if blocks.is_empty() {
      continue;
    }

    let parent_dir = md_path.parent().unwrap_or_else(|| Path::new("."));
    let mut rendered_replacements: Vec<(usize, Option<usize>, String)> = Vec::new();
    let mut used_rel_paths = BTreeSet::new();

    for (block_idx, block) in blocks.iter().enumerate() {
      let doc = match Document::parse_with_diagnostics(&block.body) {
        Ok(mut doc) => {
          theme_policy.apply(&mut doc, &block.body);
          doc
        }
        Err(report) => {
          stale_or_errors += 1;
          outcomes.push(BlockOutcome {
            file: md_path.display().to_string(),
            line: block.start_line,
            slug: format!("block-{}", block_idx + 1),
            asset_path: String::new(),
            asset_paths: Vec::new(),
            status: "error".to_owned(),
            message: Some(format_report_human(&report)),
          });
          continue;
        }
      };

      let fmt = block.format_attr.unwrap_or(args.format);
      let explicit_scale = block
        .scale_attr
        .as_deref()
        .and_then(|s| s.parse::<f32>().ok());
      let scale = explicit_scale
        .unwrap_or(if fmt == MdAssetFormat::Apng {
          args.scale.min(1.5)
        } else {
          args.scale
        })
        .clamp(0.5, 4.0);
      let dual_theme =
        block.dual_theme_attr.unwrap_or(args.dual_theme) && fmt != MdAssetFormat::HtmlPlayer;

      // Resolve light/dark presets if dual-theme is active.
      let light_preset = match block.light_theme_attr.as_deref() {
        Some(raw_p) => match ThemePreset::parse(raw_p) {
          Some(p) => p,
          None => {
            stale_or_errors += 1;
            outcomes.push(BlockOutcome {
              file: md_path.display().to_string(),
              line: block.start_line,
              slug: doc.meta.slug,
              asset_path: String::new(),
              asset_paths: Vec::new(),
              status: "error".to_owned(),
              message: Some(format!("unknown fence `light=` theme preset '{raw_p}'")),
            });
            continue;
          }
        },
        None => default_light,
      };
      let dark_preset = match block.dark_theme_attr.as_deref() {
        Some(raw_p) => match ThemePreset::parse(raw_p) {
          Some(p) => p,
          None => {
            stale_or_errors += 1;
            outcomes.push(BlockOutcome {
              file: md_path.display().to_string(),
              line: block.start_line,
              slug: doc.meta.slug,
              asset_path: String::new(),
              asset_paths: Vec::new(),
              status: "error".to_owned(),
              message: Some(format!("unknown fence `dark=` theme preset '{raw_p}'")),
            });
            continue;
          }
        },
        None => default_dark,
      };

      // Build list of `(rel_path, bytes)` outputs + expected Markdown marker block.
      let mut outputs: Vec<(String, Vec<u8>)> = Vec::new();
      let alt = sanitize_alt(&doc.effective_alt());
      let title_attr = sanitize_html_attr(&doc.meta.title);

      let expected_marker = if dual_theme {
        let mut light_doc = doc.clone();
        light_doc.theme.preset = light_preset;
        let mut dark_doc = doc.clone();
        dark_doc.theme.preset = dark_preset;

        let light_rep = validate_document(&light_doc, engine);
        if !light_rep.ok || (args.strict && light_rep.warning_count > 0) {
          stale_or_errors += 1;
          outcomes.push(BlockOutcome {
            file: md_path.display().to_string(),
            line: block.start_line,
            slug: doc.meta.slug,
            asset_path: String::new(),
            asset_paths: Vec::new(),
            status: "error".to_owned(),
            message: Some(format!(
              "light theme ({}) validation failed:\n{}",
              light_preset.id(),
              format_report_human(&light_rep)
            )),
          });
          continue;
        }
        let dark_rep = validate_document(&dark_doc, engine);
        if !dark_rep.ok || (args.strict && dark_rep.warning_count > 0) {
          stale_or_errors += 1;
          outcomes.push(BlockOutcome {
            file: md_path.display().to_string(),
            line: block.start_line,
            slug: doc.meta.slug,
            asset_path: String::new(),
            asset_paths: Vec::new(),
            status: "error".to_owned(),
            message: Some(format!(
              "dark theme ({}) validation failed:\n{}",
              dark_preset.id(),
              format_report_human(&dark_rep)
            )),
          });
          continue;
        }

        let (rel_light, rel_dark) = resolve_dual_theme_rel_paths(
          block.out_attr.as_deref(),
          &args.assets_dir,
          &doc.meta.slug,
          fmt.ext(),
          &mut used_rel_paths,
        );
        let light_payload = render_block_payload(&light_doc, fmt, block, scale, engine)?;
        let dark_payload = render_block_payload(&dark_doc, fmt, block, scale, engine)?;
        outputs.push((rel_light.clone(), light_payload.bytes));
        outputs.push((rel_dark.clone(), dark_payload.bytes));

        format!(
          "{MARKER_PREFIX}{rel_light} {rel_dark} -->\n<picture>\n  <source media=\"(prefers-color-scheme: dark)\" srcset=\"{rel_dark}\">\n  <img alt=\"{}\" src=\"{rel_light}\">\n</picture>\n{MARKER_END}",
          sanitize_html_attr(&alt)
        )
      } else {
        let report = validate_document(&doc, engine);
        if !report.ok || (args.strict && report.warning_count > 0) {
          stale_or_errors += 1;
          outcomes.push(BlockOutcome {
            file: md_path.display().to_string(),
            line: block.start_line,
            slug: doc.meta.slug.clone(),
            asset_path: String::new(),
            asset_paths: Vec::new(),
            status: "error".to_owned(),
            message: Some(format_report_human(&report)),
          });
          continue;
        }

        let rel_asset = resolve_asset_rel_path(
          block.out_attr.as_deref(),
          &args.assets_dir,
          &doc.meta.slug,
          fmt.ext(),
          &mut used_rel_paths,
        );
        let payload = render_block_payload(&doc, fmt, block, scale, engine)?;
        outputs.push((rel_asset.clone(), payload.bytes));

        if fmt == MdAssetFormat::HtmlPlayer {
          let w_int = payload.canvas_w.round().max(320.0) as u32;
          let h_int = payload.canvas_h.round().max(240.0) as u32;
          let min_h = block.height_attr.unwrap_or(420);
          format!(
            "{MARKER_PREFIX}{rel_asset} -->\n<iframe src=\"{rel_asset}\" title=\"{title_attr}\" width=\"100%\" style=\"aspect-ratio: {w_int} / {h_int}; min-height: {min_h}px; border: 0; border-radius: 12px;\" loading=\"lazy\"></iframe>\n{MARKER_END}"
          )
        } else {
          format!("{MARKER_PREFIX}{rel_asset} -->\n![{alt}]({rel_asset})\n{MARKER_END}")
        }
      };

      let primary_path = outputs.first().map(|(p, _)| p.clone()).unwrap_or_default();
      let all_rel_paths: Vec<String> = outputs.iter().map(|(p, _)| p.clone()).collect();

      let mut all_assets_match = true;
      let mut any_written = false;
      for (rel_path, bytes) in &outputs {
        let abs_asset = parent_dir.join(rel_path);
        let existing_bytes = fs::read(&abs_asset).ok();
        let matches = existing_bytes
          .as_deref()
          .is_some_and(|disk| disk == bytes.as_slice());
        if !matches {
          all_assets_match = false;
        }
        if args.write {
          if matches {
            skipped_assets += 1;
          } else {
            write_file_creating_parents(&abs_asset, bytes)?;
            updated_assets += 1;
            any_written = true;
          }
        }
      }

      if args.check {
        let md_link_ok = if args.assets_only {
          true
        } else {
          existing_marker_matches(&raw, block, &expected_marker)
        };
        if all_assets_match && md_link_ok {
          skipped_assets += outputs.len();
          outcomes.push(BlockOutcome {
            file: md_path.display().to_string(),
            line: block.start_line,
            slug: doc.meta.slug,
            asset_path: primary_path,
            asset_paths: all_rel_paths,
            status: "fresh".to_owned(),
            message: None,
          });
        } else {
          stale_or_errors += 1;
          let reason = if !all_assets_match && !md_link_ok {
            "rendered asset(s) and Markdown block are stale or missing"
          } else if !all_assets_match {
            "rendered asset(s) are stale or missing"
          } else {
            "Markdown `<!-- codecard:rendered -->` block is missing or stale"
          };
          outcomes.push(BlockOutcome {
            file: md_path.display().to_string(),
            line: block.start_line,
            slug: doc.meta.slug,
            asset_path: primary_path,
            asset_paths: all_rel_paths,
            status: "stale".to_owned(),
            message: Some(format!(
              "{reason}; run `codecard md --write {}`",
              md_path.display()
            )),
          });
        }
      } else {
        if !args.assets_only {
          rendered_replacements.push((
            block.fence_end_line,
            block.marker_end_line,
            expected_marker,
          ));
        }
        outcomes.push(BlockOutcome {
          file: md_path.display().to_string(),
          line: block.start_line,
          slug: doc.meta.slug,
          asset_path: primary_path,
          asset_paths: all_rel_paths,
          status: if any_written { "written" } else { "unchanged" }.to_owned(),
          message: None,
        });
      }
    }

    if args.write && !args.assets_only && !rendered_replacements.is_empty() {
      let next_md = apply_marker_replacements(&raw, &rendered_replacements);
      if next_md != raw {
        fs::write(md_path, next_md.as_bytes())
          .map_err(|e| format!("failed to update '{}': {e}", md_path.display()))?;
        updated_docs += 1;
      }
    }
  }

  let ok = stale_or_errors == 0;
  let payload = json!({
    "ok": ok,
    "mode": if args.check { "check" } else { "write" },
    "files_scanned": files.len(),
    "blocks_found": outcomes.len(),
    "updated_assets": updated_assets,
    "skipped_assets": skipped_assets,
    "updated_docs": updated_docs,
    "stale_or_errors": stale_or_errors,
    "blocks": outcomes,
  });

  let formatted = if args.json {
    serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?
  } else {
    let mut lines = vec![format!(
      "codecard md ({}): {} file(s), {} block(s), {} updated, {} unchanged/fresh, {} doc(s) rewritten, {} error/stale",
      if args.check { "check" } else { "write" },
      files.len(),
      outcomes.len(),
      updated_assets,
      skipped_assets,
      updated_docs,
      stale_or_errors
    )];
    for item in &outcomes {
      if let Some(ref msg) = item.message {
        lines.push(format!(
          "  [{}] {}:{} ({}): {msg}",
          item.status, item.file, item.line, item.slug
        ));
      }
    }
    lines.join("\n")
  };

  if ok {
    Ok(Some(formatted))
  } else {
    Err(formatted)
  }
}

fn render_block_payload(
  doc: &Document,
  fmt: MdAssetFormat,
  block: &ParsedBlock,
  scale: f32,
  engine: &mut TextEngine,
) -> Result<RenderedPayload, String> {
  match fmt {
    MdAssetFormat::Svg => {
      let svg = render_document_step_svg(doc, block.step_attr, engine, SvgTarget::Web)
        .map_err(|e| e.to_string())?;
      Ok(RenderedPayload {
        bytes: svg.into_bytes(),
        canvas_w: 1280.0,
        canvas_h: 720.0,
      })
    }
    MdAssetFormat::Png => {
      let png =
        render_document_step_png(doc, block.step_attr, engine, scale).map_err(|e| e.to_string())?;
      Ok(RenderedPayload {
        bytes: png,
        canvas_w: 1280.0,
        canvas_h: 720.0,
      })
    }
    MdAssetFormat::SvgAnim => {
      let sb =
        build_storyboard(doc, engine, TextRenderMode::BrowserClean).map_err(|e| e.to_string())?;
      let svg = export_animated_svg(&sb);
      Ok(RenderedPayload {
        bytes: svg.into_bytes(),
        canvas_w: sb.canvas_width,
        canvas_h: sb.canvas_height,
      })
    }
    MdAssetFormat::Apng => {
      let sb =
        build_storyboard(doc, engine, TextRenderMode::UsvgExact).map_err(|e| e.to_string())?;
      let canvas_w = sb.canvas_width;
      let canvas_h = sb.canvas_height;
      let compiled = CompiledStoryboard::compile(sb);
      let fps = block.fps_attr.unwrap_or(15).clamp(5, 30);
      let apng = export_apng(
        &compiled,
        engine.usvg_fontdb(),
        Some(fps),
        scale,
        DEFAULT_FRAME_BATCH_SIZE,
        0,
      )
      .map_err(|e| e.to_string())?;
      Ok(RenderedPayload {
        bytes: apng.bytes,
        canvas_w,
        canvas_h,
      })
    }
    MdAssetFormat::HtmlPlayer => {
      let sb =
        build_storyboard(doc, engine, TextRenderMode::BrowserClean).map_err(|e| e.to_string())?;
      let canvas_w = sb.canvas_width;
      let canvas_h = sb.canvas_height;
      let html = export_storyboard_html_player(
        doc,
        &sb,
        &HtmlPlayerOptions {
          embed: true,
          initial_step: block.step_attr,
          autoplay: false,
        },
      )
      .map_err(|e| e.to_string())?;
      Ok(RenderedPayload {
        bytes: html.into_bytes(),
        canvas_w,
        canvas_h,
      })
    }
  }
}

fn collect_markdown_files(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
  let mut out = Vec::new();
  for p in paths {
    if !p.exists() {
      return Err(format!("path does not exist: '{}'", p.display()));
    }
    if p.is_file() {
      if is_markdown_path(p) {
        out.push(p.clone());
      }
    } else if p.is_dir() {
      walk_dir_md(p, &mut out)?;
    }
  }
  out.sort();
  out.dedup();
  Ok(out)
}

fn walk_dir_md(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
  let mut entries: Vec<_> = fs::read_dir(dir)
    .map_err(|e| format!("failed to read directory '{}': {e}", dir.display()))?
    .filter_map(Result::ok)
    .map(|e| e.path())
    .collect();
  entries.sort();

  for path in entries {
    if let Some(name) = path.file_name().and_then(|s| s.to_str())
      && matches!(name, ".git" | "node_modules" | "target" | ".target")
    {
      continue;
    }
    if path.is_dir() {
      walk_dir_md(&path, out)?;
    } else if is_markdown_path(&path) {
      out.push(path);
    }
  }
  Ok(())
}

fn is_markdown_path(path: &Path) -> bool {
  path
    .extension()
    .and_then(|e| e.to_str())
    .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("mdx"))
}

fn parse_codecard_blocks(markdown: &str) -> Vec<ParsedBlock> {
  let lines: Vec<&str> = markdown.lines().collect();
  let mut blocks = Vec::new();
  let mut i = 0usize;

  while i < lines.len() {
    let trimmed = lines[i].trim_start();
    if let Some((fence_ch, fence_len, info)) = parse_fence_open(trimmed)
      && is_codecard_info(info)
    {
      let start_line = i + 1;
      let attrs = parse_fence_attrs(info);
      let mut body_lines = Vec::new();
      let mut j = i + 1;
      let mut closed = false;
      while j < lines.len() {
        if is_fence_close(lines[j].trim_start(), fence_ch, fence_len) {
          closed = true;
          break;
        }
        body_lines.push(lines[j]);
        j += 1;
      }
      if closed {
        let fence_end_line = j; // 0-based index of closing fence line
        let marker_end_line = detect_following_marker(&lines, fence_end_line);
        blocks.push(ParsedBlock {
          start_line,
          fence_end_line,
          marker_end_line,
          body: body_lines.join("\n"),
          out_attr: attrs.out,
          format_attr: attrs.format,
          scale_attr: attrs.scale,
          fps_attr: attrs.fps,
          height_attr: attrs.height,
          step_attr: attrs.step,
          dual_theme_attr: attrs.dual_theme,
          light_theme_attr: attrs.light_theme,
          dark_theme_attr: attrs.dark_theme,
        });
        i = marker_end_line.unwrap_or(fence_end_line) + 1;
        continue;
      }
    }
    i += 1;
  }

  blocks
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize, &str)> {
  let first = trimmed.chars().next()?;
  if first != '`' && first != '~' {
    return None;
  }
  let count = trimmed.chars().take_while(|&c| c == first).count();
  if count < 3 {
    return None;
  }
  let info = trimmed[count..].trim();
  Some((first, count, info))
}

fn is_fence_close(trimmed: &str, ch: char, min_len: usize) -> bool {
  let count = trimmed.chars().take_while(|&c| c == ch).count();
  count >= min_len && trimmed[count..].trim().is_empty()
}

fn is_codecard_info(info: &str) -> bool {
  let first_tok = info.split_whitespace().next().unwrap_or("");
  first_tok.eq_ignore_ascii_case("codecard")
}

#[derive(Default)]
struct FenceAttrs {
  out: Option<String>,
  format: Option<MdAssetFormat>,
  scale: Option<String>,
  fps: Option<u16>,
  height: Option<u32>,
  step: usize,
  dual_theme: Option<bool>,
  light_theme: Option<String>,
  dark_theme: Option<String>,
}

fn parse_fence_attrs(info: &str) -> FenceAttrs {
  let mut attrs = FenceAttrs::default();
  for token in info.split_whitespace().skip(1) {
    if token.eq_ignore_ascii_case("dual-theme") {
      attrs.dual_theme = Some(true);
      continue;
    }
    let Some((k, raw_v)) = token.split_once('=') else {
      continue;
    };
    let val = raw_v.trim_matches('"').trim_matches('\'');
    match k {
      "out" if !val.is_empty() => attrs.out = Some(val.to_owned()),
      "format" => {
        if let Some(fmt) = MdAssetFormat::parse_str(val) {
          attrs.format = Some(fmt);
        }
      }
      "scale" if !val.is_empty() => attrs.scale = Some(val.to_owned()),
      "fps" => {
        if let Ok(v) = val.parse::<u16>() {
          attrs.fps = Some(v);
        }
      }
      "height" => {
        if let Ok(h) = val.parse::<u32>()
          && (180..=2000).contains(&h)
        {
          attrs.height = Some(h);
        }
      }
      "step" => {
        if let Ok(s) = val.parse::<usize>() {
          attrs.step = s;
        }
      }
      "dual-theme" => {
        if val.eq_ignore_ascii_case("true") || val == "1" {
          attrs.dual_theme = Some(true);
        } else if val.eq_ignore_ascii_case("false") || val == "0" {
          attrs.dual_theme = Some(false);
        }
      }
      "light" | "light-theme" if !val.is_empty() => {
        attrs.dual_theme = Some(true);
        attrs.light_theme = Some(val.to_owned());
      }
      "dark" | "dark-theme" if !val.is_empty() => {
        attrs.dual_theme = Some(true);
        attrs.dark_theme = Some(val.to_owned());
      }
      _ => {}
    }
  }
  attrs
}

fn detect_following_marker(lines: &[&str], fence_end_line: usize) -> Option<usize> {
  let mut k = fence_end_line + 1;
  while k < lines.len() && lines[k].trim().is_empty() {
    k += 1;
  }
  if k >= lines.len() || !lines[k].trim().starts_with(MARKER_PREFIX) {
    return None;
  }
  let mut end = k + 1;
  while end < lines.len() {
    if lines[end].trim() == MARKER_END {
      return Some(end);
    }
    end += 1;
  }
  None
}

fn existing_marker_matches(raw: &str, block: &ParsedBlock, expected_marker: &str) -> bool {
  let Some(end_idx) = block.marker_end_line else {
    return false;
  };
  let lines: Vec<&str> = raw.lines().collect();
  let mut start_idx = block.fence_end_line + 1;
  while start_idx <= end_idx && lines[start_idx].trim().is_empty() {
    start_idx += 1;
  }
  if start_idx > end_idx {
    return false;
  }
  let current = lines[start_idx..=end_idx].join("\n");
  current == expected_marker
}

fn apply_marker_replacements(raw: &str, replacements: &[(usize, Option<usize>, String)]) -> String {
  let trailing_newline = raw.ends_with('\n');
  let lines: Vec<&str> = raw.lines().collect();
  let mut out: Vec<String> = Vec::with_capacity(lines.len() + replacements.len() * 6);
  let mut cursor = 0usize;

  for (fence_end, marker_end, marker_block) in replacements {
    while cursor <= *fence_end && cursor < lines.len() {
      out.push(lines[cursor].to_owned());
      cursor += 1;
    }
    out.push(String::new());
    for ml in marker_block.lines() {
      out.push(ml.to_owned());
    }
    if let Some(m_end) = marker_end {
      cursor = (*m_end + 1).min(lines.len());
    }
  }
  while cursor < lines.len() {
    out.push(lines[cursor].to_owned());
    cursor += 1;
  }

  let mut joined = out.join("\n");
  if trailing_newline {
    joined.push('\n');
  }
  joined
}

fn resolve_asset_rel_path(
  explicit_out: Option<&str>,
  assets_dir: &str,
  slug: &str,
  ext: &str,
  used: &mut BTreeSet<String>,
) -> String {
  let base = if let Some(explicit) = explicit_out {
    explicit.replace('\\', "/")
  } else {
    let dir = assets_dir.trim_end_matches('/');
    format!("{dir}/{slug}.{ext}")
  };
  if used.insert(base.clone()) {
    return base;
  }
  let stem = base.strip_suffix(&format!(".{ext}")).unwrap_or(&base);
  for n in 2..1000 {
    let candidate = format!("{stem}-{n}.{ext}");
    if used.insert(candidate.clone()) {
      return candidate;
    }
  }
  base
}

fn resolve_dual_theme_rel_paths(
  explicit_out: Option<&str>,
  assets_dir: &str,
  slug: &str,
  ext: &str,
  used: &mut BTreeSet<String>,
) -> (String, String) {
  let stem = if let Some(explicit) = explicit_out {
    let norm = explicit.replace('\\', "/");
    norm
      .strip_suffix(&format!(".{ext}"))
      .unwrap_or(&norm)
      .to_owned()
  } else {
    let dir = assets_dir.trim_end_matches('/');
    format!("{dir}/{slug}")
  };
  let light = format!("{stem}.light.{ext}");
  let dark = format!("{stem}.dark.{ext}");
  if !used.contains(&light) && !used.contains(&dark) {
    used.insert(light.clone());
    used.insert(dark.clone());
    return (light, dark);
  }
  for n in 2..1000 {
    let l = format!("{stem}-{n}.light.{ext}");
    let d = format!("{stem}-{n}.dark.{ext}");
    if !used.contains(&l) && !used.contains(&d) {
      used.insert(l.clone());
      used.insert(d.clone());
      return (l, d);
    }
  }
  (light, dark)
}

fn sanitize_alt(alt: &str) -> String {
  alt
    .replace(['\r', '\n'], " ")
    .replace('[', "(")
    .replace(']', ")")
    .trim()
    .to_owned()
}

fn sanitize_html_attr(raw: &str) -> String {
  raw
    .replace('&', "&amp;")
    .replace('"', "&quot;")
    .replace('<', "&lt;")
    .replace('>', "&gt;")
    .replace(['\r', '\n'], " ")
    .trim()
    .to_owned()
}

#[cfg(test)]
mod tests {
  use super::*;
  use codecard_core::text::FontBundle;

  const SAMPLE_MD: &str = r#"# Async Rust Mutex Guide

```codecard
version: "0.1"
meta:
  slug: "mutex-doc-card"
  title: "Drop MutexGuard Before .await"
canvas:
  preset: "ppt-16x9"
  transparent: true
theme:
  preset: "tokyo-night"
card:
  kind: "single"
  language: "rust"
  code: |
    let value = {
      let guard = state.lock()?;
      *guard
    };
    tx.send(value).await?;
```

Next slide section.
"#;

  #[test]
  fn md_write_is_idempotent_and_check_catches_stale_assets_and_docs() {
    let unique = std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .map(|d| d.as_nanos())
      .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("codecard-md-test-{unique}"));
    fs::create_dir_all(&tmp).expect("mkdir");
    let md_file = tmp.join("slides.md");
    fs::write(&md_file, SAMPLE_MD).expect("write md");

    let mut engine = TextEngine::new(FontBundle::default_bundle());

    let mk_args = |write: bool, check: bool| MdArgs {
      paths: vec![md_file.clone()],
      write,
      check,
      assets_dir: "codecards".to_owned(),
      format: MdAssetFormat::Svg,
      dual_theme: false,
      light_theme: "github-light".to_owned(),
      dark_theme: "tokyo-night".to_owned(),
      scale: 2.0,
      assets_only: false,
      strict: true,
      json: true,
    };

    // 1. Check BEFORE write MUST FAIL (red gate).
    assert!(
      run_md(
        mk_args(false, true),
        crate::ThemePolicy::default(),
        &mut engine
      )
      .is_err(),
      "check before write must fail"
    );

    // 2. Write renders SVG asset and injects idempotent rendered marker block.
    let first_write = run_md(
      mk_args(true, false),
      crate::ThemePolicy::default(),
      &mut engine,
    )
    .expect("first write succeeds")
    .expect("json output");
    let v1: serde_json::Value = serde_json::from_str(&first_write).expect("parse json");
    assert_eq!(v1["updated_assets"], 1);
    assert_eq!(v1["updated_docs"], 1);

    let svg_path = tmp.join("codecards/mutex-doc-card.svg");
    assert!(svg_path.exists());
    let updated_md = fs::read_to_string(&md_file).expect("read updated md");
    assert!(updated_md.contains("<!-- codecard:rendered codecards/mutex-doc-card.svg -->"));
    assert!(updated_md.contains("](codecards/mutex-doc-card.svg)"));

    // 3. Second write is strictly incremental: 0 assets updated, 0 docs rewritten.
    let second_write = run_md(
      mk_args(true, false),
      crate::ThemePolicy::default(),
      &mut engine,
    )
    .expect("second write succeeds")
    .expect("json output");
    let v2: serde_json::Value = serde_json::from_str(&second_write).expect("parse json");
    assert_eq!(v2["updated_assets"], 0);
    assert_eq!(v2["skipped_assets"], 1);
    assert_eq!(v2["updated_docs"], 0);

    // 4. Check AFTER write passes green.
    assert!(
      run_md(
        mk_args(false, true),
        crate::ThemePolicy::default(),
        &mut engine
      )
      .is_ok(),
      "check after write must pass"
    );

    // 5. Tampering with rendered asset makes `--check` fail (red gate).
    fs::write(&svg_path, "<svg>stale</svg>").expect("tamper svg");
    assert!(
      run_md(
        mk_args(false, true),
        crate::ThemePolicy::default(),
        &mut engine
      )
      .is_err(),
      "tampered asset must fail --check"
    );

    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn md_supports_svg_anim_apng_html_player_and_dual_theme_picture_check_gates() {
    let unique = std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .map(|d| d.as_nanos())
      .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("codecard-md-rich-{unique}"));
    fs::create_dir_all(&tmp).expect("mkdir");
    let md_file = tmp.join("blog.md");

    let rich_md = r#"# Rich Blog & Docs Pipeline

```codecard dual-theme light=github-light dark=tokyo-night
version: "0.1"
meta:
  slug: "dual-card"
  title: "Dual-Theme Card"
canvas:
  preset: "ppt-16x9"
card:
  kind: "single"
  language: "rust"
  code: |
    pub fn add(a: i32, b: i32) -> i32 { a + b }
```

```codecard format=svg-anim
version: "0.1"
meta:
  slug: "anim-card"
  title: "Animated Sequence"
canvas:
  preset: "ppt-16x9"
card:
  kind: "sequence"
  language: "rust"
  steps:
    - id: "s1"
      duration_ms: 1200
      code: "let x = 1;\n"
    - id: "s2"
      duration_ms: 1200
      code: "let x = 2;\n"
```

```codecard format=apng fps=10 scale=0.5
version: "0.1"
meta:
  slug: "apng-card"
  title: "APNG Motion"
canvas:
  preset: "ppt-16x9"
card:
  kind: "sequence"
  language: "rust"
  steps:
    - id: "s1"
      duration_ms: 1000
      transition: "cut"
      transition_ms: 0
      code: "let a = 1;\n"
    - id: "s2"
      duration_ms: 1000
      transition: "cut"
      transition_ms: 0
      code: "let a = 2;\n"
```

```codecard format=html-player height=480
version: "0.1"
meta:
  slug: "player-card"
  title: "Interactive Courseware"
canvas:
  preset: "ppt-16x9"
card:
  kind: "sequence"
  language: "rust"
  steps:
    - id: "s1"
      duration_ms: 1200
      code: "let step = 1;\n"
    - id: "s2"
      duration_ms: 1200
      code: "let step = 2;\n"
```
"#;
    fs::write(&md_file, rich_md).expect("write rich md");
    let mut engine = TextEngine::new(FontBundle::default_bundle());

    let mk = |write: bool, check: bool| MdArgs {
      paths: vec![md_file.clone()],
      write,
      check,
      assets_dir: "codecards".to_owned(),
      format: MdAssetFormat::Svg,
      dual_theme: false,
      light_theme: "github-light".to_owned(),
      dark_theme: "tokyo-night".to_owned(),
      scale: 2.0,
      assets_only: false,
      strict: true,
      json: true,
    };

    // Red before write.
    assert!(run_md(mk(false, true), crate::ThemePolicy::default(), &mut engine).is_err());

    // Write all 5 files (light + dark SVG, svg-anim, apng, html-player).
    let w1 = run_md(mk(true, false), crate::ThemePolicy::default(), &mut engine)
      .expect("write rich md")
      .expect("json");
    let v1: serde_json::Value = serde_json::from_str(&w1).expect("parse json");
    assert_eq!(v1["blocks_found"], 4);
    assert_eq!(v1["updated_assets"], 5);
    assert_eq!(v1["updated_docs"], 1);

    assert!(tmp.join("codecards/dual-card.light.svg").exists());
    assert!(tmp.join("codecards/dual-card.dark.svg").exists());
    let anim_txt = fs::read_to_string(tmp.join("codecards/anim-card.svg")).expect("read anim svg");
    assert!(anim_txt.contains("@keyframes cc-step-0"));
    assert!(!anim_txt.contains("<script"));
    let apng_bytes = fs::read(tmp.join("codecards/apng-card.apng")).expect("read apng");
    assert!(apng_bytes.windows(4).any(|w| w == b"acTL"));
    let html_txt = fs::read_to_string(tmp.join("codecards/player-card.html")).expect("read html");
    assert!(html_txt.contains("cc-embed"));

    let rewritten = fs::read_to_string(&md_file).expect("read rewritten md");
    assert!(rewritten.contains("<picture>"));
    assert!(rewritten.contains("(prefers-color-scheme: dark)"));
    assert!(rewritten.contains("codecards/dual-card.dark.svg"));
    assert!(rewritten.contains("codecards/dual-card.light.svg"));
    assert!(rewritten.contains("<iframe src=\"codecards/player-card.html\""));
    assert!(rewritten.contains("min-height: 480px;"));

    // Idempotent second write.
    let w2 = run_md(mk(true, false), crate::ThemePolicy::default(), &mut engine)
      .expect("second write")
      .expect("json");
    let v2: serde_json::Value = serde_json::from_str(&w2).expect("parse json");
    assert_eq!(v2["updated_assets"], 0);
    assert_eq!(v2["skipped_assets"], 5);
    assert_eq!(v2["updated_docs"], 0);

    // Green check.
    assert!(run_md(mk(false, true), crate::ThemePolicy::default(), &mut engine).is_ok());

    // Tamper dark theme SVG -> red check!
    fs::write(tmp.join("codecards/dual-card.dark.svg"), "<svg/>").expect("tamper dark svg");
    assert!(run_md(mk(false, true), crate::ThemePolicy::default(), &mut engine).is_err());

    let _ = fs::remove_dir_all(&tmp);
  }
}
