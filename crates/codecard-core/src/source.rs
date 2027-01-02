//! Pure in-memory source-code slicing, language inference, and starter card synthesis.
//!
//! Shared single source of truth between `codecard-cli` (`codecard from-file`) and
//! `codecard-studio` (`CodeCard.app` source import & drag-and-drop). Keeps zero
//! filesystem/process dependencies so `codecard-core` remains 100% `wasm32`-clean.

use std::path::Path;

use crate::IR_VERSION;
use crate::diff::{DiffLineKind, parse_unified_patch};
use crate::ir::{
  Anchor, CanvasConfig, CanvasPreset, Card, ChromeStyle, CoverSpec, DiffMark, DiffMarkKind,
  Document, FocusItem, FocusMode, FocusSpec, Meta, Overrides, SequenceCard, SequenceStep,
  SingleCard, ThemeConfig, ThemePreset, Tone, TransitionKind,
};

/// Result of converting raw source text into a single-card [`Document`].
#[derive(Debug, Clone, PartialEq)]
pub struct SourceImportResult {
  pub document: Document,
  pub language: &'static str,
  pub total_lines: usize,
  pub shown_lines: usize,
  pub truncated: bool,
}

/// Returns `true` when `path` explicitly carries a CodeCard IR extension
/// (`.codecard`, `.codecard.yaml`, `.codecard.yml`, `.codecard.json`).
#[must_use]
pub fn has_explicit_ir_extension(path: &Path) -> bool {
  let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
    return false;
  };
  let lower = name.to_ascii_lowercase();
  lower.ends_with(".codecard")
    || lower.ends_with(".codecard.yaml")
    || lower.ends_with(".codecard.yml")
    || lower.ends_with(".codecard.json")
}

/// Returns `true` when `path` has a generic YAML/JSON extension that might hold CodeCard IR.
#[must_use]
pub fn has_yaml_or_json_extension(path: &Path) -> bool {
  matches!(
    path
      .extension()
      .and_then(|e| e.to_str())
      .map(str::to_ascii_lowercase)
      .as_deref(),
    Some("yaml" | "yml" | "json")
  )
}

/// Infers a `two-face`/`syntect` language token from a filename or path.
#[must_use]
pub fn infer_language_from_path(path: &Path) -> &'static str {
  if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
    let lower = name.to_ascii_lowercase();
    if lower == "dockerfile" || lower.starts_with("dockerfile.") {
      return "dockerfile";
    }
    if lower == "makefile" {
      return "make";
    }
  }
  match path
    .extension()
    .and_then(|e| e.to_str())
    .map(str::to_ascii_lowercase)
    .as_deref()
  {
    Some("rs") => "rust",
    Some("ts" | "mts" | "cts") => "typescript",
    Some("tsx") => "tsx",
    Some("js" | "mjs" | "cjs") => "javascript",
    Some("jsx") => "jsx",
    Some("py") => "python",
    Some("go") => "go",
    Some("sql") => "sql",
    Some("sh" | "bash" | "zsh") => "bash",
    Some("yaml" | "yml") => "yaml",
    Some("json") => "json",
    Some("toml") => "toml",
    Some("c" | "h") => "c",
    Some("cc" | "cpp" | "cxx" | "hpp") => "cpp",
    Some("java") => "java",
    Some("kt" | "kts") => "kotlin",
    Some("swift") => "swift",
    Some("rb") => "ruby",
    Some("php") => "php",
    Some("css") => "css",
    Some("html" | "htm") => "html",
    Some("xml" | "svg") => "xml",
    Some("md" | "mdx") => "markdown",
    Some("diff" | "patch") => "diff",
    _ => "txt",
  }
}

/// Normalizes a path into a clean forward-slash display label without leading `./`.
#[must_use]
pub fn display_path_label(path: &Path) -> String {
  path
    .to_string_lossy()
    .trim_start_matches("./")
    .replace('\\', "/")
}

