//! Deterministic source-file slicing and Git commit/diff extraction (`codecard from-file`).
//!
//! Eliminates AI manual code transcription errors by extracting exact slices from local
//! files (`single`), Git diffs (`diff`), or multi-commit Git history (`sequence`) directly
//! into validated CodeCard IR v0.1 documents.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::{Args, ValueEnum};
use codecard_core::IR_VERSION;
use codecard_core::IrFormat;
use codecard_core::ir::{
  Anchor, CanvasConfig, CanvasPreset, Card, DiffCard, DiffView, Document, FocusItem, FocusMode,
  FocusSpec, Meta, Overrides, SequenceCard, SequenceStep, SingleCard, ThemeConfig, ThemePreset,
  Tone, TransitionKind,
};
pub use codecard_core::source::infer_language_from_path;
use codecard_core::source::{
  GitFileChange, GitStoryboardOptions, derive_slug as core_derive_slug, display_path_label,
  slice_lines, synthesize_git_multifile_storyboard,
};
use serde_json::json;

use crate::IrFormatArg;
use crate::mcp::{parse_canvas_preset, write_file_creating_parents};

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum FocusModeArg {
  #[default]
  Spotlight,
  Band,
  Box,
  Popout,
}

impl From<FocusModeArg> for FocusMode {
  fn from(value: FocusModeArg) -> Self {
    match value {
      FocusModeArg::Spotlight => Self::Spotlight,
      FocusModeArg::Band => Self::Band,
      FocusModeArg::Box => Self::Box,
      FocusModeArg::Popout => Self::Popout,
    }
  }
}

#[derive(Debug, Args)]
pub struct FromFileArgs {
  /// Source file path to extract code or Git history from.
  pub file: PathBuf,
  /// Inclusive 1-based line slice (e.g. `18..=28`, `18-28`, `18:28`, or single line `20`).
  #[arg(long)]
  pub lines: Option<String>,
  /// Optional Git revision, range (`HEAD~1..HEAD`), `STAGED`, or `WORKTREE`.
  #[arg(long)]
  pub git: Option<String>,
  /// When combined with `--git <range>`, extract each touching commit as a `sequence` step.
  #[arg(long)]
  pub sequence: bool,
  /// Synthesize a multi-file PR / commit storyboard (Cover + IDE multi-file tabs + focused diffs).
  #[arg(long)]
  pub multi_file: bool,
  /// Maximum number of commits or files to include in `--sequence` or `--multi-file`.
  #[arg(long, default_value_t = 6)]
  pub max_steps: usize,
  /// Substring(s) to emphasize as semantic `focus.items` (repeatable).
  #[arg(long)]
  pub focus: Vec<String>,
  /// Focus visual mode (`spotlight`, `band`, `box`, `popout`).
  #[arg(long, value_enum, default_value_t = FocusModeArg::Spotlight)]
  pub focus_mode: FocusModeArg,
  /// Override inferred language syntax token (e.g. `rust`, `tsx`, `python`).
  #[arg(long)]
  pub lang: Option<String>,
  /// Card slug used for output filenames and PPTX `{{code:<slug>}}` slots.
  #[arg(long)]
  pub slug: Option<String>,
  /// Card title (defaults to filename or commit range).
  #[arg(long)]
  pub title: Option<String>,
  /// Canvas preset (`auto`, `ppt-16x9`, `video-16x9`, `a4-print`, ...).
  #[arg(long)]
  pub preset: Option<String>,
  /// Preserve original leading indentation instead of stripping common indent.
  #[arg(long)]
  pub no_dedent: bool,
  /// Output IR serialization format (`yaml` or `json`).
  #[arg(long, value_enum, default_value_t = IrFormatArg::Yaml)]
  pub format: IrFormatArg,
  /// Write generated IR to file instead of stdout.
  #[arg(short, long)]
  pub output: Option<PathBuf>,
  /// Emit structured JSON metadata envelope (only when writing to `--output` or inspecting).
  #[arg(long)]
  pub json: bool,
}

/// Programmatic extraction options shared by both CLI `codecard from-file` and MCP `codecard_from_file`.
#[derive(Debug, Clone)]
pub struct ExtractOptions {
  pub file: PathBuf,
  pub lines: Option<String>,
  pub git: Option<String>,
  pub sequence: bool,
  pub multi_file: bool,
  pub max_steps: usize,
  pub focus: Vec<String>,
  pub focus_mode: FocusMode,
  pub lang: Option<String>,
  pub slug: Option<String>,
  pub title: Option<String>,
  pub preset: Option<CanvasPreset>,
  pub theme: Option<ThemePreset>,
  pub font_family: Option<String>,
  pub dedent: bool,
}

