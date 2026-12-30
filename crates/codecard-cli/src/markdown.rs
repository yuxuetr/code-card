//! Markdown / Slidev / Marp / DioxusPress fenced `codecard` pipeline (`codecard md`).
//!
//! Scans `.md` / `.mdx` documents for fenced ` ```codecard ` blocks, validates every IR
//! payload, incrementally renders deterministic SVG/PNG assets (skipping unchanged byte
//! writes), and maintains idempotent `<!-- codecard:rendered ... -->` image links.
//!
//! `--check` provides a zero-write CI freshness gate that fails if any rendered asset or
//! Markdown link is missing, stale, or fails validation.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use clap::{Args, ValueEnum};
use codecard_core::ir::Document;
use codecard_core::lint::validate_document;
use codecard_core::render::{SvgTarget, render_document_step_png, render_document_step_svg};
use codecard_core::text::TextEngine;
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
}

impl MdAssetFormat {
  #[must_use]
  pub const fn ext(self) -> &'static str {
    match self {
      Self::Svg => "svg",
      Self::Png => "png",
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
  /// PNG scale factor when rendering `png` assets (default `2.0`).
  #[arg(long, default_value_t = 2.0)]
  pub scale: f32,
  /// Export assets only without inserting or modifying Markdown image links.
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
  step_attr: usize,
}

#[derive(Debug, Clone, Serialize)]
struct BlockOutcome {
  file: String,
  line: usize,
  slug: String,
  asset_path: String,
  status: String,
  #[serde(skip_serializing_if = "Option::is_none")]
  message: Option<String>,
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
            status: "error".to_owned(),
            message: Some(format_report_human(&report)),
          });
          continue;
        }
      };

      let report = validate_document(&doc, engine);
      if !report.ok || (args.strict && report.warning_count > 0) {
        stale_or_errors += 1;
        outcomes.push(BlockOutcome {
          file: md_path.display().to_string(),
          line: block.start_line,
          slug: doc.meta.slug.clone(),
          asset_path: String::new(),
          status: "error".to_owned(),
          message: Some(format_report_human(&report)),
        });
        continue;
      }

      let fmt = block.format_attr.unwrap_or(args.format);
      let scale = block
        .scale_attr
        .as_deref()
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(args.scale)
        .clamp(0.5, 4.0);

      let rel_asset = resolve_asset_rel_path(
        block.out_attr.as_deref(),
        &args.assets_dir,
        &doc.meta.slug,
        fmt.ext(),
        &mut used_rel_paths,
      );
      let abs_asset = parent_dir.join(&rel_asset);

      let rendered_bytes = match fmt {
        MdAssetFormat::Svg => {
          render_document_step_svg(&doc, block.step_attr, engine, SvgTarget::Web)
            .map_err(|e| e.to_string())?
            .into_bytes()
        }
        MdAssetFormat::Png => render_document_step_png(&doc, block.step_attr, engine, scale)
          .map_err(|e| e.to_string())?,
      };

      let existing_bytes = fs::read(&abs_asset).ok();
      let asset_matches = existing_bytes
        .as_deref()
        .is_some_and(|disk| disk == rendered_bytes.as_slice());

      let alt = sanitize_alt(&doc.effective_alt());
      let expected_marker =
        format!("{MARKER_PREFIX}{rel_asset} -->\n![{alt}]({rel_asset})\n{MARKER_END}");

      if args.check {
        let md_link_ok = if args.assets_only {
          true
        } else {
          existing_marker_matches(&raw, block, &expected_marker)
        };
        if asset_matches && md_link_ok {
          skipped_assets += 1;
          outcomes.push(BlockOutcome {
            file: md_path.display().to_string(),
            line: block.start_line,
            slug: doc.meta.slug,
            asset_path: rel_asset,
            status: "fresh".to_owned(),
            message: None,
          });
        } else {
          stale_or_errors += 1;
          let reason = if !asset_matches && !md_link_ok {
            "rendered asset and Markdown link are stale or missing"
          } else if !asset_matches {
            "rendered asset is stale or missing"
          } else {
            "Markdown `<!-- codecard:rendered -->` block is missing or stale"
          };
          outcomes.push(BlockOutcome {
            file: md_path.display().to_string(),
            line: block.start_line,
            slug: doc.meta.slug,
            asset_path: rel_asset,
            status: "stale".to_owned(),
            message: Some(format!(
              "{reason}; run `codecard md --write {}`",
              md_path.display()
            )),
          });
        }
      } else {
        if asset_matches {
          skipped_assets += 1;
        } else {
          write_file_creating_parents(&abs_asset, &rendered_bytes)?;
          updated_assets += 1;
        }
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
          asset_path: rel_asset,
          status: if asset_matches {
            "unchanged"
          } else {
            "written"
          }
          .to_owned(),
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
          step_attr: attrs.step,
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
  step: usize,
}