/// Derives a clean kebab-case export slug from a file path and optional suffix.
#[must_use]
pub fn derive_slug(path: &Path, suffix: Option<&str>) -> String {
  let stem = path
    .file_stem()
    .and_then(|s| s.to_str())
    .unwrap_or("code-card");
  let clean = sanitize_slug_segment(stem);
  let base = if clean.is_empty() {
    "code-card"
  } else {
    clean.as_str()
  };
  match suffix.map(sanitize_slug_segment) {
    Some(sfx) if !sfx.is_empty() => format!("{base}-{sfx}"),
    _ => base.to_owned(),
  }
}

fn sanitize_slug_segment(raw: &str) -> String {
  let mut out = String::with_capacity(raw.len());
  let mut prev_dash = false;
  for c in raw.chars() {
    if c.is_ascii_alphanumeric() {
      out.push(c.to_ascii_lowercase());
      prev_dash = false;
    } else if !prev_dash && !out.is_empty() {
      out.push('-');
      prev_dash = true;
    }
  }
  out.trim_matches('-').to_owned()
}

/// Slices 1-based inclusive line ranges from `content`, optionally stripping common leading
/// indentation, and returns `(sliced_code, 1_based_line_start)`.
pub fn slice_lines(
  content: &str,
  range: Option<(usize, usize)>,
  dedent: bool,
) -> Result<(String, u32), String> {
  let all_lines: Vec<&str> = content.lines().collect();
  if all_lines.is_empty() {
    return Err("source file is empty".to_owned());
  }
  let (start_1, end_1) = match range {
    Some((s, e)) => {
      if s == 0 || e < s {
        return Err(format!("invalid line range ({s}, {e})"));
      }
      if s > all_lines.len() {
        return Err(format!(
          "start line {s} exceeds file line count ({})",
          all_lines.len()
        ));
      }
      (s, e.min(all_lines.len()))
    }
    None => (1, all_lines.len()),
  };
  let slice = &all_lines[(start_1 - 1)..end_1];
  let common_indent = if dedent {
    slice
      .iter()
      .filter(|l| !l.trim().is_empty())
      .map(|l| l.bytes().take_while(|&b| b == b' ' || b == b'\t').count())
      .min()
      .unwrap_or(0)
  } else {
    0
  };
  let out_lines: Vec<&str> = slice
    .iter()
    .map(|l| {
      if l.trim().is_empty() {
        ""
      } else {
        &l[common_indent.min(l.len())..]
      }
    })
    .collect();
  Ok((out_lines.join("\n"), start_1 as u32))
}