/// Runs the CLI `codecard from-file` subcommand.
pub fn run_from_file(
  args: FromFileArgs,
  font_override: Option<&str>,
  theme: Option<ThemePreset>,
) -> Result<Option<String>, String> {
  let preset = match args.preset.as_deref() {
    Some(raw) => {
      Some(parse_canvas_preset(raw).ok_or_else(|| format!("unknown canvas preset '{raw}'"))?)
    }
    None => None,
  };

  let opts = ExtractOptions {
    file: args.file,
    lines: args.lines,
    git: args.git,
    sequence: args.sequence,
    multi_file: args.multi_file,
    max_steps: args.max_steps.clamp(1, 20),
    focus: args.focus,
    focus_mode: FocusMode::from(args.focus_mode),
    lang: args.lang,
    slug: args.slug,
    title: args.title,
    preset,
    theme,
    font_family: font_override
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(ToOwned::to_owned),
    dedent: !args.no_dedent,
  };

  let doc = extract_document(&opts)?;
  let fmt = IrFormat::from(args.format);
  let serialized = match fmt {
    IrFormat::Yaml => doc.to_yaml().map_err(|e| e.to_string())?,
    IrFormat::Json => doc.to_json_pretty().map_err(|e| e.to_string())?,
  };

  if let Some(ref out_path) = args.output {
    write_file_creating_parents(out_path, serialized.as_bytes())?;
    if args.json {
      return Ok(Some(
        serde_json::to_string_pretty(&json!({
          "ok": true,
          "output": out_path.display().to_string(),
          "kind": doc.card.kind_str(),
          "slug": doc.meta.slug,
          "title": doc.meta.title,
        }))
        .map_err(|e| e.to_string())?,
      ));
    }
    return Ok(Some(format!(
      "extracted {} card '{}' -> {}",
      doc.card.kind_str(),
      doc.meta.slug,
      out_path.display()
    )));
  }

  if args.json {
    return Ok(Some(
      serde_json::to_string_pretty(&json!({
        "ok": true,
        "kind": doc.card.kind_str(),
        "slug": doc.meta.slug,
        "source": serialized,
      }))
      .map_err(|e| e.to_string())?,
    ));
  }

  Ok(Some(serialized))
}

/// Deterministically builds a CodeCard IR [`Document`] from a local source file or Git range.
pub fn extract_document(opts: &ExtractOptions) -> Result<Document, String> {
  if opts.multi_file {
    return extract_git_multifile_storyboard(opts);
  }

  let language = opts
    .lang
    .clone()
    .unwrap_or_else(|| infer_language_from_path(&opts.file).to_owned());
  let display_filename = display_path_label(&opts.file);
  let slug = opts
    .slug
    .clone()
    .unwrap_or_else(|| derive_slug(&opts.file, opts.git.as_deref(), opts.sequence));

  let line_range = match opts.lines.as_deref() {
    Some(spec) => Some(parse_line_slice(spec)?),
    None => None,
  };

  let (card, default_title, default_preset) = if let Some(ref git_spec) = opts.git {
    if opts.sequence {
      extract_git_sequence(
        &opts.file,
        &display_filename,
        &language,
        git_spec,
        line_range,
        opts.max_steps,
        opts.dedent,
        opts.focus_mode,
      )?
    } else {
      extract_git_diff(
        &opts.file,
        &display_filename,
        &language,
        git_spec,
        &opts.focus,
        opts.focus_mode,
      )?
    }
  } else {
    extract_single_file(
      &opts.file,
      &display_filename,
      &language,
      line_range,
      opts.dedent,
      &opts.focus,
      opts.focus_mode,
    )?
  };

  let title = opts.title.clone().unwrap_or(default_title);
  let preset = opts.preset.unwrap_or(default_preset);
  let theme = ThemeConfig {
    preset: opts.theme.unwrap_or(ThemePreset::TokyoNight),
    font_family: opts
      .font_family
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(ToOwned::to_owned),
    ..ThemeConfig::default()
  };
  let canvas = CanvasConfig {
    preset,
    transparent: true,
    min_font_size: Some(preset.recommended_min_font_size()),
    ..CanvasConfig::default()
  };

  Ok(Document {
    version: IR_VERSION.to_owned(),
    meta: Meta {
      slug,
      title,
      subtitle: None,
      badges: Vec::new(),
      caption: None,
      watermark: None,
      alt: None,
      forbidden: Vec::new(),
      allow_placeholders: false,
    },
    canvas,
    theme,
    card,
    overrides: Overrides::default(),
  })
}

