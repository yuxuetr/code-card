//! Machine-readable diagnostic codes, reports, and summary formatting shared across
//! IR parsing, semantic validation, layout linting, and CLI/MCP JSON outputs.

use std::collections::BTreeMap;
use std::fmt;

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Severity of a diagnostic emitted by `codecard-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticSeverity {
  Error,
  Warning,
}

/// Stable machine-readable diagnostic codes defined in `docs/ir-spec-v0.1.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticCode {
  /// YAML/JSON syntax error, unknown field, missing required field, or out-of-range value.
  IrSchemaError,
  /// Language did not match the bundled `two-face` grammar set or built-in aliases (`ansi`/`text`).
  UnsupportedLanguage,
  /// Line number out of bounds, inverted line interval, or `match`/`range` pattern not found.
  AnchorNotFound,
  /// Code content is empty/whitespace-only, or `diff` lacks both `before`/`after` and `patch`.
  EmptyCode,
  /// Measured line width exceeds usable canvas content width with `wrap: "none"`.
  LineOverflow,
  /// Effective font size after adaptive scaling is below `canvas.min_font_size`.
  FontBelowMin,
  /// Visible line count exceeds the preset's recommended readability budget.
  ExcessiveDensity,
  /// Missing glyph (`.notdef` / `glyph_id == 0`) or unsupported color emoji / `U+FE0F`.
  MissingGlyph,
  /// Requested custom code font family was not found in bundled, loaded, or system fonts.
  FontNotFound,
  /// Annotation callout or focus label overlaps another label or obscures code tokens.
  AnnotationCollision,
  /// Text/band/dimmed contrast falls below WCAG-AA thresholds.
  ContrastBelowAa,
  /// An `overrides` entry references a deleted or non-existent annotation or focus label key.
  OrphanOverride,
  /// Title, code, annotation, or terminal output matched an entry in `meta.forbidden`.
  ForbiddenTerm,
  /// Invalid sequence timestamp, non-monotonic timeline, overlong transition, or `< 2` steps.
  InvalidTimeline,
  /// Visual data-structure pointer, range, highlight, or matrix coordinate is out of bounds or ragged.
  VisualOutOfBounds,
  /// Visual data-structure panel exceeds readable element/dimension density budget.
  VisualDensityExceeded,
  /// Duplicate key in the same YAML mapping or JSON object (first + repeated line numbers).
  DuplicateKey,
  /// Pre-parse IR hygiene issue (stray Markdown code fences, YAML Tab indent, unquoted `version: 0.1`).
  IrSyntaxHygiene,
  /// Semantic `match` or `range` anchor omits `occurrence` while matching multiple lines.
  AmbiguousAnchor,
  /// Layout engine error or pure-vector SVG render invariant violation (`NaN`, `<foreignObject>`, duplicate `id`).
  RenderInvariantViolation,
  /// Unresolved LLM placeholder or truncation stub (`// ...`, `FIXME`, `<YOUR_...>`) in card content.
  PlaceholderContent,
  /// Consecutive `sequence` steps have identical resolved semantic and visual state.
  RedundantStep,
  /// Step sets fields ignored by its active mode (e.g., `code`/`focus`/`visual` on a `cover` step).
  DeadField,
}

impl DiagnosticCode {
  /// Returns the canonical `SCREAMING_SNAKE_CASE` identifier for this code.
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::IrSchemaError => "IR_SCHEMA_ERROR",
      Self::UnsupportedLanguage => "UNSUPPORTED_LANGUAGE",
      Self::AnchorNotFound => "ANCHOR_NOT_FOUND",
      Self::EmptyCode => "EMPTY_CODE",
      Self::LineOverflow => "LINE_OVERFLOW",
      Self::FontBelowMin => "FONT_BELOW_MIN",
      Self::ExcessiveDensity => "EXCESSIVE_DENSITY",
      Self::MissingGlyph => "MISSING_GLYPH",
      Self::FontNotFound => "FONT_NOT_FOUND",
      Self::AnnotationCollision => "ANNOTATION_COLLISION",
      Self::ContrastBelowAa => "CONTRAST_BELOW_AA",
      Self::OrphanOverride => "ORPHAN_OVERRIDE",
      Self::ForbiddenTerm => "FORBIDDEN_TERM",
      Self::InvalidTimeline => "INVALID_TIMELINE",
      Self::VisualOutOfBounds => "VISUAL_OUT_OF_BOUNDS",
      Self::VisualDensityExceeded => "VISUAL_DENSITY_EXCEEDED",
      Self::DuplicateKey => "DUPLICATE_KEY",
      Self::IrSyntaxHygiene => "IR_SYNTAX_HYGIENE",
      Self::AmbiguousAnchor => "AMBIGUOUS_ANCHOR",
      Self::RenderInvariantViolation => "RENDER_INVARIANT_VIOLATION",
      Self::PlaceholderContent => "PLACEHOLDER_CONTENT",
      Self::RedundantStep => "REDUNDANT_STEP",
      Self::DeadField => "DEAD_FIELD",
    }
  }
}