/// Synthesizes a validated single-card [`Document`] from an in-memory source file.
///
/// When `max_lines` is `Some(cap)` and the source exceeds `cap` lines, extracts the first
/// `cap` lines cleanly and adds an informative subtitle so interactive imports stay readable.
pub fn build_single_card_from_source(
  filename: &Path,
  content: &str,
  range: Option<(usize, usize)>,
  max_lines: Option<usize>,
  preset: CanvasPreset,
  theme: ThemePreset,
  font_family: Option<String>,
) -> Result<SourceImportResult, String> {
  let total_lines = content.lines().count();
  if total_lines == 0 || content.trim().is_empty() {
    return Err(format!(
      "source file '{}' is empty or whitespace-only",
      filename.display()
    ));
  }

  let (effective_range, truncated) = match (range, max_lines) {
    (Some(r), _) => (Some(r), false),
    (None, Some(cap)) if cap > 0 && total_lines > cap => (Some((1, cap)), true),
    (None, _) => (None, false),
  };

  let (sliced, line_start) = slice_lines(content, effective_range, true)?;
  if sliced.trim().is_empty() {
    return Err(format!(
      "extracted slice from '{}' is empty",
      filename.display()
    ));
  }
  let shown_lines = sliced.lines().count();
  let language = infer_language_from_path(filename);
  let display_name = filename
    .file_name()
    .and_then(|s| s.to_str())
    .map(ToOwned::to_owned)
    .unwrap_or_else(|| display_path_label(filename));
  let slug = derive_slug(filename, None);

  let (title, subtitle) = if truncated {
    (
      display_name.clone(),
      Some(format!(
        "Imported lines 1–{shown_lines} of {total_lines} · edit freely"
      )),
    )
  } else if let Some((s, e)) = range {
    (format!("{display_name} (L{s}–L{e})"), None)
  } else {
    (display_name.clone(), None)
  };

  let document = Document {
    version: IR_VERSION.to_owned(),
    meta: Meta {
      slug,
      title,
      subtitle,
      badges: Vec::new(),
      caption: None,
      watermark: None,
      alt: None,
      forbidden: Vec::new(),
      allow_placeholders: false,
    },
    canvas: CanvasConfig {
      preset,
      transparent: true,
      min_font_size: Some(preset.recommended_min_font_size()),
      ..CanvasConfig::default()
    },
    theme: ThemeConfig {
      preset: theme,
      font_family: font_family
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned),
      ..ThemeConfig::default()
    },
    card: Card::Single(SingleCard {
      filename: Some(display_name),
      language: language.to_owned(),
      line_start,
      code: sliced,
      cursor: None,
      focus: None,
      diff: Vec::new(),
      fold: Vec::new(),
      annotations: Vec::new(),
      values: Vec::new(),
      visual: None,
      terminal: None,
    }),
    overrides: Overrides::default(),
  };

  Ok(SourceImportResult {
    document,
    language,
    total_lines,
    shown_lines,
    truncated,
  })
}

/// One changed file extracted from a Git commit or range for multi-file PR storyboard synthesis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFileChange {
  /// Repository-relative display path (e.g. `src/api.rs`, `web/client.ts`).
  pub path: String,
  /// Short Git status letter (`A`, `M`, `D`, `R`).
  pub status: String,
  /// Unified diff patch text for this file (from `git diff -U3` / `git show -U3`).
  pub patch: String,
  /// Optional post-change file content fallback when patch has no hunks (e.g. newly added file).
  pub after_content: Option<String>,
}

/// Configuration for pure-Rust multi-file Git PR / commit storyboard synthesis.
#[derive(Debug, Clone)]
pub struct GitStoryboardOptions {
  pub range_label: String,
  pub commit_subject: Option<String>,
  pub max_steps: usize,
  pub preset: CanvasPreset,
  pub theme: ThemePreset,
  pub font_family: Option<String>,
  pub focus_mode: FocusMode,
  pub dedent: bool,
  pub slug: Option<String>,
  pub title: Option<String>,
}