fn extract_single_file(
  file: &Path,
  display_filename: &str,
  language: &str,
  line_range: Option<(usize, usize)>,
  dedent: bool,
  focus_patterns: &[String],
  focus_mode: FocusMode,
) -> Result<(Card, String, CanvasPreset), String> {
  let content = fs::read_to_string(file)
    .map_err(|e| format!("failed to read source file '{}': {e}", file.display()))?;
  let (sliced, line_start) = slice_lines(&content, line_range, dedent)?;
  if sliced.trim().is_empty() {
    return Err(format!(
      "extracted slice from '{}' is empty",
      file.display()
    ));
  }

  let focus = build_focus_spec(focus_patterns, focus_mode);
  let title = match line_range {
    Some((s, e)) => format!("{display_filename} (L{s}–L{e})"),
    None => display_filename.to_owned(),
  };

  let card = Card::Single(SingleCard {
    filename: Some(display_filename.to_owned()),
    language: language.to_owned(),
    line_start,
    code: sliced,
    cursor: None,
    focus,
    diff: Vec::new(),
    fold: Vec::new(),
    annotations: Vec::new(),
    values: Vec::new(),
    visual: None,
    terminal: None,
  });

  Ok((card, title, CanvasPreset::Ppt16x9))
}

fn extract_git_diff(
  file: &Path,
  display_filename: &str,
  language: &str,
  git_spec: &str,
  focus_patterns: &[String],
  focus_mode: FocusMode,
) -> Result<(Card, String, CanvasPreset), String> {
  let (repo_root, rel_path) = resolve_git_repo_and_relpath(file)?;
  let trimmed = git_spec.trim();

  let output = if trimmed.eq_ignore_ascii_case("staged") || trimmed.eq_ignore_ascii_case("index") {
    run_git(&repo_root, &["diff", "--cached", "-U3", "--", &rel_path])?
  } else if trimmed.eq_ignore_ascii_case("worktree") || trimmed.eq_ignore_ascii_case("unstaged") {
    run_git(&repo_root, &["diff", "-U3", "--", &rel_path])?
  } else if trimmed.contains("..") {
    run_git(&repo_root, &["diff", "-U3", trimmed, "--", &rel_path])?
  } else {
    run_git(
      &repo_root,
      &["show", "--format=", "-U3", trimmed, "--", &rel_path],
    )?
  };

  let patch = extract_unified_hunks(&output);
  if patch.trim().is_empty() {
    return Err(format!(
      "no git diff hunks found for '{rel_path}' in '{trimmed}'"
    ));
  }

  let focus = build_focus_spec(focus_patterns, focus_mode);
  let title = format!("{display_filename} ({trimmed})");
  let card = Card::Diff(DiffCard {
    filename: Some(display_filename.to_owned()),
    language: language.to_owned(),
    line_start: 1,
    view: DiffView::WordInline,
    before: None,
    after: None,
    patch: Some(patch),
    focus,
    annotations: Vec::new(),
    terminal: None,
  });

  Ok((card, title, CanvasPreset::Ppt16x9))
}