impl fmt::Display for DiagnosticCode {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.as_str())
  }
}

/// A single structured diagnostic item suitable for humans, CLI `--json`, and MCP tools.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct Diagnostic {
  pub code: DiagnosticCode,
  pub severity: DiagnosticSeverity,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub path: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub line: Option<usize>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub column: Option<usize>,
  pub message: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub suggestion: Option<String>,
  #[serde(default)]
  pub fixable: bool,
}

impl Diagnostic {
  /// Constructs an `Error`-level diagnostic.
  #[must_use]
  pub fn error(
    code: DiagnosticCode,
    path: Option<impl Into<String>>,
    message: impl Into<String>,
    suggestion: Option<impl Into<String>>,
  ) -> Self {
    Self {
      code,
      severity: DiagnosticSeverity::Error,
      path: path.map(Into::into),
      line: None,
      column: None,
      message: message.into(),
      suggestion: suggestion.map(Into::into),
      fixable: false,
    }
  }

  /// Constructs a `Warning`-level diagnostic.
  #[must_use]
  pub fn warning(
    code: DiagnosticCode,
    path: Option<impl Into<String>>,
    message: impl Into<String>,
    suggestion: Option<impl Into<String>>,
  ) -> Self {
    Self {
      code,
      severity: DiagnosticSeverity::Warning,
      path: path.map(Into::into),
      line: None,
      column: None,
      message: message.into(),
      suggestion: suggestion.map(Into::into),
      fixable: false,
    }
  }

  /// Attaches 1-based source line and column numbers.
  #[must_use]
  pub fn with_location(mut self, line: Option<usize>, column: Option<usize>) -> Self {
    self.line = line;
    self.column = column;
    self
  }

  /// Marks whether `--fix` can safely resolve this diagnostic automatically.
  #[must_use]
  pub fn with_fixable(mut self, fixable: bool) -> Self {
    self.fixable = fixable;
    self
  }
}

/// Aggregated validation report returned by parsing, structural checks, and layout linting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct ValidationReport {
  pub ok: bool,
  pub error_count: usize,
  pub warning_count: usize,
  pub summary: String,
  pub diagnostics: Vec<Diagnostic>,
}

impl ValidationReport {
  /// Builds a [`ValidationReport`] from a list of diagnostics, computing counts and a compact summary.
  #[must_use]
  pub fn from_diagnostics(diagnostics: Vec<Diagnostic>) -> Self {
    let mut error_codes: BTreeMap<DiagnosticCode, usize> = BTreeMap::new();
    let mut warning_codes: BTreeMap<DiagnosticCode, usize> = BTreeMap::new();
    let mut error_count = 0usize;
    let mut warning_count = 0usize;

    for diag in &diagnostics {
      match diag.severity {
        DiagnosticSeverity::Error => {
          error_count += 1;
          *error_codes.entry(diag.code).or_insert(0) += 1;
        }
        DiagnosticSeverity::Warning => {
          warning_count += 1;
          *warning_codes.entry(diag.code).or_insert(0) += 1;
        }
      }
    }

    let summary = format_summary(error_count, &error_codes, warning_count, &warning_codes);
    Self {
      ok: error_count == 0,
      error_count,
      warning_count,
      summary,
      diagnostics,
    }
  }

  /// Returns `true` when there are zero errors and zero warnings (`--strict` clean).
  #[must_use]
  pub fn is_strict_ok(&self) -> bool {
    self.error_count == 0 && self.warning_count == 0
  }
}

fn format_summary(
  error_count: usize,
  error_codes: &BTreeMap<DiagnosticCode, usize>,
  warning_count: usize,
  warning_codes: &BTreeMap<DiagnosticCode, usize>,
) -> String {
  if error_count == 0 && warning_count == 0 {
    return "ok (0 errors, 0 warnings)".to_string();
  }

  let mut parts = Vec::new();
  if error_count > 0 {
    let noun = if error_count == 1 { "error" } else { "errors" };
    parts.push(format!(
      "{error_count} {noun} ({})",
      format_code_list(error_codes)
    ));
  }
  if warning_count > 0 {
    let noun = if warning_count == 1 {
      "warning"
    } else {
      "warnings"
    };
    parts.push(format!(
      "{warning_count} {noun} ({})",
      format_code_list(warning_codes)
    ));
  }
  parts.join(", ")
}

fn format_code_list(codes: &BTreeMap<DiagnosticCode, usize>) -> String {
  codes
    .iter()
    .map(|(code, count)| {
      if *count > 1 {
        format!("{} x{count}", code.as_str())
      } else {
        code.as_str().to_string()
      }
    })
    .collect::<Vec<_>>()
    .join(", ")
}