/// Pure-Rust, zero-subprocess synthesizer that turns a set of changed repository files
/// into a strict-valid multi-file `sequence` storyboard:
/// - Slide 1: Typographic [`CoverSpec`] overview (commit subject, file count, `+added/-removed`, file tags)
/// - Slides 2..=N: Per-file IDE Multi-File Tab steps with focused diff hunks and `DiffMark`s.
pub fn synthesize_git_multifile_storyboard(
  changes: &[GitFileChange],
  opts: &GitStoryboardOptions,
) -> Result<Document, String> {
  if changes.is_empty() {
    return Err(format!(
      "no changed text files found for Git range '{}'",
      opts.range_label
    ));
  }

  let max_file_steps = opts.max_steps.clamp(2, 20).saturating_sub(1).max(1);
  let mut total_added = 0usize;
  let mut total_removed = 0usize;

  struct PreparedFileStep {
    path: String,
    language: String,
    code: String,
    added: usize,
    removed: usize,
    changed_lines: Vec<u32>,
    diff_marks: Vec<DiffMark>,
  }

  let mut prepared: Vec<PreparedFileStep> = Vec::new();
  for change in changes {
    let rows = parse_unified_patch(&change.patch, 1, 2, false);
    let added = rows
      .iter()
      .filter(|r| r.kind == DiffLineKind::Added)
      .count();
    let removed = rows
      .iter()
      .filter(|r| r.kind == DiffLineKind::Removed)
      .count();
    total_added += added;
    total_removed += removed;

    if prepared.len() >= max_file_steps {
      continue;
    }

    // Build a readable <= 16-line window from the post-change hunk (or fallback file head).
    let mut display_lines: Vec<(String, Option<DiffMarkKind>)> = Vec::new();
    for row in &rows {
      match row.kind {
        DiffLineKind::Context => display_lines.push((row.text.clone(), None)),
        DiffLineKind::Added => display_lines.push((row.text.clone(), Some(DiffMarkKind::Added))),
        DiffLineKind::Modified => {
          display_lines.push((row.text.clone(), Some(DiffMarkKind::Modified)))
        }
        DiffLineKind::Removed => {}
      }
    }

    if display_lines.is_empty()
      && let Some(ref raw) = change.after_content
    {
      for line in raw.lines().take(16) {
        display_lines.push((line.to_string(), Some(DiffMarkKind::Added)));
      }
    }

    if display_lines.is_empty() {
      // Deleted file fallback: show removed lines concisely so the step is never EMPTY_CODE.
      for row in rows.iter().take(16) {
        display_lines.push((row.text.clone(), Some(DiffMarkKind::Removed)));
      }
    }

    if display_lines.iter().all(|(l, _)| l.trim().is_empty()) {
      continue;
    }

    // Trim to at most 16 lines centered around the first changed line for crisp readability.
    const MAX_HUNK_LINES: usize = 16;
    if display_lines.len() > MAX_HUNK_LINES {
      let first_chg = display_lines
        .iter()
        .position(|(_, k)| k.is_some())
        .unwrap_or(0);
      let start = first_chg.saturating_sub(3);
      let end = (start + MAX_HUNK_LINES).min(display_lines.len());
      let start = end.saturating_sub(MAX_HUNK_LINES);
      display_lines = display_lines[start..end].to_vec();
    }

    let raw_joined = display_lines
      .iter()
      .map(|(l, _)| l.as_str())
      .collect::<Vec<_>>()
      .join("\n");
    let (code, _) = slice_lines(&raw_joined, None, opts.dedent)?;

    let mut diff_marks = Vec::new();
    let mut changed_lines = Vec::new();
    for (idx, (_, kind_opt)) in display_lines.iter().enumerate() {
      if let Some(kind) = *kind_opt {
        let line_no = (idx + 1) as u32;
        changed_lines.push(line_no);
        diff_marks.push(DiffMark {
          target: Anchor::Line { line: line_no },
          kind,
        });
      }
    }

    let language = infer_language_from_path(Path::new(&change.path)).to_string();
    prepared.push(PreparedFileStep {
      path: change.path.clone(),
      language,
      code,
      added,
      removed,
      changed_lines,
      diff_marks,
    });
  }

  if prepared.is_empty() {
    return Err(format!(
      "changed files in '{}' had no renderable text hunks",
      opts.range_label
    ));
  }

  let headline = opts
    .title
    .clone()
    .or_else(|| {
      opts
        .commit_subject
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
    })
    .unwrap_or_else(|| format!("Git PR Storyboard · {}", opts.range_label));

  let cover_tags: Vec<String> = prepared
    .iter()
    .take(4)
    .map(|f| {
      Path::new(&f.path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&f.path)
        .to_string()
    })
    .collect();

  let mut steps: Vec<SequenceStep> = Vec::with_capacity(prepared.len() + 1);
  steps.push(SequenceStep {
    id: "cover".to_string(),
    title: None,
    narration: None,
    at: None,
    duration_ms: Some(2600),
    transition: TransitionKind::Cut,
    transition_ms: 0,
    camera: None,
    cover: Some(CoverSpec {
      eyebrow: Some(format!("GIT STORYBOARD · {}", opts.range_label)),
      title: headline.clone(),
      subtitle: Some(format!(
        "{} file(s) changed · +{total_added} / -{total_removed} lines",
        changes.len()
      )),
      tags: cover_tags,
      tone: Tone::Accent,
    }),
    code: None,
    filename: None,
    language: None,
    cursor: None,
    focus: None,
    diff: Vec::new(),
    fold: Vec::new(),
    annotations: Vec::new(),
    values: Vec::new(),
    visual: None,
    terminal: None,
  });

  let multi_tab_chrome = prepared.len() >= 2;
  let primary_lang = prepared[0].language.clone();
  for (idx, item) in prepared.into_iter().enumerate() {
    let focus = build_line_ranges_focus(&item.changed_lines, opts.focus_mode);
    steps.push(SequenceStep {
      id: format!("file-{}", idx + 1),
      title: Some(format!(
        "{}. {} (+{}/-{})",
        idx + 1,
        item.path,
        item.added,
        item.removed
      )),
      narration: None,
      at: None,
      duration_ms: Some(3000),
      transition: if idx == 0 {
        TransitionKind::Fade
      } else {
        TransitionKind::MagicMove
      },
      transition_ms: 500,
      camera: None,
      cover: None,
      code: Some(item.code),
      filename: Some(item.path),
      language: Some(item.language),
      cursor: None,
      focus,
      diff: item.diff_marks,
      fold: Vec::new(),
      annotations: Vec::new(),
      values: Vec::new(),
      visual: None,
      terminal: None,
    });
  }

  let slug = opts
    .slug
    .clone()
    .unwrap_or_else(|| derive_slug(Path::new("git-pr"), Some(&opts.range_label)));

  Ok(Document {
    version: IR_VERSION.to_owned(),
    meta: Meta {
      slug,
      title: headline,
      subtitle: Some(format!(
        "{} · {} file(s) (+{total_added}/-{total_removed})",
        opts.range_label,
        changes.len()
      )),
      badges: Vec::new(),
      caption: None,
      watermark: None,
      alt: None,
      forbidden: Vec::new(),
      allow_placeholders: false,
    },
    canvas: CanvasConfig {
      preset: opts.preset,
      transparent: true,
      min_font_size: Some(opts.preset.recommended_min_font_size()),
      ..CanvasConfig::default()
    },
    theme: ThemeConfig {
      preset: opts.theme,
      chrome: if multi_tab_chrome {
        ChromeStyle::Tabs
      } else {
        ChromeStyle::Macos
      },
      font_family: opts
        .font_family
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned),
      ..ThemeConfig::default()
    },
    card: Card::Sequence(SequenceCard {
      filename: None,
      language: primary_lang,
      line_start: 1,
      fps: 30,
      progress_badge: true,
      steps,
    }),
    overrides: Overrides::default(),
  })
}