#[allow(clippy::too_many_arguments)]
fn extract_git_sequence(
  file: &Path,
  display_filename: &str,
  language: &str,
  git_spec: &str,
  line_range: Option<(usize, usize)>,
  max_steps: usize,
  dedent: bool,
  focus_mode: FocusMode,
) -> Result<(Card, String, CanvasPreset), String> {
  let (repo_root, rel_path) = resolve_git_repo_and_relpath(file)?;
  let trimmed = git_spec.trim();

  let rev_list_raw = run_git(
    &repo_root,
    &["rev-list", "--reverse", trimmed, "--", &rel_path],
  )?;
  let mut commits: Vec<String> = rev_list_raw
    .lines()
    .map(str::trim)
    .filter(|l| !l.is_empty())
    .map(ToOwned::to_owned)
    .collect();

  // If `<base>..<head>` only returned commits strictly after `<base>`, include `<base>`
  // as the opening step when the file already existed at `<base>` so evolution starts from before.
  if let Some((base_ref, _)) = trimmed.split_once("..")
    && !base_ref.is_empty()
    && let Ok(base_sha) = run_git(&repo_root, &["rev-parse", base_ref])
  {
    let base_sha = base_sha.trim().to_owned();
    if !base_sha.is_empty()
      && !commits.contains(&base_sha)
      && run_git(
        &repo_root,
        &["cat-file", "-e", &format!("{base_sha}:{rel_path}")],
      )
      .is_ok()
    {
      commits.insert(0, base_sha);
    }
  }

  if commits.is_empty() {
    return Err(format!(
      "no git commits touching '{rel_path}' found in range '{trimmed}'"
    ));
  }
  if commits.len() > max_steps {
    let start = commits.len() - max_steps;
    commits = commits.split_off(start);
  }

  let mut steps: Vec<SequenceStep> = Vec::with_capacity(commits.len());
  let mut prev_lines: Option<Vec<String>> = None;
  let mut line_start_first = 1u32;

  for (idx, sha) in commits.iter().enumerate() {
    let subject = run_git(&repo_root, &["show", "-s", "--format=%s", sha])
      .map(|s| s.trim().to_owned())
      .unwrap_or_else(|_| sha.chars().take(7).collect());
    let short_sha: String = sha.chars().take(7).collect();
    let blob = run_git(&repo_root, &["show", &format!("{sha}:{rel_path}")])?;
    let (sliced, line_start) = slice_lines(&blob, line_range, dedent)?;
    if idx == 0 {
      line_start_first = line_start;
    }

    let cur_lines: Vec<String> = sliced.lines().map(ToOwned::to_owned).collect();
    let focus = if let Some(ref prev) = prev_lines {
      auto_changed_line_focus(prev, &cur_lines, line_start, focus_mode)
    } else {
      None
    };
    prev_lines = Some(cur_lines);

    steps.push(SequenceStep {
      id: format!("step-{}-{short_sha}", idx + 1),
      title: Some(subject),
      narration: None,
      at: None,
      duration_ms: Some(3000),
      transition: if idx == 0 {
        TransitionKind::Cut
      } else {
        TransitionKind::MagicMove
      },
      transition_ms: if idx == 0 { 0 } else { 650 },
      camera: None,
      cover: None,
      code: Some(sliced),
      filename: None,
      language: None,
      cursor: None,
      focus,
      diff: Vec::new(),
      fold: Vec::new(),
      annotations: Vec::new(),
      values: Vec::new(),
      visual: None,
      terminal: None,
    });
  }

  let title = format!("{display_filename} · Git Evolution ({trimmed})");
  let card = Card::Sequence(SequenceCard {
    filename: Some(display_filename.to_owned()),
    language: language.to_owned(),
    line_start: line_start_first,
    fps: 30,
    progress_badge: false,
    steps,
  });

  Ok((card, title, CanvasPreset::Video16x9))
}

fn extract_git_multifile_storyboard(opts: &ExtractOptions) -> Result<Document, String> {
  let (repo_root, _) = resolve_git_repo_and_relpath(&opts.file)?;
  let range_label = match opts.git.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
    Some(spec) => spec.to_owned(),
    None => default_git_range(&repo_root),
  };

  let (changes, commit_subject) = collect_git_multifile_changes(&repo_root, &range_label)?;
  synthesize_git_multifile_storyboard(
    &changes,
    &GitStoryboardOptions {
      range_label,
      commit_subject,
      max_steps: opts.max_steps.clamp(2, 20),
      preset: opts.preset.unwrap_or(CanvasPreset::Video16x9),
      theme: opts.theme.unwrap_or(ThemePreset::TokyoNight),
      font_family: opts.font_family.clone(),
      focus_mode: opts.focus_mode,
      dedent: opts.dedent,
      slug: opts.slug.clone(),
      title: opts.title.clone(),
    },
  )
}

fn default_git_range(repo_root: &Path) -> String {
  if run_git(repo_root, &["rev-parse", "--verify", "HEAD~1"]).is_ok() {
    "HEAD~1..HEAD".to_owned()
  } else if run_git(repo_root, &["rev-parse", "--verify", "HEAD"]).is_ok() {
    "HEAD".to_owned()
  } else {
    "WORKTREE".to_owned()
  }
}

fn is_skippable_storyboard_path(path: &str) -> bool {
  let lower = path.to_ascii_lowercase();
  let file_name = Path::new(&lower)
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or(&lower);
  if matches!(
    file_name,
    "cargo.lock" | "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock" | "poetry.lock" | "uv.lock"
  ) {
    return true;
  }
  matches!(
    Path::new(&lower).extension().and_then(|e| e.to_str()),
    Some(
      "png"
        | "jpg"
        | "jpeg"
        | "gif"
        | "webp"
        | "ico"
        | "icns"
        | "pdf"
        | "wasm"
        | "packdump"
        | "ttf"
        | "otf"
        | "woff"
        | "woff2"
        | "zip"
        | "tar"
        | "gz"
        | "pptx"
        | "mp4"
        | "mov"
        | "webm"
        | "apng"
        | "mp3"
        | "wav"
    )
  )
}

