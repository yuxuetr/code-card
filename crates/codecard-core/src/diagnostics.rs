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
  /// Card snippet or `line_start` diverges from the real repository source file under `--source-root`.
  SourceMismatch,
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
      Self::SourceMismatch => "SOURCE_MISMATCH",
    }
  }
}

impl fmt::Display for DiagnosticCode {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.as_str())
  }
}

/// Structured reference entry powering `codecard validate --explain <CODE>` and MCP docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DiagnosticCodeInfo {
  pub code: &'static str,
  pub default_severity: &'static str,
  pub fixable: bool,
  pub summary: &'static str,
  pub ai_failure_pattern: &'static str,
  pub how_to_fix: &'static str,
}

const DIAGNOSTIC_CATALOG: &[DiagnosticCodeInfo] = &[
  DiagnosticCodeInfo {
    code: "IR_SCHEMA_ERROR",
    default_severity: "error",
    fixable: false,
    summary: "YAML/JSON syntax error, unknown field, missing required field, invalid range, or unsafe meta.slug.",
    ai_failure_pattern: "Misspelled keys (`titel`, `lang`), invalid enum variants, or path-unsafe slugs like `../card` or `{{bad}}`.",
    how_to_fix: "Follow the `line`/`column` and `Did you mean` hint, or check `codecard schema`.",
  },
  DiagnosticCodeInfo {
    code: "DUPLICATE_KEY",
    default_severity: "error",
    fixable: false,
    summary: "Duplicate key inside the same YAML mapping (block or inline flow) or JSON object.",
    ai_failure_pattern: "LLM emits two `focus:` or `title:` blocks in the same mapping, which serde would silently overwrite.",
    how_to_fix: "Merge or delete the duplicate key at the reported line so each mapping key appears once.",
  },
  DiagnosticCodeInfo {
    code: "IR_SYNTAX_HYGIENE",
    default_severity: "error/warning",
    fixable: true,
    summary: "Pre-parse IR hygiene issue: stray Markdown code fences (```yaml), leading YAML Tab indentation, or unquoted float `version: 1.0` / `0.1`.",
    ai_failure_pattern: "Agent copies Markdown ```yaml fences into `.codecard.yaml`, mixes tabs into YAML structure, or omits quotes on `version: \"1.0\"`.",
    how_to_fix: "Run `codecard validate <file> --fix` to strip fences, normalize YAML tabs (preserving code block tabs), and quote `version: \"1.0\"` (or `\"0.1\"`).",
  },
  DiagnosticCodeInfo {
    code: "UNSUPPORTED_LANGUAGE",
    default_severity: "error",
    fixable: false,
    summary: "Declared `language` does not match any bundled syntax grammar or built-in alias (`ansi`/`text`).",
    ai_failure_pattern: "Typo (`rsut`, `pyhton`) or non-standard alias.",
    how_to_fix: "Replace with the suggested valid language name or `text`/`ansi`.",
  },
  DiagnosticCodeInfo {
    code: "ANCHOR_NOT_FOUND",
    default_severity: "error",
    fixable: false,
    summary: "Line number out of bounds, inverted interval, or `match`/`range` substring not found in code.",
    ai_failure_pattern: "AI guessed a line number or paraphrased a code line in `match`.",
    how_to_fix: "Copy the exact substring shown in the `Closest line (LN): ...` suggestion.",
  },
  DiagnosticCodeInfo {
    code: "AMBIGUOUS_ANCHOR",
    default_severity: "warning",
    fixable: false,
    summary: "Semantic `match` or `range` omits explicit `occurrence` while matching more than one line/position.",
    ai_failure_pattern: "Short anchor like `match: \"return\"` hits 3 lines and silently highlights the wrong line unless caught.",
    how_to_fix: "Use a longer unique substring or explicitly set `occurrence: 1` (or `start_occurrence`/`end_occurrence`).",
  },
  DiagnosticCodeInfo {
    code: "EMPTY_CODE",
    default_severity: "error",
    fixable: false,
    summary: "Code block is empty/whitespace-only, or `diff` lacks both `before`+`after` and `patch`.",
    ai_failure_pattern: "Left `code: \"\"` or omitted `before`/`after` on a `diff` card.",
    how_to_fix: "Provide non-empty `code`, a `cover` spec (for cover slides), or valid `diff` inputs.",
  },
  DiagnosticCodeInfo {
    code: "PLACEHOLDER_CONTENT",
    default_severity: "warning",
    fixable: false,
    summary: "Unresolved LLM truncation comment or placeholder stub (`// ...`, `# ...`, `/* ... */`, `TODO_PLACEHOLDER`, `FIXME`, `<YOUR_...>`).",
    ai_failure_pattern: "Model truncates real logic with `// ... rest of function` or leaves `<YOUR_API_KEY>` unreplaced.",
    how_to_fix: "Replace with complete real code (extract via `codecard from-file`), or set `meta.allow_placeholders: true` if intentional.",
  },
  DiagnosticCodeInfo {
    code: "DEAD_FIELD",
    default_severity: "warning",
    fixable: true,
    summary: "A `cover` step sets code-pane fields (`code`, `focus`, `cursor`, `annotations`, `visual`, etc.) that are ignored at render time.",
    ai_failure_pattern: "Copy-pasting a code step into a cover slide without deleting `focus`/`visual`.",
    how_to_fix: "Remove ignored fields from the cover step or run `codecard validate <file> --fix`.",
  },
  DiagnosticCodeInfo {
    code: "REDUNDANT_STEP",
    default_severity: "warning",
    fixable: false,
    summary: "Consecutive `sequence` steps have identical resolved code, title, focus, cursor, annotations, values, visual, and camera state.",
    ai_failure_pattern: "Looping or duplicating a step in a storyboard without mutating any highlighted/visual element.",
    how_to_fix: "Update focus, cursor, visual state, values, title, or code on the step — or merge the duplicate step.",
  },
  DiagnosticCodeInfo {
    code: "LINE_OVERFLOW",
    default_severity: "error",
    fixable: true,
    summary: "Measured line width exceeds usable canvas content width with `canvas.wrap: \"none\"`.",
    ai_failure_pattern: "Long lines on narrow presets (`ppt-half`, `video-9x16`, `social-3x4`) with wrapping disabled.",
    how_to_fix: "Run `codecard validate <file> --fix` (switches to `canvas.wrap: \"auto\"`) or widen `canvas.width`.",
  },
  DiagnosticCodeInfo {
    code: "FONT_BELOW_MIN",
    default_severity: "error",
    fixable: false,
    summary: "Adaptive scaling pushed effective code font size below `canvas.min_font_size`.",
    ai_failure_pattern: "Stuffing 40+ lines onto a single 16:9 slide.",
    how_to_fix: "Add `focus.context_lines: 2`, fold boilerplate with `fold`, or split into a multi-step `sequence`.",
  },
  DiagnosticCodeInfo {
    code: "EXCESSIVE_DENSITY",
    default_severity: "warning",
    fixable: false,
    summary: "Visible code line count exceeds the preset's recommended readability budget.",
    ai_failure_pattern: "Putting an entire source file on one card instead of a focused slice.",
    how_to_fix: "Trim lines via `codecard from-file --lines`, `focus.context_lines`, or split into `sequence`.",
  },
  DiagnosticCodeInfo {
    code: "MISSING_GLYPH",
    default_severity: "error",
    fixable: false,
    summary: "Missing `.notdef` glyph or unsupported color emoji / variation selector `U+FE0F`.",
    ai_failure_pattern: "Using color emojis (`🚀`, `⚠️`) in code or titles rendered by vector PDF/PNG engines.",
    how_to_fix: "Replace color emojis with monochrome symbols (`✓`, `✗`, `⚠`, `→`, `①`) or pass `--font-dir`.",
  },
  DiagnosticCodeInfo {
    code: "FONT_NOT_FOUND",
    default_severity: "warning",
    fixable: false,
    summary: "Requested custom `theme.font_family` was not found in bundled, loaded, or local system fonts.",
    ai_failure_pattern: "Specifying a font family name that is not installed on the current host.",
    how_to_fix: "Pass `--font-file` / `--font-dir`, install the font, or run `codecard fonts` to list available families.",
  },
  DiagnosticCodeInfo {
    code: "ANNOTATION_COLLISION",
    default_severity: "error",
    fixable: true,
    summary: "Annotation callout or focus label overlaps another label or obscures code tokens.",
    ai_failure_pattern: "Multiple `placement: \"right\"` annotations on adjacent long lines or conflicting manual `overrides`.",
    how_to_fix: "Run `codecard validate <file> --fix` to switch colliding callouts to clean `below` rows.",
  },
  DiagnosticCodeInfo {
    code: "CONTRAST_BELOW_AA",
    default_severity: "warning",
    fixable: false,
    summary: "Foreground/background or dimmed-context contrast falls below WCAG-AA thresholds.",
    ai_failure_pattern: "Setting `focus.dim_opacity` too low on light themes or low-contrast custom `theme.tokens`.",
    how_to_fix: "Raise `focus.dim_opacity` (`>= 0.38` dark, `>= 0.58` light/PDF) or use a built-in WCAG-AA preset.",
  },
  DiagnosticCodeInfo {
    code: "ORPHAN_OVERRIDE",
    default_severity: "warning",
    fixable: true,
    summary: "An `overrides.annotations` or `overrides.focus_labels` key references a deleted or renamed item.",
    ai_failure_pattern: "Editing `card` annotations/focus after Studio saved positional overrides.",
    how_to_fix: "Run `codecard validate <file> --fix` or `codecard fmt --prune-overrides --write`.",
  },
  DiagnosticCodeInfo {
    code: "FORBIDDEN_TERM",
    default_severity: "error",
    fixable: false,
    summary: "Text in title, code, labels, values, visual dock, or terminal matched an entry in `meta.forbidden`.",
    ai_failure_pattern: "Leaking internal tokens, secrets, or disallowed strings configured in `meta.forbidden`.",
    how_to_fix: "Remove or redact the matched term at the reported field path.",
  },
  DiagnosticCodeInfo {
    code: "INVALID_TIMELINE",
    default_severity: "error",
    fixable: false,
    summary: "Sequence has `< 2` steps, duplicate step ID, malformed/non-monotonic `at`, or `transition_ms >= duration_ms`.",
    ai_failure_pattern: "Duplicate `id: \"step1\"`, reversed timestamps, or `duration_ms: 400` shorter than `transition_ms: 650`.",
    how_to_fix: "Give each step a unique `id`, monotonic `MM:SS.mmm` timestamps, and `duration_ms > transition_ms` (>= 600 ms).",
  },
  DiagnosticCodeInfo {
    code: "VISUAL_OUT_OF_BOUNDS",
    default_severity: "error",
    fixable: false,
    summary: "Visual pointer, range, highlight, active edge, matrix coord, or graph node/edge reference is out of bounds or invalid.",
    ai_failure_pattern: "Array pointer `index: 6` on a 5-element array, ragged matrix rows, or graph edge referencing unknown node ID.",
    how_to_fix: "Fix the index/coordinate/node ID at the reported widget path to stay within bounds.",
  },
  DiagnosticCodeInfo {
    code: "VISUAL_DENSITY_EXCEEDED",
    default_severity: "warning",
    fixable: false,
    summary: "Visual panel exceeds readable element/dimension limits (`array <= 16`, `matrix <= 8x10`, `list <= 10`, `tree <= 15`, `graph <= 10n/20e`).",
    ai_failure_pattern: "Dumping a large runtime data structure into a teaching slide.",
    how_to_fix: "Shrink the teaching input size, switch to `placement: \"bottom\"`, or delegate large graphs to `SpecDraw`.",
  },
  DiagnosticCodeInfo {
    code: "RENDER_INVARIANT_VIOLATION",
    default_severity: "error",
    fixable: false,
    summary: "Layout failed or rendered SVG violated pure-vector invariants (`<foreignObject>`, `NaN`/`Infinity`, duplicate DOM `id`, invalid `viewBox`).",
    ai_failure_pattern: "Extreme canvas/layout dimensions or broken storyboard state triggering invalid SVG geometry.",
    how_to_fix: "Resolve upstream schema/layout errors and re-run `codecard validate --verify-render`.",
  },
  DiagnosticCodeInfo {
    code: "SOURCE_MISMATCH",
    default_severity: "error",
    fixable: false,
    summary: "Under `--source-root <dir>`, `filename` is missing or `code` / `line_start` diverges from the real repository file.",
    ai_failure_pattern: "AI typed code from memory instead of extracting verbatim source, or drifted `line_start` after refactoring.",
    how_to_fix: "Re-extract exact code via `codecard from-file <file> --lines <start>..=<end>` or update `line_start`.",
  },
];

/// Returns all 24 standard CodeCard diagnostic code descriptions.
#[must_use]
pub const fn all_diagnostic_codes() -> &'static [DiagnosticCodeInfo] {
  DIAGNOSTIC_CATALOG
}

/// Looks up a diagnostic explanation by code name (case-insensitive, `-` or `_` accepted).
#[must_use]
pub fn explain_diagnostic_code(raw: &str) -> Option<&'static DiagnosticCodeInfo> {
  let normalized = raw.trim().replace('-', "_").to_ascii_uppercase();
  DIAGNOSTIC_CATALOG
    .iter()
    .find(|info| info.code == normalized)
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