fn parse_fence_attrs(info: &str) -> FenceAttrs {
  let mut attrs = FenceAttrs::default();
  for token in info.split_whitespace().skip(1) {
    let Some((k, raw_v)) = token.split_once('=') else {
      continue;
    };
    let val = raw_v.trim_matches('"').trim_matches('\'');
    match k {
      "out" if !val.is_empty() => attrs.out = Some(val.to_owned()),
      "format" => {
        if val.eq_ignore_ascii_case("svg") {
          attrs.format = Some(MdAssetFormat::Svg);
        } else if val.eq_ignore_ascii_case("png") {
          attrs.format = Some(MdAssetFormat::Png);
        }
      }
      "scale" if !val.is_empty() => attrs.scale = Some(val.to_owned()),
      "step" => {
        if let Ok(s) = val.parse::<usize>() {
          attrs.step = s;
        }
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
  let mut out: Vec<String> = Vec::with_capacity(lines.len() + replacements.len() * 4);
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

fn sanitize_alt(alt: &str) -> String {
  alt
    .replace(['\r', '\n'], " ")
    .replace('[', "(")
    .replace(']', ")")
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

    // 1. Check BEFORE write MUST FAIL (red gate).
    let pre_check = run_md(
      MdArgs {
        paths: vec![md_file.clone()],
        write: false,
        check: true,
        assets_dir: "codecards".to_owned(),
        format: MdAssetFormat::Svg,
        scale: 2.0,
        assets_only: false,
        strict: true,
        json: true,
      },
      crate::ThemePolicy::default(),
      &mut engine,
    );
    assert!(pre_check.is_err(), "check before write must fail");

    // 2. Write renders SVG asset and injects idempotent rendered marker block.
    let first_write = run_md(
      MdArgs {
        paths: vec![md_file.clone()],
        write: true,
        check: false,
        assets_dir: "codecards".to_owned(),
        format: MdAssetFormat::Svg,
        scale: 2.0,
        assets_only: false,
        strict: true,
        json: true,
      },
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
      MdArgs {
        paths: vec![md_file.clone()],
        write: true,
        check: false,
        assets_dir: "codecards".to_owned(),
        format: MdAssetFormat::Svg,
        scale: 2.0,
        assets_only: false,
        strict: true,
        json: true,
      },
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
    let check_ok = run_md(
      MdArgs {
        paths: vec![md_file.clone()],
        write: false,
        check: true,
        assets_dir: "codecards".to_owned(),
        format: MdAssetFormat::Svg,
        scale: 2.0,
        assets_only: false,
        strict: true,
        json: true,
      },
      crate::ThemePolicy::default(),
      &mut engine,
    );
    assert!(check_ok.is_ok(), "check after write must pass");

    // 5. Tampering with rendered asset makes `--check` fail (red gate).
    fs::write(&svg_path, "<svg>stale</svg>").expect("tamper svg");
    let check_stale = run_md(
      MdArgs {
        paths: vec![md_file.clone()],
        write: false,
        check: true,
        assets_dir: "codecards".to_owned(),
        format: MdAssetFormat::Svg,
        scale: 2.0,
        assets_only: false,
        strict: true,
        json: true,
      },
      crate::ThemePolicy::default(),
      &mut engine,
    );
    assert!(check_stale.is_err(), "tampered asset must fail --check");

    let _ = fs::remove_dir_all(&tmp);
  }
}