fn collect_git_multifile_changes(
  repo_root: &Path,
  git_spec: &str,
) -> Result<(Vec<GitFileChange>, Option<String>), String> {
  let trimmed = git_spec.trim();
  let is_staged = trimmed.eq_ignore_ascii_case("staged") || trimmed.eq_ignore_ascii_case("index");
  let is_worktree =
    trimmed.eq_ignore_ascii_case("worktree") || trimmed.eq_ignore_ascii_case("unstaged");
  let is_range = trimmed.contains("..");

  let name_status_raw = if is_staged {
    run_git(repo_root, &["diff", "--cached", "--name-status"])?
  } else if is_worktree {
    run_git(repo_root, &["diff", "--name-status"])?
  } else if is_range {
    run_git(repo_root, &["diff", "--name-status", trimmed])?
  } else {
    run_git(
      repo_root,
      &["show", "--format=", "--name-status", "--root", trimmed],
    )?
  };

  let head_ref_for_subject = if is_staged || is_worktree {
    None
  } else if let Some((_, right)) = trimmed.split_once("...") {
    Some(if right.is_empty() { "HEAD" } else { right })
  } else if let Some((_, right)) = trimmed.split_once("..") {
    Some(if right.is_empty() { "HEAD" } else { right })
  } else {
    Some(trimmed)
  };
  let commit_subject = head_ref_for_subject
    .and_then(|rev| run_git(repo_root, &["show", "-s", "--format=%s", rev]).ok())
    .map(|s| s.trim().to_owned())
    .filter(|s| !s.is_empty());

  let mut changes = Vec::new();
  for line in name_status_raw.lines() {
    let trimmed_line = line.trim();
    if trimmed_line.is_empty() {
      continue;
    }
    let cols: Vec<&str> = trimmed_line.split('\t').collect();
    if cols.len() < 2 {
      continue;
    }
    let status = cols[0].chars().next().unwrap_or('M').to_string();
    let rel_path = if cols.len() >= 3 && (status == "R" || status == "C") {
      cols[2].trim().to_owned()
    } else {
      cols[1].trim().to_owned()
    };
    if rel_path.is_empty() || is_skippable_storyboard_path(&rel_path) {
      continue;
    }

    let raw_diff = if is_staged {
      run_git(repo_root, &["diff", "--cached", "-U3", "--", &rel_path]).unwrap_or_default()
    } else if is_worktree {
      run_git(repo_root, &["diff", "-U3", "--", &rel_path]).unwrap_or_default()
    } else if is_range {
      run_git(repo_root, &["diff", "-U3", trimmed, "--", &rel_path]).unwrap_or_default()
    } else {
      run_git(
        repo_root,
        &[
          "show",
          "--format=",
          "-U3",
          "--root",
          trimmed,
          "--",
          &rel_path,
        ],
      )
      .unwrap_or_default()
    };
    let patch = extract_unified_hunks(&raw_diff);
    let after_content = if patch.trim().is_empty() && status != "D" {
      if is_worktree {
        fs::read_to_string(repo_root.join(&rel_path)).ok()
      } else if is_staged {
        run_git(repo_root, &["show", &format!(":{rel_path}")]).ok()
      } else if let Some(rev) = head_ref_for_subject {
        run_git(repo_root, &["show", &format!("{rev}:{rel_path}")]).ok()
      } else {
        None
      }
    } else {
      None
    };

    if patch.trim().is_empty() && after_content.is_none() {
      continue;
    }
    changes.push(GitFileChange {
      path: rel_path,
      status,
      patch,
      after_content,
    });
  }

  Ok((changes, commit_subject))
}

fn auto_changed_line_focus(
  prev: &[String],
  cur: &[String],
  line_start: u32,
  mode: FocusMode,
) -> Option<FocusSpec> {
  let mut changed: Vec<u32> = Vec::new();
  for (i, line) in cur.iter().enumerate() {
    if !line.trim().is_empty() && !prev.iter().any(|p| p == line) {
      changed.push(line_start + i as u32);
    }
  }
  if changed.is_empty() {
    return None;
  }
  // Merge consecutive line numbers into clean FocusItem intervals (capped to 3 groups).
  let mut ranges: Vec<(u32, u32)> = Vec::new();
  for ln in changed {
    if let Some(last) = ranges.last_mut()
      && ln == last.1 + 1
    {
      last.1 = ln;
    } else {
      ranges.push((ln, ln));
    }
  }
  let items: Vec<FocusItem> = ranges
    .into_iter()
    .take(3)
    .map(|(s, e)| FocusItem {
      target: if s == e {
        Anchor::Line { line: s }
      } else {
        Anchor::Lines { lines: [s, e] }
      },
      tone: Tone::Accent,
      badge: None,
      label: None,
    })
    .collect();
  Some(FocusSpec {
    mode,
    dim_opacity: None,
    context_lines: None,
    items,
  })
}

