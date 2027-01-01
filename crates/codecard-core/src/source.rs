//! Pure in-memory source-code slicing, language inference, and starter card synthesis.
//!
//! Shared single source of truth between `codecard-cli` (`codecard from-file`) and
//! `codecard-studio` (`CodeCard.app` source import & drag-and-drop). Keeps zero
//! filesystem/process dependencies so `codecard-core` remains 100% `wasm32`-clean.

use std::path::Path;

use crate::IR_VERSION;
use crate::ir::{
  CanvasConfig, CanvasPreset, Card, Document, Meta, Overrides, SingleCard, ThemeConfig, ThemePreset,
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
    Some("ts") => "typescript",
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
  let base: String = stem
    .chars()
    .map(|c| {
      if c.is_ascii_alphanumeric() {
        c.to_ascii_lowercase()
      } else {
        '-'
      }
    })
    .collect();
  let trimmed = base.trim_matches('-');
  let clean = if trimmed.is_empty() {
    "code-card"
  } else {
    trimmed
  };
  match suffix {
    Some(sfx) if !sfx.is_empty() => format!("{clean}-{sfx}"),
    _ => clean.to_owned(),
  }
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
}