fn build_line_ranges_focus(changed: &[u32], mode: FocusMode) -> Option<FocusSpec> {
  if changed.is_empty() {
    return None;
  }
  let mut ranges: Vec<(u32, u32)> = Vec::new();
  for &ln in changed {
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
      tone: Tone::Success,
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

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn infers_languages_and_ir_extensions_accurately() {
    assert_eq!(infer_language_from_path(Path::new("src/main.rs")), "rust");
    assert_eq!(infer_language_from_path(Path::new("App.tsx")), "tsx");
    assert_eq!(
      infer_language_from_path(Path::new("Dockerfile.prod")),
      "dockerfile"
    );
    assert_eq!(infer_language_from_path(Path::new("Makefile")), "make");
    assert!(has_explicit_ir_extension(Path::new("demo.codecard.yaml")));
    assert!(has_explicit_ir_extension(Path::new("demo.codecard.json")));
    assert!(has_explicit_ir_extension(Path::new("demo.codecard")));
    assert!(!has_explicit_ir_extension(Path::new("src/main.rs")));
    assert!(has_yaml_or_json_extension(Path::new("package.json")));
  }

  #[test]
  fn builds_truncated_dedented_single_card_from_source() {
    let mut src = String::new();
    for i in 1..=50 {
      src.push_str(&format!("    let x_{i} = {i};\n"));
    }
    let res = build_single_card_from_source(
      Path::new("/tmp/worker.rs"),
      &src,
      None,
      Some(20),
      CanvasPreset::Ppt16x9,
      ThemePreset::Dracula,
      Some("Monaco".to_owned()),
    )
    .expect("import source");
    assert_eq!(res.language, "rust");
    assert_eq!(res.total_lines, 50);
    assert_eq!(res.shown_lines, 20);
    assert!(res.truncated);
    assert_eq!(res.document.meta.slug, "worker");
    assert_eq!(res.document.theme.preset, ThemePreset::Dracula);
    assert_eq!(res.document.theme.font_family.as_deref(), Some("Monaco"));
    if let Card::Single(ref c) = res.document.card {
      assert!(c.code.starts_with("let x_1 = 1;"));
      assert_eq!(c.line_start, 1);
    } else {
      panic!("expected single card");
    }
  }

  #[test]
  fn synthesizes_strict_valid_multifile_git_storyboard_with_cover_and_tabs() {
    use crate::lint::validate_document_with_options;
    use crate::text::TextEngine;

    let changes = vec![
      GitFileChange {
        path: "src/api.rs".to_owned(),
        status: "M".to_owned(),
        patch: "@@ -1,3 +1,4 @@\n pub fn handle_req(id: &str) -> bool {\n-  id == \"ok\"\n+  let clean = id.trim();\n+  !clean.is_empty()\n }".to_owned(),
        after_content: None,
      },
      GitFileChange {
        path: "web/client.ts".to_owned(),
        status: "A".to_owned(),
        patch: "@@ -0,0 +1,4 @@\n+export async function fetchOrder(id: string) {\n+  const res = await fetch(`/api/orders/${id}`);\n+  return res.json();\n+}".to_owned(),
        after_content: None,
      },
    ];
    let doc = synthesize_git_multifile_storyboard(
      &changes,
      &GitStoryboardOptions {
        range_label: "HEAD~1..HEAD".to_owned(),
        commit_subject: Some("feat(orders): add typed client and API validation".to_owned()),
        max_steps: 6,
        preset: CanvasPreset::Video16x9,
        theme: ThemePreset::TokyoNight,
        font_family: None,
        focus_mode: FocusMode::Spotlight,
        dedent: true,
        slug: None,
        title: None,
      },
    )
    .expect("synthesize git storyboard");

    assert_eq!(doc.meta.slug, "git-pr-head-1-head");
    assert_eq!(doc.theme.chrome, ChromeStyle::Tabs);
    let Card::Sequence(ref seq) = doc.card else {
      panic!("expected sequence card");
    };
    assert!(seq.progress_badge);
    assert_eq!(seq.steps.len(), 3, "cover + 2 files");
    assert!(seq.steps[0].cover.is_some());
    assert_eq!(seq.steps[1].filename.as_deref(), Some("src/api.rs"));
    assert_eq!(seq.steps[1].language.as_deref(), Some("rust"));
    assert_eq!(seq.steps[2].filename.as_deref(), Some("web/client.ts"));
    assert_eq!(seq.steps[2].language.as_deref(), Some("typescript"));

    let mut engine = TextEngine::with_default_fonts();
    let report = validate_document_with_options(&doc, &mut engine, true);
    assert!(
      report.is_strict_ok(),
      "expected 0 errors & 0 warnings with render audit: {:?}",
      report.diagnostics
    );
  }
}