fn build_focus_spec(patterns: &[String], mode: FocusMode) -> Option<FocusSpec> {
  let items: Vec<FocusItem> = patterns
    .iter()
    .map(|p| p.trim())
    .filter(|p| !p.is_empty())
    .enumerate()
    .map(|(idx, pat)| FocusItem {
      target: Anchor::Match {
        pattern: pat.to_owned(),
        occurrence: None,
      },
      tone: if idx % 2 == 0 {
        Tone::Accent
      } else {
        Tone::Success
      },
      badge: if patterns.len() > 1 {
        Some((idx + 1).to_string())
      } else {
        None
      },
      label: None,
    })
    .collect();

  if items.is_empty() {
    None
  } else {
    Some(FocusSpec {
      mode,
      dim_opacity: None,
      context_lines: None,
      items,
    })
  }
}

/// Parses 1-based inclusive line range specs: `10..=25`, `10..26`, `10-25`, `10:25`, or `12`.
pub fn parse_line_slice(spec: &str) -> Result<(usize, usize), String> {
  let s = spec.trim();
  if let Some((a, b)) = s.split_once("..=") {
    return parse_inclusive_pair(a, b, s);
  }
  if let Some((a, b)) = s.split_once("..") {
    let start: usize = a
      .trim()
      .parse()
      .map_err(|_| format!("invalid line range '{s}'"))?;
    let end_excl: usize = b
      .trim()
      .parse()
      .map_err(|_| format!("invalid line range '{s}'"))?;
    if start == 0 || end_excl <= start {
      return Err(format!("line range '{s}' must have 1 <= start < end"));
    }
    return Ok((start, end_excl - 1));
  }
  if let Some((a, b)) = s.split_once(':').or_else(|| s.split_once('-')) {
    return parse_inclusive_pair(a, b, s);
  }
  let single: usize = s
    .parse()
    .map_err(|_| format!("invalid line slice '{s}'; expected e.g. `18..=28` or `18-28`"))?;
  if single == 0 {
    return Err("line numbers are 1-based and must be >= 1".to_owned());
  }
  Ok((single, single))
}

fn parse_inclusive_pair(a: &str, b: &str, raw: &str) -> Result<(usize, usize), String> {
  let start: usize = a
    .trim()
    .parse()
    .map_err(|_| format!("invalid line range '{raw}'"))?;
  let end: usize = b
    .trim()
    .parse()
    .map_err(|_| format!("invalid line range '{raw}'"))?;
  if start == 0 || end < start {
    return Err(format!("line range '{raw}' must satisfy 1 <= start <= end"));
  }
  Ok((start, end))
}

fn extract_unified_hunks(raw_git_diff: &str) -> String {
  let mut out = Vec::new();
  let mut in_hunk = false;
  for line in raw_git_diff.lines() {
    if line.starts_with("@@ ") {
      in_hunk = true;
      out.push(line);
    } else if in_hunk {
      if line.starts_with("diff --git ") {
        break;
      }
      if line.starts_with('+')
        || line.starts_with('-')
        || line.starts_with(' ')
        || line.starts_with("\\ No newline")
      {
        out.push(line);
      }
    }
  }
  out.join("\n")
}

fn resolve_git_repo_and_relpath(file: &Path) -> Result<(PathBuf, String), String> {
  let abs = if file.is_absolute() {
    file.to_path_buf()
  } else {
    std::env::current_dir()
      .map_err(|e| format!("failed to resolve current directory: {e}"))?
      .join(file)
  };
  let canon = fs::canonicalize(&abs).unwrap_or(abs);
  let probe_dir = if canon.is_dir() {
    canon.clone()
  } else {
    canon
      .parent()
      .map(Path::to_path_buf)
      .ok_or_else(|| format!("file has no parent directory: '{}'", file.display()))?
  };

  let root_raw = run_git(&probe_dir, &["rev-parse", "--show-toplevel"])?;
  let root_path = PathBuf::from(root_raw.trim());
  let canon_root = fs::canonicalize(&root_path).unwrap_or(root_path);
  let rel = canon
    .strip_prefix(&canon_root)
    .map_err(|_| {
      format!(
        "'{}' is outside git repository '{}'",
        file.display(),
        canon_root.display()
      )
    })?
    .to_string_lossy()
    .replace('\\', "/");
  Ok((canon_root, rel))
}

fn run_git(cwd: &Path, args: &[&str]) -> Result<String, String> {
  let out = Command::new("git")
    .current_dir(cwd)
    .args(args)
    .output()
    .map_err(|e| format!("failed to invoke `git`: {e}"))?;
  if !out.status.success() {
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    return Err(format!("`git {}` failed: {stderr}", args.join(" ")));
  }
  Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn derive_slug(path: &Path, git: Option<&str>, sequence: bool) -> String {
  let suffix = if git.is_some() {
    if sequence {
      Some("history")
    } else {
      Some("diff")
    }
  } else {
    None
  };
  core_derive_slug(path, suffix)
}

#[cfg(test)]
mod tests {
  use super::*;
  use codecard_core::animate::build_storyboard;
  use codecard_core::lint::validate_document;
  use codecard_core::render::{SvgTarget, render_document_svg};
  use codecard_core::text::{TextEngine, TextRenderMode};

  #[test]
  fn extracts_dedented_file_slice_with_semantic_focus_and_passes_strict_lint() {
    let unique = std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .map(|d| d.as_nanos())
      .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("codecard-fromfile-{unique}"));
    fs::create_dir_all(&tmp).expect("mkdir");
    let rs_file = tmp.join("worker.rs");
    fs::write(
      &rs_file,
      "mod inner {\n  pub fn helper() {\n    let a = 1;\n    let b = a + 2;\n    println!(\"{b}\");\n  }\n}\n",
    )
    .expect("write rs");

    let doc = extract_document(&ExtractOptions {
      file: rs_file.clone(),
      lines: Some("2..=6".to_owned()),
      git: None,
      sequence: false,
      multi_file: false,
      max_steps: 6,
      focus: vec!["let b = a + 2;".to_owned()],
      focus_mode: FocusMode::Spotlight,
      lang: None,
      slug: Some("worker-helper".to_owned()),
      title: Some("Worker Helper".to_owned()),
      preset: Some(CanvasPreset::Ppt16x9),
      theme: Some(ThemePreset::TokyoNight),
      font_family: None,
      dedent: true,
    })
    .expect("extract single");

    let Card::Single(ref single) = doc.card else {
      panic!("expected single card");
    };
    assert_eq!(single.language, "rust");
    assert_eq!(single.line_start, 2);
    assert!(
      single.code.starts_with("pub fn helper()"),
      "expected common 2-space indent stripped: {:?}",
      single.code
    );

    let mut engine = TextEngine::with_default_fonts();
    let report = validate_document(&doc, &mut engine);
    assert!(
      report.ok && report.warning_count == 0,
      "expected 0 errors/warnings: {:?}",
      report.diagnostics
    );
    let svg = render_document_svg(&doc, &mut engine, SvgTarget::Web).expect("render svg");
    assert!(svg.starts_with("<svg ") && !svg.contains("foreignObject"));

    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn extracts_real_git_diff_and_git_sequence_from_temp_repository() {
    let unique = std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .map(|d| d.as_nanos())
      .unwrap_or(0);
    let repo = std::env::temp_dir().join(format!("codecard-git-extract-{unique}"));
    fs::create_dir_all(&repo).expect("mkdir repo");

    let git_ok = |args: &[&str]| {
      let status = Command::new("git")
        .current_dir(&repo)
        .args(args)
        .env("GIT_AUTHOR_NAME", "CodeCard Test")
        .env("GIT_AUTHOR_EMAIL", "test@codecard.dev")
        .env("GIT_COMMITTER_NAME", "CodeCard Test")
        .env("GIT_COMMITTER_EMAIL", "test@codecard.dev")
        .output()
        .expect("run git");
      assert!(
        status.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&status.stderr)
      );
    };

    git_ok(&["init", "-b", "main"]);
    let auth_rs = repo.join("auth.rs");

    fs::write(
      &auth_rs,
      "pub fn verify(sig: &[u8], expected: &[u8]) -> bool {\n  sig == expected\n}\n",
    )
    .expect("v1");
    git_ok(&["add", "auth.rs"]);
    git_ok(&["commit", "-m", "feat: initial naive verify"]);

    fs::write(
      &auth_rs,
      "use subtle::ConstantTimeEq;\n\npub fn verify(sig: &[u8], expected: &[u8]) -> bool {\n  bool::from(sig.ct_eq(expected))\n}\n",
    )
    .expect("v2");
    git_ok(&["add", "auth.rs"]);
    git_ok(&["commit", "-m", "fix: switch to constant-time eq"]);

    fs::write(
      &auth_rs,
      "use subtle::ConstantTimeEq;\n\npub fn verify(sig: &[u8], expected: &[u8]) -> bool {\n  sig.len() == expected.len() && bool::from(sig.ct_eq(expected))\n}\n",
    )
    .expect("v3");
    git_ok(&["add", "auth.rs"]);
    git_ok(&["commit", "-m", "fix: guard length before ct_eq"]);

    // 1. Extract Git Diff (`HEAD~1..HEAD`).
    let diff_doc = extract_document(&ExtractOptions {
      file: auth_rs.clone(),
      lines: None,
      git: Some("HEAD~1..HEAD".to_owned()),
      sequence: false,
      multi_file: false,
      max_steps: 6,
      focus: Vec::new(),
      focus_mode: FocusMode::Spotlight,
      lang: None,
      slug: None,
      title: None,
      preset: Some(CanvasPreset::Ppt16x9),
      theme: None,
      font_family: None,
      dedent: true,
    })
    .expect("extract git diff");
    assert_eq!(diff_doc.card.kind_str(), "diff");

    let mut engine = TextEngine::with_default_fonts();
    let diff_rep = validate_document(&diff_doc, &mut engine);
    assert!(diff_rep.ok, "diff lint errors: {:?}", diff_rep.diagnostics);

    // 2. Extract Git History Sequence (`HEAD~2..HEAD --sequence`).
    let seq_doc = extract_document(&ExtractOptions {
      file: auth_rs.clone(),
      lines: None,
      git: Some("HEAD~2..HEAD".to_owned()),
      sequence: true,
      multi_file: false,
      max_steps: 6,
      focus: Vec::new(),
      focus_mode: FocusMode::Spotlight,
      lang: None,
      slug: None,
      title: None,
      preset: Some(CanvasPreset::Video16x9),
      theme: None,
      font_family: None,
      dedent: true,
    })
    .expect("extract git sequence");
    let Card::Sequence(ref seq) = seq_doc.card else {
      panic!("expected sequence card");
    };
    assert_eq!(seq.steps.len(), 3, "expected base + 2 commits = 3 steps");
    assert_eq!(
      seq.steps[0].title.as_deref(),
      Some("feat: initial naive verify")
    );
    assert_eq!(seq.steps[1].transition, TransitionKind::MagicMove);

    let seq_rep = validate_document(&seq_doc, &mut engine);
    assert!(seq_rep.ok, "seq lint errors: {:?}", seq_rep.diagnostics);
    let sb =
      build_storyboard(&seq_doc, &mut engine, TextRenderMode::BrowserClean).expect("storyboard");
    assert_eq!(sb.steps.len(), 3);

    // 3. Multi-file PR / commit storyboard (`--git HEAD~1..HEAD --multi-file`), verifying
    //    Cover + IDE Tabs + lockfile filtering + 0 errors / 0 warnings under strict render audit.
    let client_ts = repo.join("client.ts");
    fs::write(
      &client_ts,
      "export async function verifyToken(token: string): Promise<boolean> {\n  const res = await fetch('/api/verify', { method: 'POST', body: token });\n  return res.ok;\n}\n",
    )
    .expect("write client.ts");
    fs::write(
      &auth_rs,
      "use subtle::ConstantTimeEq;\n\npub fn verify(sig: &[u8], expected: &[u8]) -> bool {\n  if sig.is_empty() {\n    return false;\n  }\n  sig.len() == expected.len() && bool::from(sig.ct_eq(expected))\n}\n",
    )
    .expect("v4 auth.rs");
    fs::write(repo.join("Cargo.lock"), "# lockfile noise\nversion = 4\n").expect("write lock");
    git_ok(&["add", "auth.rs", "client.ts", "Cargo.lock"]);
    git_ok(&[
      "commit",
      "-m",
      "feat(auth): add TS client and empty-sig guard",
    ]);

    let pr_doc = extract_document(&ExtractOptions {
      file: repo.clone(),
      lines: None,
      git: Some("HEAD~1..HEAD".to_owned()),
      sequence: false,
      multi_file: true,
      max_steps: 6,
      focus: Vec::new(),
      focus_mode: FocusMode::Spotlight,
      lang: None,
      slug: None,
      title: None,
      preset: Some(CanvasPreset::Video16x9),
      theme: Some(ThemePreset::TokyoNight),
      font_family: None,
      dedent: true,
    })
    .expect("extract multi-file storyboard");

    assert_eq!(pr_doc.theme.chrome, codecard_core::ir::ChromeStyle::Tabs);
    let Card::Sequence(ref pr_seq) = pr_doc.card else {
      panic!("expected sequence card for multi-file PR storyboard");
    };
    assert_eq!(
      pr_seq.steps.len(),
      3,
      "Cover + auth.rs + client.ts (Cargo.lock skipped)"
    );
    assert!(pr_seq.steps[0].cover.is_some());
    assert_eq!(
      pr_seq.steps[0].cover.as_ref().expect("cover").title,
      "feat(auth): add TS client and empty-sig guard"
    );
    let step_files: Vec<Option<&str>> = pr_seq.steps[1..]
      .iter()
      .map(|s| s.filename.as_deref())
      .collect();
    assert_eq!(step_files, vec![Some("auth.rs"), Some("client.ts")]);

    let pr_rep = codecard_core::lint::validate_document_with_options(&pr_doc, &mut engine, true);
    assert!(
      pr_rep.is_strict_ok(),
      "multi-file git storyboard must pass strict 24-gate + render audit: {:?}",
      pr_rep.diagnostics
    );

    let _ = fs::remove_dir_all(&repo);
  }
}
