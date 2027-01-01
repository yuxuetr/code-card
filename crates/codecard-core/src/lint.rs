//! Deterministic readability, semantic, accessibility, and visual quality gates (`lint`)
//! plus safe, lossless `--fix` auto-remediation.
//!
//! Covers all 13 standard diagnostic codes defined in `docs/ir-spec-v0.1.md`, with
//! red -> green reverse-verification tests for every single rule.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::diagnostics::{Diagnostic, DiagnosticCode, ValidationReport};
use crate::highlight::{is_supported_language, suggest_language};
use crate::ir::{
  AnnotationPlacement, Card, Document, FocusSpec, TerminalDock, Tone, VisualPanel, VisualWidget,
  WrapMode,
};
use crate::layout::{CardLayout, build_diff_rows, layout_document_step};
use crate::text::{TextEngine, TextRenderMode};
use crate::theme::ResolvedTheme;

/// Description of one safe, lossless mutation performed by [`fix_document`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixAction {
  pub code: DiagnosticCode,
  pub path: String,
  pub description: String,
}

/// Output of [`fix_document`]: applied actions and post-fix [`ValidationReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixResult {
  pub actions: Vec<FixAction>,
  pub report: ValidationReport,
}

/// Parses a timeline timestamp (`"MM:SS.mmm"` or `"HH:MM:SS.mmm"` or `"MM:SS"`) into milliseconds.
#[must_use]
pub fn parse_timestamp_ms(raw: &str) -> Option<u64> {
  let trimmed = raw.trim();
  if trimmed.is_empty() {
    return None;
  }
  let parts: Vec<&str> = trimmed.split(':').collect();
  let (hours, minutes, sec_part) = match parts.as_slice() {
    [m, s] => (0u64, m.parse::<u64>().ok()?, *s),
    [h, m, s] => (h.parse::<u64>().ok()?, m.parse::<u64>().ok()?, *s),
    _ => return None,
  };
  if minutes >= 60 {
    return None;
  }
  let (secs, millis) = match sec_part
    .split_once('.')
    .or_else(|| sec_part.split_once(','))
  {
    Some((s, ms)) => {
      if ms.is_empty() || ms.len() > 3 || !ms.bytes().all(|b| b.is_ascii_digit()) {
        return None;
      }
      let secs_val = s.parse::<u64>().ok()?;
      let mut padded = ms.to_string();
      while padded.len() < 3 {
        padded.push('0');
      }
      (secs_val, padded.parse::<u64>().ok()?)
    }
    None => (sec_part.parse::<u64>().ok()?, 0u64),
  };
  if secs >= 60 {
    return None;
  }
  Some(((hours * 60 + minutes) * 60 + secs) * 1000 + millis)
}

/// Parses raw YAML/JSON IR source (including pre-parse hygiene & duplicate-key checks)
/// and runs all deterministic lint gates.
#[must_use]
pub fn validate_source(source: &str, text_engine: &mut TextEngine) -> ValidationReport {
  validate_source_with_options(source, text_engine, false)
}

/// Parses raw YAML/JSON IR source and runs all deterministic lint gates, optionally
/// executing full-step pure-vector SVG render invariant verification (`verify_render`).
#[must_use]
pub fn validate_source_with_options(
  source: &str,
  text_engine: &mut TextEngine,
  verify_render: bool,
) -> ValidationReport {
  let prescan = crate::ir::prescan_ir_source(source);
  let prescan_warnings: Vec<Diagnostic> = prescan
    .iter()
    .filter(|d| d.severity == crate::diagnostics::DiagnosticSeverity::Warning)
    .cloned()
    .collect();

  match Document::parse_with_diagnostics(source) {
    Ok(doc) => {
      let mut report = validate_document_with_options(&doc, text_engine, verify_render);
      if !prescan_warnings.is_empty() {
        let mut combined = prescan_warnings;
        combined.extend(report.diagnostics);
        report = ValidationReport::from_diagnostics(combined);
      }
      report
    }
    Err(report) => report,
  }
}

/// Runs all deterministic quality gates on a parsed [`Document`].
#[must_use]
pub fn validate_document(doc: &Document, text_engine: &mut TextEngine) -> ValidationReport {
  validate_document_with_options(doc, text_engine, false)
}

/// Runs all deterministic quality gates on a parsed [`Document`], optionally executing
/// full-step pure-vector SVG render invariant auditing (`verify_render`).
#[must_use]
pub fn validate_document_with_options(
  doc: &Document,
  text_engine: &mut TextEngine,
  verify_render: bool,
) -> ValidationReport {
  let mut diagnostics = Vec::new();

  // 1. Schema value-range checks (`IR_SCHEMA_ERROR`, including safe `meta.slug`).
  check_schema_ranges(doc, &mut diagnostics);

  // 2. Language checks (`UNSUPPORTED_LANGUAGE`).
  check_languages(doc, &mut diagnostics);

  // 3. Empty code / diff mutual-exclusion checks (`EMPTY_CODE`).
  check_empty_code(doc, &mut diagnostics);

  // 4. Forbidden term checks (`FORBIDDEN_TERM`) and LLM placeholder checks (`PLACEHOLDER_CONTENT`).
  check_forbidden_terms(doc, &mut diagnostics);
  check_placeholder_content(doc, &mut diagnostics);

  // 5. Sequence timeline, dead cover fields, and redundant consecutive step checks.
  check_timeline(doc, &mut diagnostics);
  check_dead_fields(doc, &mut diagnostics);
  check_redundant_steps(doc, &mut diagnostics);

  // 5b. Algorithm visual data-structure panel checks (`VISUAL_OUT_OF_BOUNDS`, `VISUAL_DENSITY_EXCEEDED`).
  check_visual_panels(doc, &mut diagnostics);

  // 6. Orphan overrides (`ORPHAN_OVERRIDE`).
  diagnostics.extend(doc.resolve_overrides().warnings);

  // 6b. Custom code font availability (`FONT_NOT_FOUND`).
  if let Some(requested_font) = text_engine
    .requested_code_family(doc.theme.font_family.as_deref())
    .map(str::to_owned)
    && !text_engine.is_empty_fontdb()
    && !text_engine.ensure_family_loaded(&requested_font)
    && !text_engine.has_family(&requested_font)
  {
    diagnostics.push(Diagnostic::warning(
      DiagnosticCode::FontNotFound,
      Some("theme.font_family"),
      format!(
        "Requested code font family '{requested_font}' was not found in bundled, loaded, or system fonts; falling back to '{}'",
        crate::text::DEFAULT_CODE_FONT_FAMILY
      ),
      Some("Pass `--font-file <path.ttf>` / `--font-dir <dir>`, install the font locally, or run `codecard fonts` to list available monospace families."),
    ));
  }

  // 7. Theme & backdrop resolution + layout-driven checks (anchors, overflow, font floor,
  //    density, missing glyphs, annotation collisions, WCAG-AA contrast).
  if let Some(ref backdrop) = doc.canvas.backdrop
    && let Err(err) = crate::theme::ResolvedBackdrop::resolve(backdrop)
  {
    diagnostics.push(Diagnostic::error(
      DiagnosticCode::IrSchemaError,
      Some("canvas.backdrop"),
      err.to_string(),
      Some("Use a built-in backdrop preset (`sunset`, `ocean`, `aurora`, ...) or 2..=8 `#RRGGBB` stops with monotonic 0..=100 offsets."),
    ));
    return ValidationReport::from_diagnostics(diagnostics);
  }

  let resolved_theme = match ResolvedTheme::resolve(&doc.theme) {
    Ok(t) => t,
    Err(err) => {
      diagnostics.push(Diagnostic::error(
        DiagnosticCode::IrSchemaError,
        Some("theme.tokens"),
        err.to_string(),
        Some("Use a whitelisted theme token key with a `#RRGGBB` hex value."),
      ));
      return ValidationReport::from_diagnostics(diagnostics);
    }
  };

  let step_count = match &doc.card {
    Card::Sequence(seq) => seq.steps.len().max(1),
    _ => 1,
  };
  let mut layouts = Vec::new();
  for step_idx in 0..step_count {
    if let Card::Sequence(seq) = &doc.card
      && seq.steps.is_empty()
    {
      break;
    }
    match layout_document_step(doc, step_idx, text_engine, TextRenderMode::UsvgExact) {
      Ok(layout) => {
        collect_layout_diagnostics(doc, &layout, step_idx, step_count > 1, &mut diagnostics);
        layouts.push(layout);
      }
      Err(err) => {
        let path = if step_count > 1 {
          format!("card.steps[{step_idx}]")
        } else {
          "card".to_string()
        };
        diagnostics.push(Diagnostic::error(
          DiagnosticCode::RenderInvariantViolation,
          Some(path),
          format!("Layout engine failed: {err}"),
          Some("Fix the invalid canvas/card/theme configuration before rendering."),
        ));
      }
    }
  }

  check_contrast(&resolved_theme, &layouts, &mut diagnostics);

  if verify_render
    && !diagnostics
      .iter()
      .any(|d| d.severity == crate::diagnostics::DiagnosticSeverity::Error)
  {
    diagnostics.extend(verify_document_render(doc, text_engine));
  }

  ValidationReport::from_diagnostics(diagnostics)
}

/// Applies safe, lossless raw-text hygiene fixes (stray Markdown fences, leading YAML Tabs,
/// unquoted numeric `version: 0.1`) prior to IR parsing.
#[must_use]
pub fn fix_source_hygiene(source: &str) -> (String, Vec<FixAction>) {
  crate::ir::fix_ir_source_hygiene(source)
}

/// Applies safe, lossless automatic fixes (`ORPHAN_OVERRIDE`, `DEAD_FIELD`, `LINE_OVERFLOW`,
/// `ANNOTATION_COLLISION`) and re-validates `doc`.
pub fn fix_document(doc: &mut Document, text_engine: &mut TextEngine) -> FixResult {
  let mut actions = Vec::new();

  // Fix 1: Prune orphan overrides.
  let removed = doc.prune_orphan_overrides();
  for key_path in removed {
    actions.push(FixAction {
      code: DiagnosticCode::OrphanOverride,
      path: key_path.clone(),
      description: format!("Removed stale override `{key_path}`"),
    });
  }

  // Fix 1b: Remove ignored dead fields on `cover` steps (`DEAD_FIELD`).
  if let Card::Sequence(ref mut seq) = doc.card {
    for (idx, step) in seq.steps.iter_mut().enumerate() {
      if step.cover.is_none() {
        continue;
      }
      let clear_opt = |present: bool, field: &str, actions: &mut Vec<FixAction>| {
        if present {
          actions.push(FixAction {
            code: DiagnosticCode::DeadField,
            path: format!("card.steps[{idx}].{field}"),
            description: format!("Removed ignored `{field}` from cover step"),
          });
        }
      };
      clear_opt(step.code.take().is_some(), "code", &mut actions);
      clear_opt(step.cursor.take().is_some(), "cursor", &mut actions);
      clear_opt(step.focus.take().is_some(), "focus", &mut actions);
      clear_opt(!step.diff.is_empty(), "diff", &mut actions);
      step.diff.clear();
      clear_opt(!step.fold.is_empty(), "fold", &mut actions);
      step.fold.clear();
      clear_opt(!step.annotations.is_empty(), "annotations", &mut actions);
      step.annotations.clear();
      clear_opt(!step.values.is_empty(), "values", &mut actions);
      step.values.clear();
      clear_opt(step.visual.take().is_some(), "visual", &mut actions);
      clear_opt(step.terminal.take().is_some(), "terminal", &mut actions);
    }
  }

  // Run initial check to see if overflow or annotation collisions are present.
  let initial = validate_document(doc, text_engine);

  // Fix 2: Resolve `LINE_OVERFLOW` by enabling `canvas.wrap: auto`.
  if initial
    .diagnostics
    .iter()
    .any(|d| d.code == DiagnosticCode::LineOverflow)
    && doc.canvas.wrap == WrapMode::None
  {
    doc.canvas.wrap = WrapMode::Auto;
    actions.push(FixAction {
      code: DiagnosticCode::LineOverflow,
      path: "canvas.wrap".to_string(),
      description: "Switched `canvas.wrap` from `none` to `auto` to prevent line overflow"
        .to_string(),
    });
  }

  // Fix 3: Resolve `ANNOTATION_COLLISION` by switching colliding annotations to `below`
  // and clearing colliding manual override offsets.
  if initial
    .diagnostics
    .iter()
    .any(|d| d.code == DiagnosticCode::AnnotationCollision)
  {
    let mut fixed_collision = false;
    reset_card_annotations_to_below(&mut doc.card, &mut fixed_collision);
    for (id, ov) in &mut doc.overrides.annotations {
      if ov.dx.abs() > 0.01
        || ov.dy.abs() > 0.01
        || ov.placement == Some(AnnotationPlacement::Right)
      {
        ov.dx = 0.0;
        ov.dy = 0.0;
        ov.placement = Some(AnnotationPlacement::Below);
        fixed_collision = true;
        actions.push(FixAction {
          code: DiagnosticCode::AnnotationCollision,
          path: format!("overrides.annotations.{id}"),
          description: format!(
            "Reset colliding override on annotation `{id}` to clean `below` placement"
          ),
        });
      }
    }
    for (key, ov) in &mut doc.overrides.focus_labels {
      if ov.dx.abs() > 0.01 || ov.dy.abs() > 0.01 {
        ov.dx = 0.0;
        ov.dy = 0.0;
        fixed_collision = true;
        actions.push(FixAction {
          code: DiagnosticCode::AnnotationCollision,
          path: format!("overrides.focus_labels.{key}"),
          description: format!("Reset colliding focus label offset `{key}` to (0, 0)"),
        });
      }
    }
    if fixed_collision
      && !actions
        .iter()
        .any(|a| a.code == DiagnosticCode::AnnotationCollision)
    {
      actions.push(FixAction {
        code: DiagnosticCode::AnnotationCollision,
        path: "card.annotations".to_string(),
        description: "Switched annotations to collision-free `below` row placement".to_string(),
      });
    }
  }

  let report = validate_document(doc, text_engine);
  FixResult { actions, report }
}

fn reset_card_annotations_to_below(card: &mut Card, changed: &mut bool) {
  let reset = |anns: &mut [crate::ir::Annotation], flag: &mut bool| {
    for ann in anns {
      if ann.placement != AnnotationPlacement::Below {
        ann.placement = AnnotationPlacement::Below;
        *flag = true;
      }
    }
  };
  match card {
    Card::Single(c) => reset(&mut c.annotations, changed),
    Card::Split(s) => {
      reset(&mut s.left.annotations, changed);
      reset(&mut s.right.annotations, changed);
    }
    Card::Diff(d) => reset(&mut d.annotations, changed),
    Card::Sequence(seq) => {
      for step in &mut seq.steps {
        reset(&mut step.annotations, changed);
      }
    }
  }
}

fn check_schema_ranges(doc: &Document, out: &mut Vec<Diagnostic>) {
  let slug = doc.meta.slug.trim();
  let slug_unsafe = slug.is_empty()
    || slug != doc.meta.slug
    || slug.starts_with('.')
    || slug.contains("..")
    || slug.contains("{{")
    || slug.contains("}}")
    || !slug
      .bytes()
      .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
  if slug_unsafe {
    let sanitized: String = doc
      .meta
      .slug
      .chars()
      .map(|c| {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
          c.to_ascii_lowercase()
        } else {
          '-'
        }
      })
      .collect::<String>()
      .trim_matches('-')
      .to_string();
    let suggestion_slug = if sanitized.is_empty() {
      "code-card".to_string()
    } else {
      sanitized
    };
    out.push(Diagnostic::error(
      DiagnosticCode::IrSchemaError,
      Some("meta.slug"),
      format!(
        "Unsafe `meta.slug` '{}' (must contain only ASCII letters, digits, `-`, `_`, `.` with no whitespace, path separators, `..`, or `{{`/`}}`)",
        doc.meta.slug
      ),
      Some(format!(
        "Set `meta.slug: \"{suggestion_slug}\"` so filenames and `{{{{code:<slug>}}}}` placeholders stay safe."
      )),
    ));
  }

  if doc.meta.title.trim().is_empty() {
    out.push(Diagnostic::error(
      DiagnosticCode::IrSchemaError,
      Some("meta.title"),
      "`meta.title` cannot be empty",
      Some("Provide a concise descriptive title for the code card."),
    ));
  }
  for (idx, badge) in doc.meta.badges.iter().enumerate() {
    if badge.text.trim().is_empty() {
      out.push(Diagnostic::error(
        DiagnosticCode::IrSchemaError,
        Some(format!("meta.badges[{idx}].text")),
        "Header badge `text` cannot be empty",
        Some("Provide a concise pill label such as `Time O(n)` or `Space O(1)`."),
      ));
    }
  }
  if let Some(w) = doc.canvas.width
    && !(320..=7680).contains(&w)
  {
    out.push(Diagnostic::error(
      DiagnosticCode::IrSchemaError,
      Some("canvas.width"),
      format!("`canvas.width` ({w}) must be in range 320..=7680"),
      Some("Choose a logical canvas width between 320 and 7680 px."),
    ));
  }
  if let Some(h) = doc.canvas.height
    && !(180..=7680).contains(&h)
  {
    out.push(Diagnostic::error(
      DiagnosticCode::IrSchemaError,
      Some("canvas.height"),
      format!("`canvas.height` ({h}) must be in range 180..=7680"),
      Some("Choose a logical canvas height between 180 and 7680 px."),
    ));
  }
  if doc.canvas.padding > 256 {
    out.push(Diagnostic::error(
      DiagnosticCode::IrSchemaError,
      Some("canvas.padding"),
      format!("`canvas.padding` ({}) must be <= 256", doc.canvas.padding),
      Some("Set `canvas.padding` between 0 and 256 px (default 32)."),
    ));
  }
  if let Some(fs) = doc.canvas.font_size
    && !(10.0..=72.0).contains(&fs)
  {
    out.push(Diagnostic::error(
      DiagnosticCode::IrSchemaError,
      Some("canvas.font_size"),
      format!("`canvas.font_size` ({fs}) must be in range 10.0..=72.0"),
      Some("Set `canvas.font_size` between 10.0 and 72.0 or omit for auto sizing."),
    ));
  }
  if let Some(mfs) = doc.canvas.min_font_size
    && !(10.0..=48.0).contains(&mfs)
  {
    out.push(Diagnostic::error(
      DiagnosticCode::IrSchemaError,
      Some("canvas.min_font_size"),
      format!("`canvas.min_font_size` ({mfs}) must be in range 10.0..=48.0"),
      Some("Set `canvas.min_font_size` between 10.0 and 48.0."),
    ));
  }
  if !(1..=8).contains(&doc.canvas.tab_size) {
    out.push(Diagnostic::error(
      DiagnosticCode::IrSchemaError,
      Some("canvas.tab_size"),
      format!(
        "`canvas.tab_size` ({}) must be in range 1..=8",
        doc.canvas.tab_size
      ),
      Some("Set `canvas.tab_size` to 2 or 4."),
    ));
  }

  let check_focus = |focus: Option<&FocusSpec>, path: &str, out: &mut Vec<Diagnostic>| {
    let Some(f) = focus else { return };
    if f.items.is_empty() {
      out.push(Diagnostic::error(
        DiagnosticCode::IrSchemaError,
        Some(format!("{path}.items")),
        "`focus.items` must contain at least one focus target",
        Some("Add at least one item under `focus.items`, or remove `focus`."),
      ));
    }
    if let Some(op) = f.dim_opacity
      && !(0.15..=1.0).contains(&op)
    {
      out.push(Diagnostic::error(
        DiagnosticCode::IrSchemaError,
        Some(format!("{path}.dim_opacity")),
        format!("`focus.dim_opacity` ({op}) must be in range 0.15..=1.0"),
        Some("Use 0.35..=0.45 for dark themes or 0.55..=0.70 for light/print themes."),
      ));
    }
    if let Some(ctx) = f.context_lines
      && ctx > 20
    {
      out.push(Diagnostic::error(
        DiagnosticCode::IrSchemaError,
        Some(format!("{path}.context_lines")),
        format!("`focus.context_lines` ({ctx}) must be <= 20"),
        Some("Set `context_lines` between 0 and 20."),
      ));
    }
  };

  let check_dup_anns = |anns: &[crate::ir::Annotation], path: &str, out: &mut Vec<Diagnostic>| {
    let mut seen = BTreeSet::new();
    for (idx, ann) in anns.iter().enumerate() {
      if ann.id.trim().is_empty() {
        out.push(Diagnostic::error(
          DiagnosticCode::IrSchemaError,
          Some(format!("{path}[{idx}].id")),
          "Annotation `id` cannot be empty",
          Some("Provide a unique snake_case identifier for each annotation."),
        ));
      } else if !seen.insert(ann.id.as_str()) {
        out.push(Diagnostic::error(
          DiagnosticCode::IrSchemaError,
          Some(format!("{path}[{idx}].id")),
          format!("Duplicate annotation id '{}'", ann.id),
          Some("Ensure every annotation `id` is unique within its card."),
        ));
      }
    }
  };

  let check_values = |values: &[crate::ir::ValueLens], path: &str, out: &mut Vec<Diagnostic>| {
    for (idx, val) in values.iter().enumerate() {
      if val.text.trim().is_empty() {
        out.push(Diagnostic::error(
          DiagnosticCode::IrSchemaError,
          Some(format!("{path}[{idx}].text")),
          "Value lens `text` cannot be empty",
          Some("Provide a concise runtime value summary such as `left=2, sum=9`."),
        ));
      }
    }
  };

  match &doc.card {
    Card::Single(c) => {
      check_focus(c.focus.as_ref(), "card.focus", out);
      check_dup_anns(&c.annotations, "card.annotations", out);
      check_values(&c.values, "card.values", out);
    }
    Card::Split(s) => {
      if !(0.25..=0.75).contains(&s.ratio) {
        out.push(Diagnostic::error(
          DiagnosticCode::IrSchemaError,
          Some("card.ratio"),
          format!("`card.ratio` ({}) must be in range 0.25..=0.75", s.ratio),
          Some("Use `ratio: 0.5` for balanced side-by-side comparison."),
        ));
      }
      check_focus(s.left.focus.as_ref(), "card.left.focus", out);
      check_focus(s.right.focus.as_ref(), "card.right.focus", out);
      check_dup_anns(&s.left.annotations, "card.left.annotations", out);
      check_dup_anns(&s.right.annotations, "card.right.annotations", out);
      check_values(&s.left.values, "card.left.values", out);
      check_values(&s.right.values, "card.right.values", out);
    }
    Card::Diff(d) => {
      check_focus(d.focus.as_ref(), "card.focus", out);
      check_dup_anns(&d.annotations, "card.annotations", out);
    }
    Card::Sequence(seq) => {
      if !matches!(seq.fps, 15 | 24 | 30 | 60) {
        out.push(Diagnostic::error(
          DiagnosticCode::IrSchemaError,
          Some("card.fps"),
          format!("`card.fps` ({}) must be one of 15, 24, 30, 60", seq.fps),
          Some("Set `fps: 30` (default) or `fps: 60`."),
        ));
      }
      for (idx, step) in seq.steps.iter().enumerate() {
        if let Some(cam) = &step.camera
          && let Some(zoom) = cam.zoom
          && !(1.0..=2.0).contains(&zoom)
        {
          out.push(Diagnostic::error(
            DiagnosticCode::IrSchemaError,
            Some(format!("card.steps[{idx}].camera.zoom")),
            format!("`camera.zoom` ({zoom}) must be in range 1.0..=2.0"),
            Some("Use a subtle zoom factor such as 1.12..=1.35."),
          ));
        }
        if let Some(ref cover) = step.cover {
          if cover.title.trim().is_empty() {
            out.push(Diagnostic::error(
              DiagnosticCode::IrSchemaError,
              Some(format!("card.steps[{idx}].cover.title")),
              "Cover step `cover.title` cannot be empty",
              Some("Provide a concise headline for the cover slide."),
            ));
          }
          for (t_idx, tag) in cover.tags.iter().enumerate() {
            if tag.trim().is_empty() {
              out.push(Diagnostic::error(
                DiagnosticCode::IrSchemaError,
                Some(format!("card.steps[{idx}].cover.tags[{t_idx}]")),
                "Cover tag entries cannot be empty",
                Some("Remove empty strings from `cover.tags`."),
              ));
            }
          }
        }
        check_focus(
          step.focus.as_ref(),
          &format!("card.steps[{idx}].focus"),
          out,
        );
        check_dup_anns(
          &step.annotations,
          &format!("card.steps[{idx}].annotations"),
          out,
        );
        check_values(&step.values, &format!("card.steps[{idx}].values"), out);
      }
    }
  }
}

fn check_languages(doc: &Document, out: &mut Vec<Diagnostic>) {
  let check_one = |lang: &str, path: &str, out: &mut Vec<Diagnostic>| {
    if !is_supported_language(lang) {
      let suggestion = match suggest_language(lang) {
        Some(cand) => format!("Did you mean \"{cand}\"? Or use `text` / `ansi`."),
        None => "Use a supported grammar name (e.g. `rust`, `ts`, `python`, `go`, `sql`, `bash`, `diff`, `ansi`, `text`).".to_string(),
      };
      out.push(Diagnostic::error(
        DiagnosticCode::UnsupportedLanguage,
        Some(path),
        format!("Unsupported language '{lang}'"),
        Some(suggestion),
      ));
    }
  };

  match &doc.card {
    Card::Single(c) => check_one(&c.language, "card.language", out),
    Card::Split(s) => {
      check_one(&s.left.language, "card.left.language", out);
      check_one(&s.right.language, "card.right.language", out);
    }
    Card::Diff(d) => check_one(&d.language, "card.language", out),
    Card::Sequence(seq) => {
      check_one(&seq.language, "card.language", out);
      for (idx, step) in seq.steps.iter().enumerate() {
        if let Some(lang) = step.language.as_deref() {
          check_one(lang, &format!("card.steps[{idx}].language"), out);
        }
      }
    }
  }
}

fn check_empty_code(doc: &Document, out: &mut Vec<Diagnostic>) {
  match &doc.card {
    Card::Single(c) => {
      if c.code.trim().is_empty() {
        out.push(Diagnostic::error(
          DiagnosticCode::EmptyCode,
          Some("card.code"),
          "`card.code` cannot be empty or whitespace-only",
          Some("Provide at least one non-empty line of source code."),
        ));
      }
    }
    Card::Split(s) => {
      if s.left.code.trim().is_empty() {
        out.push(Diagnostic::error(
          DiagnosticCode::EmptyCode,
          Some("card.left.code"),
          "`card.left.code` cannot be empty",
          Some("Provide non-empty code for the left pane."),
        ));
      }
      if s.right.code.trim().is_empty() {
        out.push(Diagnostic::error(
          DiagnosticCode::EmptyCode,
          Some("card.right.code"),
          "`card.right.code` cannot be empty",
          Some("Provide non-empty code for the right pane."),
        ));
      }
    }
    Card::Diff(d) => {
      let has_pair = d.before.is_some() || d.after.is_some();
      let has_patch = d.patch.is_some();
      if has_pair && has_patch {
        out.push(Diagnostic::error(
          DiagnosticCode::EmptyCode,
          Some("card"),
          "`before`/`after` and `patch` are mutually exclusive in a `diff` card",
          Some("Specify either `before` + `after`, OR `patch`, not both."),
        ));
      } else if !has_pair && !has_patch {
        out.push(Diagnostic::error(
          DiagnosticCode::EmptyCode,
          Some("card"),
          "`diff` card requires either `before` + `after` or `patch`",
          Some("Provide both `before` and `after` strings, or a unified diff `patch`."),
        ));
      } else if has_pair && (d.before.is_none() || d.after.is_none()) {
        out.push(Diagnostic::error(
          DiagnosticCode::EmptyCode,
          Some("card"),
          "`diff` card must provide both `before` and `after` together",
          Some("Add the missing `before` or `after` field."),
        ));
      } else {
        let rows = build_diff_rows(d, doc.canvas.tab_size);
        if rows.is_empty() || rows.iter().all(|r| r.text.trim().is_empty()) {
          out.push(Diagnostic::error(
            DiagnosticCode::EmptyCode,
            Some("card"),
            "`diff` card resolved to zero non-empty diff lines",
            Some("Provide non-empty code in `before`/`after` or a valid unified `patch`."),
          ));
        }
      }
    }
    Card::Sequence(seq) => {
      for (idx, step) in seq.steps.iter().enumerate() {
        if step.cover.is_some() {
          continue;
        }
        match seq.resolved_code(idx) {
          None => {
            out.push(Diagnostic::error(
              DiagnosticCode::EmptyCode,
              Some(format!("card.steps[{idx}].code")),
              format!("Step {idx} has no `code` and no preceding step to inherit from"),
              Some("Provide `code` on the first non-cover sequence step."),
            ));
          }
          Some(code) if code.trim().is_empty() => {
            out.push(Diagnostic::error(
              DiagnosticCode::EmptyCode,
              Some(format!("card.steps[{idx}].code")),
              format!("Step {idx} resolved to empty or whitespace-only code"),
              Some("Provide non-empty source code for this step."),
            ));
          }
          Some(_) => {}
        }
      }
    }
  }
}

fn check_forbidden_terms(doc: &Document, out: &mut Vec<Diagnostic>) {
  let terms: Vec<&str> = doc
    .meta
    .forbidden
    .iter()
    .map(String::as_str)
    .filter(|t| !t.is_empty())
    .collect();
  if terms.is_empty() {
    return;
  }

  let mut scan = |path: &str, text: &str| {
    for &term in &terms {
      if text.contains(term) {
        out.push(Diagnostic::error(
          DiagnosticCode::ForbiddenTerm,
          Some(path.to_string()),
          format!("Forbidden term '{term}' found in `{path}`"),
          Some(format!("Remove or replace '{term}' before exporting.")),
        ));
      }
    }
  };

  scan("meta.title", &doc.meta.title);
  if let Some(sub) = doc.meta.subtitle.as_deref() {
    scan("meta.subtitle", sub);
  }
  for (idx, badge) in doc.meta.badges.iter().enumerate() {
    scan(&format!("meta.badges[{idx}].text"), &badge.text);
  }
  if let Some(cap) = doc.meta.caption.as_deref() {
    scan("meta.caption", cap);
  }
  if let Some(wm) = doc.meta.watermark.as_deref() {
    scan("meta.watermark", wm);
  }
  if let Some(alt) = doc.meta.alt.as_deref() {
    scan("meta.alt", alt);
  }

  let scan_terminal =
    |prefix: &str, term: Option<&TerminalDock>, scan: &mut dyn FnMut(&str, &str)| {
      if let Some(t) = term {
        if let Some(cmd) = t.command.as_deref() {
          scan(&format!("{prefix}.command"), cmd);
        }
        scan(&format!("{prefix}.output"), &t.output);
      }
    };
  let scan_focus = |prefix: &str, focus: Option<&FocusSpec>, scan: &mut dyn FnMut(&str, &str)| {
    if let Some(f) = focus {
      for (idx, item) in f.items.iter().enumerate() {
        if let Some(lbl) = item.label.as_deref() {
          scan(&format!("{prefix}.items[{idx}].label"), lbl);
        }
      }
    }
  };
  let scan_anns =
    |prefix: &str, anns: &[crate::ir::Annotation], scan: &mut dyn FnMut(&str, &str)| {
      for (idx, ann) in anns.iter().enumerate() {
        scan(&format!("{prefix}[{idx}].label"), &ann.label);
      }
    };
  let scan_values =
    |prefix: &str, values: &[crate::ir::ValueLens], scan: &mut dyn FnMut(&str, &str)| {
      for (idx, val) in values.iter().enumerate() {
        scan(&format!("{prefix}[{idx}].text"), &val.text);
      }
    };
  let scan_visual =
    |prefix: &str, panel: Option<&VisualPanel>, scan: &mut dyn FnMut(&str, &str)| {
      let Some(panel) = panel else {
        return;
      };
      if let Some(title) = panel.title.as_deref() {
        scan(&format!("{prefix}.title"), title);
      }
      if let Some(note) = panel.note.as_deref() {
        scan(&format!("{prefix}.note"), note);
      }
      for (idx, widget) in panel.items.iter().enumerate() {
        let wpath = format!("{prefix}.items[{idx}]");
        match widget {
          VisualWidget::Array(arr) => {
            if let Some(lbl) = arr.label.as_deref() {
              scan(&format!("{wpath}.label"), lbl);
            }
            for (vi, v) in arr.values.iter().enumerate() {
              scan(&format!("{wpath}.values[{vi}]"), v);
            }
            for (pi, p) in arr.pointers.iter().enumerate() {
              scan(&format!("{wpath}.pointers[{pi}].name"), &p.name);
            }
            for (ri, r) in arr.ranges.iter().enumerate() {
              if let Some(lbl) = r.label.as_deref() {
                scan(&format!("{wpath}.ranges[{ri}].label"), lbl);
              }
            }
          }
          VisualWidget::Matrix(mat) => {
            if let Some(lbl) = mat.label.as_deref() {
              scan(&format!("{wpath}.label"), lbl);
            }
            for (ri, hdr) in mat.row_headers.iter().enumerate() {
              scan(&format!("{wpath}.row_headers[{ri}]"), hdr);
            }
            for (ci, hdr) in mat.col_headers.iter().enumerate() {
              scan(&format!("{wpath}.col_headers[{ci}]"), hdr);
            }
            for (r, row) in mat.rows.iter().enumerate() {
              for (c, cell) in row.iter().enumerate() {
                scan(&format!("{wpath}.rows[{r}][{c}]"), cell);
              }
            }
          }
          VisualWidget::Stack(st) => {
            if let Some(lbl) = st.label.as_deref() {
              scan(&format!("{wpath}.label"), lbl);
            }
            for (ii, item) in st.items.iter().enumerate() {
              scan(&format!("{wpath}.items[{ii}]"), item);
            }
          }
          VisualWidget::Queue(q) => {
            if let Some(lbl) = q.label.as_deref() {
              scan(&format!("{wpath}.label"), lbl);
            }
            for (ii, item) in q.items.iter().enumerate() {
              scan(&format!("{wpath}.items[{ii}]"), item);
            }
          }
          VisualWidget::Map(mp) => {
            if let Some(lbl) = mp.label.as_deref() {
              scan(&format!("{wpath}.label"), lbl);
            }
            for (ei, entry) in mp.entries.iter().enumerate() {
              scan(&format!("{wpath}.entries[{ei}].key"), &entry.key);
              scan(&format!("{wpath}.entries[{ei}].value"), &entry.value);
            }
          }
          VisualWidget::List(list) => {
            if let Some(lbl) = list.label.as_deref() {
              scan(&format!("{wpath}.label"), lbl);
            }
            for (ni, node) in list.nodes.iter().enumerate() {
              scan(&format!("{wpath}.nodes[{ni}]"), node);
            }
            for (pi, p) in list.pointers.iter().enumerate() {
              scan(&format!("{wpath}.pointers[{pi}].name"), &p.name);
            }
          }
          VisualWidget::Tree(tree) => {
            if let Some(lbl) = tree.label.as_deref() {
              scan(&format!("{wpath}.label"), lbl);
            }
            for (ni, node) in tree.nodes.iter().enumerate() {
              if let Some(val) = node.as_deref() {
                scan(&format!("{wpath}.nodes[{ni}]"), val);
              }
            }
            for (pi, p) in tree.pointers.iter().enumerate() {
              scan(&format!("{wpath}.pointers[{pi}].name"), &p.name);
            }
          }
          VisualWidget::Graph(graph) => {
            if let Some(lbl) = graph.label.as_deref() {
              scan(&format!("{wpath}.label"), lbl);
            }
            for (ni, node) in graph.nodes.iter().enumerate() {
              scan(&format!("{wpath}.nodes[{ni}].id"), &node.id);
              if let Some(lbl) = node.label.as_deref() {
                scan(&format!("{wpath}.nodes[{ni}].label"), lbl);
              }
              if let Some(badge) = node.badge.as_deref() {
                scan(&format!("{wpath}.nodes[{ni}].badge"), badge);
              }
            }
            for (ei, edge) in graph.edges.iter().enumerate() {
              if let Some(w) = edge.weight.as_deref() {
                scan(&format!("{wpath}.edges[{ei}].weight"), w);
              }
            }
            for (pi, p) in graph.pointers.iter().enumerate() {
              scan(&format!("{wpath}.pointers[{pi}].name"), &p.name);
            }
          }
        }
      }
    };

  match &doc.card {
    Card::Single(c) => {
      scan("card.code", &c.code);
      scan_focus("card.focus", c.focus.as_ref(), &mut scan);
      scan_anns("card.annotations", &c.annotations, &mut scan);
      scan_values("card.values", &c.values, &mut scan);
      scan_visual("card.visual", c.visual.as_ref(), &mut scan);
      scan_terminal("card.terminal", c.terminal.as_ref(), &mut scan);
    }
    Card::Split(s) => {
      scan("card.left.code", &s.left.code);
      scan("card.right.code", &s.right.code);
      scan_focus("card.left.focus", s.left.focus.as_ref(), &mut scan);
      scan_focus("card.right.focus", s.right.focus.as_ref(), &mut scan);
      scan_anns("card.left.annotations", &s.left.annotations, &mut scan);
      scan_anns("card.right.annotations", &s.right.annotations, &mut scan);
      scan_values("card.left.values", &s.left.values, &mut scan);
      scan_values("card.right.values", &s.right.values, &mut scan);
      scan_terminal("card.terminal", s.terminal.as_ref(), &mut scan);
    }
    Card::Diff(d) => {
      if let Some(b) = d.before.as_deref() {
        scan("card.before", b);
      }
      if let Some(a) = d.after.as_deref() {
        scan("card.after", a);
      }
      if let Some(p) = d.patch.as_deref() {
        scan("card.patch", p);
      }
      scan_focus("card.focus", d.focus.as_ref(), &mut scan);
      scan_anns("card.annotations", &d.annotations, &mut scan);
      scan_terminal("card.terminal", d.terminal.as_ref(), &mut scan);
    }
    Card::Sequence(seq) => {
      for (idx, step) in seq.steps.iter().enumerate() {
        if let Some(ref cover) = step.cover {
          if let Some(eyebrow) = cover.eyebrow.as_deref() {
            scan(&format!("card.steps[{idx}].cover.eyebrow"), eyebrow);
          }
          scan(&format!("card.steps[{idx}].cover.title"), &cover.title);
          if let Some(sub) = cover.subtitle.as_deref() {
            scan(&format!("card.steps[{idx}].cover.subtitle"), sub);
          }
          for (t_idx, tag) in cover.tags.iter().enumerate() {
            scan(&format!("card.steps[{idx}].cover.tags[{t_idx}]"), tag);
          }
        }
        if let Some(code) = step.code.as_deref() {
          scan(&format!("card.steps[{idx}].code"), code);
        }
        if let Some(title) = step.title.as_deref() {
          scan(&format!("card.steps[{idx}].title"), title);
        }
        if let Some(narration) = step.narration.as_deref() {
          scan(&format!("card.steps[{idx}].narration"), narration);
        }
        scan_focus(
          &format!("card.steps[{idx}].focus"),
          step.focus.as_ref(),
          &mut scan,
        );
        scan_anns(
          &format!("card.steps[{idx}].annotations"),
          &step.annotations,
          &mut scan,
        );
        scan_values(
          &format!("card.steps[{idx}].values"),
          &step.values,
          &mut scan,
        );
        scan_visual(
          &format!("card.steps[{idx}].visual"),
          step.visual.as_ref(),
          &mut scan,
        );
        scan_terminal(
          &format!("card.steps[{idx}].terminal"),
          step.terminal.as_ref(),
          &mut scan,
        );
      }
    }
  }
}

fn check_timeline(doc: &Document, out: &mut Vec<Diagnostic>) {
  let Card::Sequence(seq) = &doc.card else {
    return;
  };
  if seq.steps.len() < 2 {
    out.push(Diagnostic::error(
      DiagnosticCode::InvalidTimeline,
      Some("card.steps"),
      format!(
        "`sequence` card requires at least 2 steps (found {})",
        seq.steps.len()
      ),
      Some("Add at least 2 steps to `card.steps`, or use `kind: \"single\"`."),
    ));
    return;
  }

  let mut seen_ids = BTreeSet::new();
  let mut parsed_ats: Vec<Option<u64>> = Vec::with_capacity(seq.steps.len());

  for (idx, step) in seq.steps.iter().enumerate() {
    if step.id.trim().is_empty() {
      out.push(Diagnostic::error(
        DiagnosticCode::InvalidTimeline,
        Some(format!("card.steps[{idx}].id")),
        "Sequence step `id` cannot be empty",
        Some("Provide a unique identifier such as `step_1`."),
      ));
    } else if !seen_ids.insert(step.id.as_str()) {
      out.push(Diagnostic::error(
        DiagnosticCode::InvalidTimeline,
        Some(format!("card.steps[{idx}].id")),
        format!("Duplicate sequence step id '{}'", step.id),
        Some("Give every step in `card.steps` a unique `id`."),
      ));
    }

    if step.transition_ms > 5000 {
      out.push(Diagnostic::error(
        DiagnosticCode::InvalidTimeline,
        Some(format!("card.steps[{idx}].transition_ms")),
        format!(
          "`transition_ms` ({}) exceeds maximum 5000 ms",
          step.transition_ms
        ),
        Some("Keep `transition_ms` between 0 and 5000 ms (typically 450–800 ms)."),
      ));
    }

    if step.duration_ms == Some(0) {
      out.push(Diagnostic::error(
        DiagnosticCode::InvalidTimeline,
        Some(format!("card.steps[{idx}].duration_ms")),
        "Step `duration_ms` must be > 0",
        Some("Set `duration_ms` to at least 1000 ms for readable pacing."),
      ));
    }

    let parsed_at = match step.at.as_deref() {
      Some(raw) => match parse_timestamp_ms(raw) {
        Some(ms) => Some(ms),
        None => {
          out.push(Diagnostic::error(
            DiagnosticCode::InvalidTimeline,
            Some(format!("card.steps[{idx}].at")),
            format!("Invalid timestamp '{raw}' on step '{}'", step.id),
            Some("Use `MM:SS.mmm` or `HH:MM:SS.mmm`, e.g. `\"00:03.500\"`."),
          ));
          None
        }
      },
      None => None,
    };
    parsed_ats.push(parsed_at);
  }

  // Monotonic timestamp and transition-vs-duration validation.
  let mut prev_at: Option<(usize, u64)> = None;
  for (idx, step) in seq.steps.iter().enumerate() {
    if let Some(cur_ms) = parsed_ats[idx] {
      if let Some((prev_idx, prev_ms)) = prev_at
        && cur_ms <= prev_ms
      {
        out.push(Diagnostic::error(
          DiagnosticCode::InvalidTimeline,
          Some(format!("card.steps[{idx}].at")),
          format!(
            "Non-monotonic timeline: step '{}' ({cur_ms} ms) is not after step '{}' ({prev_ms} ms)",
            step.id, seq.steps[prev_idx].id
          ),
          Some(format!(
            "Set `at` strictly after step '{}' (> {prev_ms} ms).",
            seq.steps[prev_idx].id
          )),
        ));
      }
      prev_at = Some((idx, cur_ms));
    }

    // Effective duration of this step (derived from next step's `at` or `duration_ms` or default 3000ms).
    let effective_dur_ms = if let (Some(cur_ms), Some(Some(next_ms))) =
      (parsed_ats[idx], parsed_ats.get(idx + 1))
      && *next_ms > cur_ms
    {
      *next_ms - cur_ms
    } else {
      u64::from(step.duration_ms.unwrap_or(3000))
    };

    if effective_dur_ms > 0 && effective_dur_ms < crate::animate::MIN_READABLE_STEP_MS {
      out.push(Diagnostic::warning(
        DiagnosticCode::InvalidTimeline,
        Some(format!("card.steps[{idx}].duration_ms")),
        format!(
          "Step '{}' duration ({effective_dur_ms} ms) is below the {} ms readability floor",
          step.id,
          crate::animate::MIN_READABLE_STEP_MS
        ),
        Some("Increase step `duration_ms` to at least 600 ms so viewers can read the code."),
      ));
    }

    if effective_dur_ms > 0 && u64::from(step.transition_ms) >= effective_dur_ms {
      out.push(Diagnostic::error(
        DiagnosticCode::InvalidTimeline,
        Some(format!("card.steps[{idx}].transition_ms")),
        format!(
          "Step '{}' transition ({} ms) is >= step duration ({effective_dur_ms} ms)",
          step.id, step.transition_ms
        ),
        Some("Reduce `transition_ms` or increase step `duration_ms` so viewers can read the code."),
      ));
    }
  }
}

/// Built-in LLM placeholder / truncation stub detector (`PLACEHOLDER_CONTENT`).
///
/// Disabled when `meta.allow_placeholders: true` is explicitly set.
fn check_placeholder_content(doc: &Document, out: &mut Vec<Diagnostic>) {
  if doc.meta.allow_placeholders {
    return;
  }

  let mut scan = |path: &str, text: &str| {
    if let Some(hit) = detect_placeholder_in_text(text) {
      out.push(Diagnostic::warning(
        DiagnosticCode::PlaceholderContent,
        Some(path.to_string()),
        format!("Unresolved AI placeholder or truncation marker '{hit}' detected at `{path}`"),
        Some("Replace the placeholder with real executable code, or set `meta.allow_placeholders: true` if intentionally illustrating a stub."),
      ));
    }
  };

  scan("meta.title", &doc.meta.title);
  if let Some(sub) = doc.meta.subtitle.as_deref() {
    scan("meta.subtitle", sub);
  }
  if let Some(cap) = doc.meta.caption.as_deref() {
    scan("meta.caption", cap);
  }

  let scan_anns =
    |prefix: &str, anns: &[crate::ir::Annotation], scan_fn: &mut dyn FnMut(&str, &str)| {
      for (idx, ann) in anns.iter().enumerate() {
        scan_fn(&format!("{prefix}[{idx}].label"), &ann.label);
      }
    };
  let scan_focus =
    |prefix: &str, focus: Option<&FocusSpec>, scan_fn: &mut dyn FnMut(&str, &str)| {
      if let Some(f) = focus {
        for (idx, item) in f.items.iter().enumerate() {
          if let Some(label) = item.label.as_deref() {
            scan_fn(&format!("{prefix}.items[{idx}].label"), label);
          }
        }
      }
    };
  let scan_visual =
    |prefix: &str, visual: Option<&VisualPanel>, scan_fn: &mut dyn FnMut(&str, &str)| {
      if let Some(v) = visual {
        if let Some(t) = v.title.as_deref() {
          scan_fn(&format!("{prefix}.title"), t);
        }
        if let Some(n) = v.note.as_deref() {
          scan_fn(&format!("{prefix}.note"), n);
        }
      }
    };

  match &doc.card {
    Card::Single(c) => {
      scan("card.code", &c.code);
      scan_focus("card.focus", c.focus.as_ref(), &mut scan);
      scan_anns("card.annotations", &c.annotations, &mut scan);
      scan_visual("card.visual", c.visual.as_ref(), &mut scan);
    }
    Card::Split(s) => {
      scan("card.left.code", &s.left.code);
      scan("card.right.code", &s.right.code);
      scan_focus("card.left.focus", s.left.focus.as_ref(), &mut scan);
      scan_focus("card.right.focus", s.right.focus.as_ref(), &mut scan);
      scan_anns("card.left.annotations", &s.left.annotations, &mut scan);
      scan_anns("card.right.annotations", &s.right.annotations, &mut scan);
    }
    Card::Diff(d) => {
      if let Some(b) = d.before.as_deref() {
        scan("card.before", b);
      }
      if let Some(a) = d.after.as_deref() {
        scan("card.after", a);
      }
      if let Some(p) = d.patch.as_deref() {
        scan("card.patch", p);
      }
      scan_anns("card.annotations", &d.annotations, &mut scan);
    }
    Card::Sequence(seq) => {
      for (idx, step) in seq.steps.iter().enumerate() {
        if let Some(cover) = step.cover.as_ref() {
          scan(&format!("card.steps[{idx}].cover.title"), &cover.title);
          if let Some(sub) = cover.subtitle.as_deref() {
            scan(&format!("card.steps[{idx}].cover.subtitle"), sub);
          }
        }
        if let Some(title) = step.title.as_deref() {
          scan(&format!("card.steps[{idx}].title"), title);
        }
        if let Some(narration) = step.narration.as_deref() {
          scan(&format!("card.steps[{idx}].narration"), narration);
        }
        if let Some(code) = step.code.as_deref() {
          scan(&format!("card.steps[{idx}].code"), code);
        }
        scan_focus(
          &format!("card.steps[{idx}].focus"),
          step.focus.as_ref(),
          &mut scan,
        );
        scan_anns(
          &format!("card.steps[{idx}].annotations"),
          &step.annotations,
          &mut scan,
        );
        scan_visual(
          &format!("card.steps[{idx}].visual"),
          step.visual.as_ref(),
          &mut scan,
        );
      }
    }
  }
}

fn detect_placeholder_in_text(text: &str) -> Option<String> {
  for line in text.lines() {
    let trimmed = line.trim();
    if trimmed.is_empty() {
      continue;
    }

    // 1. Commented LLM ellipsis truncation markers (`// ...`, `# ...`, `/* ... */`, `<!-- ... -->`, `-- ...`).
    if let Some(rest) = trimmed.strip_prefix("//") {
      let body = rest.trim();
      if body.starts_with("...") {
        return Some(trimmed.to_string());
      }
    }
    if let Some(rest) = trimmed.strip_prefix('#') {
      let body = rest.trim();
      if body == "..."
        || body.starts_with("... ")
        || body.starts_with("...\t")
        || body.starts_with("....")
      {
        return Some(trimmed.to_string());
      }
    }
    if let Some(rest) = trimmed.strip_prefix("--")
      && !trimmed.starts_with("---")
    {
      let body = rest.trim();
      if body.starts_with("...") {
        return Some(trimmed.to_string());
      }
    }
    if trimmed.contains("/* ... */")
      || trimmed.contains("/*...*/")
      || trimmed.contains("<!-- ... -->")
    {
      return Some(trimmed.to_string());
    }

    // 2. Explicit placeholder sentinel words (case-sensitive / word-boundary safe).
    if line.contains("TODO_PLACEHOLDER") {
      return Some("TODO_PLACEHOLDER".to_string());
    }
    if contains_standalone_word(line, "FIXME") {
      return Some("FIXME".to_string());
    }
    if contains_standalone_word(line, "PLACEHOLDER") {
      return Some("PLACEHOLDER".to_string());
    }
    if let Some(tag) = find_angle_placeholder(line) {
      return Some(tag);
    }
  }
  None
}

fn contains_standalone_word(haystack: &str, needle: &str) -> bool {
  let bytes = haystack.as_bytes();
  let mut search_from = 0usize;
  while let Some(rel) = haystack[search_from..].find(needle) {
    let start = search_from + rel;
    let end = start + needle.len();
    let before_ok =
      start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
    let after_ok =
      end == bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
    if before_ok && after_ok {
      return true;
    }
    search_from = end;
  }
  false
}

fn find_angle_placeholder(line: &str) -> Option<String> {
  for prefix in ["<YOUR_", "<INSERT_", "<REPLACE_"] {
    if let Some(start) = line.find(prefix)
      && let Some(rel_end) = line[start..].find('>')
    {
      let candidate = &line[start..=start + rel_end];
      if candidate.len() <= 48
        && candidate[1..candidate.len() - 1]
          .bytes()
          .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
      {
        return Some(candidate.to_string());
      }
    }
  }
  None
}

/// Flags code-pane fields set on `cover` steps that are silently ignored at render time (`DEAD_FIELD`).
fn check_dead_fields(doc: &Document, out: &mut Vec<Diagnostic>) {
  let Card::Sequence(seq) = &doc.card else {
    return;
  };
  for (idx, step) in seq.steps.iter().enumerate() {
    if step.cover.is_none() {
      continue;
    }
    let checks: [(&str, bool); 9] = [
      ("code", step.code.is_some()),
      ("cursor", step.cursor.is_some()),
      ("focus", step.focus.is_some()),
      ("diff", !step.diff.is_empty()),
      ("fold", !step.fold.is_empty()),
      ("annotations", !step.annotations.is_empty()),
      ("values", !step.values.is_empty()),
      ("visual", step.visual.is_some()),
      ("terminal", step.terminal.is_some()),
    ];
    for (field, is_set) in checks {
      if is_set {
        out.push(
          Diagnostic::warning(
            DiagnosticCode::DeadField,
            Some(format!("card.steps[{idx}].{field}")),
            format!(
              "Field `{field}` on cover step '{}' is ignored because `cover` replaces the code pane",
              step.id
            ),
            Some("Remove the ignored field from the cover step (or run `codecard validate --fix`)."),
          )
          .with_fixable(true),
        );
      }
    }
  }
}

/// Flags consecutive `sequence` steps whose resolved semantic and visual state is identical (`REDUNDANT_STEP`).
fn check_redundant_steps(doc: &Document, out: &mut Vec<Diagnostic>) {
  let Card::Sequence(seq) = &doc.card else {
    return;
  };
  for idx in 1..seq.steps.len() {
    let prev = &seq.steps[idx - 1];
    let cur = &seq.steps[idx];
    let same_resolved = prev.cover == cur.cover
      && seq.resolved_code(idx - 1) == seq.resolved_code(idx)
      && seq.resolved_filename(idx - 1) == seq.resolved_filename(idx)
      && seq.resolved_language(idx - 1) == seq.resolved_language(idx)
      && prev.title == cur.title
      && prev.narration == cur.narration
      && prev.cursor == cur.cursor
      && prev.focus == cur.focus
      && prev.diff == cur.diff
      && prev.fold == cur.fold
      && prev.annotations == cur.annotations
      && prev.values == cur.values
      && prev.visual == cur.visual
      && prev.terminal == cur.terminal
      && prev.camera == cur.camera;
    if same_resolved {
      out.push(Diagnostic::warning(
        DiagnosticCode::RedundantStep,
        Some(format!("card.steps[{idx}]")),
        format!(
          "Step '{}' is visually and semantically identical to preceding step '{}'",
          cur.id, prev.id
        ),
        Some("Change code, focus, cursor, annotations, values, visual state, title, or camera on this step — or merge the two steps."),
      ));
    }
  }
}

/// Audits a rendered pure-vector SVG string for structural invariants:
/// - zero `<foreignObject>` tags
/// - valid finite positive root `<svg viewBox="minX minY w h">`
/// - zero `NaN` / `Infinity` geometric or transform attribute values
/// - zero duplicate DOM `id="..."` attributes
#[must_use]
pub fn audit_svg_invariants(svg: &str, path: &str) -> Vec<Diagnostic> {
  let mut out = Vec::new();

  // 1. Zero `<foreignObject>`.
  if svg.to_ascii_lowercase().contains("<foreignobject") {
    out.push(Diagnostic::error(
      DiagnosticCode::RenderInvariantViolation,
      Some(path.to_string()),
      "Rendered SVG contains forbidden `<foreignObject>` element",
      Some("All CodeCard SVG outputs must use pure SVG primitives with zero `<foreignObject>`."),
    ));
  }

  // 2. Scan SVG opening tags for root `viewBox`, duplicate DOM `id`, and `NaN`/`Infinity` attributes.
  let bytes = svg.as_bytes();
  let mut i = 0usize;
  let mut seen_ids: BTreeSet<String> = BTreeSet::new();
  let mut found_root_svg = false;
  let mut valid_viewbox = false;

  while i < bytes.len() {
    if bytes[i] != b'<' {
      i += 1;
      continue;
    }
    // Skip XML comments `<!-- ... -->`.
    if svg[i..].starts_with("<!--") {
      if let Some(end) = svg[i + 4..].find("-->") {
        i += 4 + end + 3;
      } else {
        break;
      }
      continue;
    }
    // Skip closing tags `</...>` and XML declarations/PI `<?...?>` / `<!...>`.
    if i + 1 < bytes.len() && matches!(bytes[i + 1], b'/' | b'?' | b'!') {
      if let Some(end) = svg[i..].find('>') {
        i += end + 1;
      } else {
        break;
      }
      continue;
    }

    // Parse tag name.
    let name_start = i + 1;
    let mut j = name_start;
    while j < bytes.len() && !bytes[j].is_ascii_whitespace() && !matches!(bytes[j], b'>' | b'/') {
      j += 1;
    }
    let tag_name = &svg[name_start..j];
    let is_root_svg = !found_root_svg && tag_name == "svg";
    if is_root_svg {
      found_root_svg = true;
    }

    // Parse attributes up to closing `>`.
    while j < bytes.len() {
      while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
      }
      if j >= bytes.len() || bytes[j] == b'>' {
        j = (j + 1).min(bytes.len());
        break;
      }
      if bytes[j] == b'/' {
        j += 1;
        continue;
      }
      let attr_start = j;
      while j < bytes.len()
        && !matches!(bytes[j], b'=' | b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r')
      {
        j += 1;
      }
      let attr_name = &svg[attr_start..j];
      while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
      }
      if j >= bytes.len() || bytes[j] != b'=' {
        continue;
      }
      j += 1; // skip '='
      while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
      }
      if j >= bytes.len() || !matches!(bytes[j], b'"' | b'\'') {
        continue;
      }
      let quote = bytes[j];
      j += 1;
      let val_start = j;
      while j < bytes.len() && bytes[j] != quote {
        j += 1;
      }
      let val = &svg[val_start..j];
      if j < bytes.len() {
        j += 1;
      }

      if attr_name == "id" && !val.is_empty() && !seen_ids.insert(val.to_string()) {
        out.push(Diagnostic::error(
          DiagnosticCode::RenderInvariantViolation,
          Some(path.to_string()),
          format!("Rendered SVG contains duplicate DOM id '{val}'"),
          Some("Ensure every SVG element id within a rendered frame is unique."),
        ));
      }

      if is_root_svg && attr_name == "viewBox" {
        let nums: Vec<f32> = val
          .split(|c: char| c.is_ascii_whitespace() || c == ',')
          .filter(|s| !s.is_empty())
          .filter_map(|s| s.parse::<f32>().ok())
          .collect();
        if nums.len() == 4 && nums.iter().all(|v| v.is_finite()) && nums[2] > 0.0 && nums[3] > 0.0 {
          valid_viewbox = true;
        }
      }

      if is_geometric_svg_attr(attr_name) && attr_has_non_finite_token(val) {
        out.push(Diagnostic::error(
          DiagnosticCode::RenderInvariantViolation,
          Some(path.to_string()),
          format!(
            "Rendered SVG attribute `{attr_name}=\"{val}\"` contains non-finite NaN/Infinity value"
          ),
          Some("Inspect canvas/layout dimensions and transition parameters for NaN or Infinity."),
        ));
      }
    }

    // Skip `<style>...</style>` CSS body cleanly.
    if tag_name.eq_ignore_ascii_case("style")
      && let Some(end_style) = svg[j..].find("</style>")
    {
      j += end_style + "</style>".len();
    }
    i = j;
  }

  if !found_root_svg || !valid_viewbox {
    out.push(Diagnostic::error(
      DiagnosticCode::RenderInvariantViolation,
      Some(path.to_string()),
      "Rendered SVG is missing a valid positive finite `viewBox=\"minX minY width height\"`",
      Some("Check canvas dimensions and preset geometry."),
    ));
  }

  out
}

fn is_geometric_svg_attr(name: &str) -> bool {
  matches!(
    name,
    "x"
      | "y"
      | "x1"
      | "y1"
      | "x2"
      | "y2"
      | "cx"
      | "cy"
      | "r"
      | "rx"
      | "ry"
      | "width"
      | "height"
      | "viewBox"
      | "d"
      | "points"
      | "transform"
      | "opacity"
      | "fill-opacity"
      | "stroke-opacity"
      | "font-size"
      | "stroke-width"
      | "dx"
      | "dy"
  )
}

fn attr_has_non_finite_token(val: &str) -> bool {
  val.split(|c: char| !c.is_ascii_alphabetic()).any(|tok| {
    tok.eq_ignore_ascii_case("nan")
      || tok.eq_ignore_ascii_case("inf")
      || tok.eq_ignore_ascii_case("infinity")
  })
}

/// Renders every step (and sequence transition midpoints) of `doc` into pure SVG and
/// audits all render invariants (`RENDER_INVARIANT_VIOLATION`).
#[must_use]
pub fn verify_document_render(doc: &Document, text_engine: &mut TextEngine) -> Vec<Diagnostic> {
  let mut out = Vec::new();
  if matches!(doc.card, Card::Sequence(_)) {
    match crate::animate::build_storyboard(doc, text_engine, TextRenderMode::UsvgExact) {
      Ok(sb) => {
        let step_count = sb.steps.len();
        let transitions: Vec<(usize, u64)> = sb
          .steps
          .iter()
          .enumerate()
          .skip(1)
          .filter(|(_, s)| s.transition_ms > 0)
          .map(|(idx, s)| {
            let half = u64::from(s.transition_ms) / 2;
            (idx, s.start_ms.saturating_sub(half))
          })
          .collect();
        for idx in 0..step_count {
          let path = format!("card.steps[{idx}]");
          match sb.render_step_svg(
            idx,
            TextRenderMode::UsvgExact,
            crate::render::SvgTarget::Web,
          ) {
            Ok(svg) => out.extend(audit_svg_invariants(&svg, &path)),
            Err(err) => out.push(Diagnostic::error(
              DiagnosticCode::RenderInvariantViolation,
              Some(path),
              format!("Step SVG render failed: {err}"),
              Some("Check storyboard step layout and anchor consistency."),
            )),
          }
        }
        if !transitions.is_empty() {
          let compiled = crate::animate::CompiledStoryboard::compile(sb);
          for (idx, t_ms) in transitions {
            let svg = compiled.render_svg_at(
              t_ms,
              TextRenderMode::UsvgExact,
              crate::render::SvgTarget::Web,
            );
            out.extend(audit_svg_invariants(
              &svg,
              &format!("card.steps[{idx}].transition"),
            ));
          }
        }
      }
      Err(err) => out.push(Diagnostic::error(
        DiagnosticCode::RenderInvariantViolation,
        Some("card.steps".to_string()),
        format!("Storyboard compilation failed: {err}"),
        Some("Resolve sequence layout or timeline errors before rendering."),
      )),
    }
  } else {
    match layout_document_step(doc, 0, text_engine, TextRenderMode::UsvgExact) {
      Ok(layout) => {
        let svg = crate::render::render_layout_svg(
          &layout,
          &doc.meta.title,
          &doc.effective_alt(),
          TextRenderMode::UsvgExact,
          crate::render::SvgTarget::Web,
        );
        out.extend(audit_svg_invariants(&svg, "card"));
      }
      Err(err) => out.push(Diagnostic::error(
        DiagnosticCode::RenderInvariantViolation,
        Some("card".to_string()),
        format!("Card layout failed: {err}"),
        Some("Fix invalid canvas/card/theme configuration before rendering."),
      )),
    }
  }
  out
}

fn check_visual_panels(doc: &Document, out: &mut Vec<Diagnostic>) {
  match &doc.card {
    Card::Single(c) => {
      if let Some(ref panel) = c.visual {
        check_one_visual_panel(panel, "card.visual", out);
      }
    }
    Card::Sequence(seq) => {
      for (idx, step) in seq.steps.iter().enumerate() {
        if let Some(ref panel) = step.visual {
          check_one_visual_panel(panel, &format!("card.steps[{idx}].visual"), out);
        }
      }
    }
    Card::Split(_) | Card::Diff(_) => {}
  }
}

fn check_one_visual_panel(panel: &VisualPanel, path: &str, out: &mut Vec<Diagnostic>) {
  const MAX_WIDGETS_PER_PANEL: usize = 4;
  const MAX_ARRAY_LEN: usize = 16;
  const MAX_ARRAY_POINTERS: usize = 6;
  const MAX_MATRIX_ROWS: usize = 8;
  const MAX_MATRIX_COLS: usize = 10;
  const MAX_LINEAR_ITEMS: usize = 12;
  const MAX_LIST_NODES: usize = 10;
  const MAX_TREE_SLOTS: usize = 15;
  const MAX_GRAPH_NODES: usize = 10;
  const MAX_GRAPH_EDGES: usize = 20;

  if panel.items.is_empty() {
    out.push(Diagnostic::error(
      DiagnosticCode::IrSchemaError,
      Some(format!("{path}.items")),
      "`visual.items` must contain at least one data-structure widget",
      Some(
        "Add an `array`, `matrix`, `stack`, `queue`, `map`, `list`, `tree`, or `graph` item, or remove `visual`.",
      ),
    ));
    return;
  }

  if panel.items.len() > MAX_WIDGETS_PER_PANEL {
    out.push(Diagnostic::warning(
      DiagnosticCode::VisualDensityExceeded,
      Some(format!("{path}.items")),
      format!(
        "Visual panel has {} widgets (recommended <= {MAX_WIDGETS_PER_PANEL})",
        panel.items.len()
      ),
      Some("Keep 1–4 focused data structures per card so both code and state remain readable."),
    ));
  }

  for (idx, widget) in panel.items.iter().enumerate() {
    let wpath = format!("{path}.items[{idx}]");
    match widget {
      VisualWidget::Array(arr) => {
        let len = arr.values.len();
        if len > MAX_ARRAY_LEN {
          out.push(Diagnostic::warning(
            DiagnosticCode::VisualDensityExceeded,
            Some(format!("{wpath}.values")),
            format!("Array widget has {len} elements (recommended <= {MAX_ARRAY_LEN})"),
            Some("Trim the input example to 5–12 elements so cell values and pointers stay crisp."),
          ));
        }
        if arr.pointers.len() > MAX_ARRAY_POINTERS {
          out.push(Diagnostic::warning(
            DiagnosticCode::VisualDensityExceeded,
            Some(format!("{wpath}.pointers")),
            format!(
              "Array widget has {} pointers (recommended <= {MAX_ARRAY_POINTERS})",
              arr.pointers.len()
            ),
            Some("Display only the active pointers for the current step (typically 2–4)."),
          ));
        }
        for (pi, ptr) in arr.pointers.iter().enumerate() {
          if ptr.name.trim().is_empty() {
            out.push(Diagnostic::error(
              DiagnosticCode::IrSchemaError,
              Some(format!("{wpath}.pointers[{pi}].name")),
              "Array pointer `name` cannot be empty",
              Some("Provide a short pointer label such as `L`, `R`, `mid`, or `i`."),
            ));
          }
          if ptr.index >= len {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.pointers[{pi}].index")),
              format!(
                "Pointer '{}' targets index {} on array of length {len}",
                ptr.name, ptr.index
              ),
              Some(if len == 0 {
                "Add elements to `values` or remove pointers on an empty array.".to_string()
              } else {
                format!("Use an index in `0..={}`.", len - 1)
              }),
            ));
          }
        }
        for (ri, range) in arr.ranges.iter().enumerate() {
          if range.start > range.end {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.ranges[{ri}]")),
              format!(
                "Inverted array range [{}, {}]: `start` must be <= `end`",
                range.start, range.end
              ),
              Some(format!(
                "Swap to `start: {}, end: {}`.",
                range.end, range.start
              )),
            ));
          } else if range.end >= len {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.ranges[{ri}].end")),
              format!(
                "Array range [{}, {}] exceeds array length {len}",
                range.start, range.end
              ),
              Some(if len == 0 {
                "Add elements to `values` or remove ranges on an empty array.".to_string()
              } else {
                format!("Clamp `end` to <= {}.", len - 1)
              }),
            ));
          }
        }
        for (hi, hl) in arr.highlights.iter().enumerate() {
          if hl.index >= len {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.highlights[{hi}].index")),
              format!(
                "Array highlight targets index {} on array of length {len}",
                hl.index
              ),
              Some(if len == 0 {
                "Add elements to `values` or remove highlights on an empty array.".to_string()
              } else {
                format!("Use an index in `0..={}`.", len - 1)
              }),
            ));
          }
        }
      }
      VisualWidget::Matrix(mat) => {
        let row_count = mat.rows.len();
        if row_count == 0 {
          out.push(Diagnostic::error(
            DiagnosticCode::VisualOutOfBounds,
            Some(format!("{wpath}.rows")),
            "Matrix widget must contain at least 1 row",
            Some("Provide a non-empty rectangular 2D `rows` grid."),
          ));
          continue;
        }
        let col_count = mat.rows[0].len();
        if col_count == 0 {
          out.push(Diagnostic::error(
            DiagnosticCode::VisualOutOfBounds,
            Some(format!("{wpath}.rows[0]")),
            "Matrix rows must contain at least 1 column",
            Some("Provide at least one cell value in each matrix row."),
          ));
          continue;
        }
        for (r, row) in mat.rows.iter().enumerate() {
          if row.len() != col_count {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.rows[{r}]")),
              format!(
                "Ragged matrix: row {r} has {} column(s), expected {col_count}",
                row.len()
              ),
              Some("Ensure every row in `matrix.rows` has the exact same column count."),
            ));
          }
        }
        if !mat.row_headers.is_empty() && mat.row_headers.len() != row_count {
          out.push(Diagnostic::error(
            DiagnosticCode::VisualOutOfBounds,
            Some(format!("{wpath}.row_headers")),
            format!(
              "`row_headers` length ({}) does not match row count ({row_count})",
              mat.row_headers.len()
            ),
            Some(format!("Provide exactly {row_count} row header label(s).")),
          ));
        }
        if !mat.col_headers.is_empty() && mat.col_headers.len() != col_count {
          out.push(Diagnostic::error(
            DiagnosticCode::VisualOutOfBounds,
            Some(format!("{wpath}.col_headers")),
            format!(
              "`col_headers` length ({}) does not match column count ({col_count})",
              mat.col_headers.len()
            ),
            Some(format!(
              "Provide exactly {col_count} column header label(s)."
            )),
          ));
        }
        if let Some(active) = mat.active
          && (active.row >= row_count || active.col >= col_count)
        {
          out.push(Diagnostic::error(
            DiagnosticCode::VisualOutOfBounds,
            Some(format!("{wpath}.active")),
            format!(
              "Matrix `active` coordinate ({}, {}) is out of bounds for {row_count}x{col_count} grid",
              active.row, active.col
            ),
            Some(format!(
              "Use `row` in `0..={}` and `col` in `0..={}`.",
              row_count - 1,
              col_count - 1
            )),
          ));
        }
        for (si, src) in mat.sources.iter().enumerate() {
          if src.row >= row_count || src.col >= col_count {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.sources[{si}]")),
              format!(
                "Matrix source coordinate ({}, {}) is out of bounds for {row_count}x{col_count} grid",
                src.row, src.col
              ),
              Some(format!(
                "Use `row` in `0..={}` and `col` in `0..={}`.",
                row_count - 1,
                col_count - 1
              )),
            ));
          }
        }
        for (hi, hl) in mat.highlights.iter().enumerate() {
          if hl.row >= row_count || hl.col >= col_count {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.highlights[{hi}]")),
              format!(
                "Matrix highlight ({}, {}) is out of bounds for {row_count}x{col_count} grid",
                hl.row, hl.col
              ),
              Some(format!(
                "Use `row` in `0..={}` and `col` in `0..={}`.",
                row_count - 1,
                col_count - 1
              )),
            ));
          }
        }
        if row_count > MAX_MATRIX_ROWS || col_count > MAX_MATRIX_COLS {
          out.push(Diagnostic::warning(
            DiagnosticCode::VisualDensityExceeded,
            Some(format!("{wpath}.rows")),
            format!(
              "Matrix size {row_count}x{col_count} exceeds recommended readable budget ({MAX_MATRIX_ROWS}x{MAX_MATRIX_COLS})"
            ),
            Some("Use a compact teaching example (e.g. 3–6 rows x 4–8 cols) so DP cells stay crisp."),
          ));
        }
      }
      VisualWidget::Stack(st) => {
        if st.items.len() > MAX_LINEAR_ITEMS {
          out.push(Diagnostic::warning(
            DiagnosticCode::VisualDensityExceeded,
            Some(format!("{wpath}.items")),
            format!(
              "Stack widget has {} items (recommended <= {MAX_LINEAR_ITEMS})",
              st.items.len()
            ),
            Some("Use a smaller input sample so stack elements stay readable."),
          ));
        }
      }
      VisualWidget::Queue(q) => {
        if q.items.len() > MAX_LINEAR_ITEMS {
          out.push(Diagnostic::warning(
            DiagnosticCode::VisualDensityExceeded,
            Some(format!("{wpath}.items")),
            format!(
              "Queue widget has {} items (recommended <= {MAX_LINEAR_ITEMS})",
              q.items.len()
            ),
            Some("Use a smaller input sample so queue elements stay readable."),
          ));
        }
      }
      VisualWidget::Map(mp) => {
        if mp.entries.len() > MAX_LINEAR_ITEMS {
          out.push(Diagnostic::warning(
            DiagnosticCode::VisualDensityExceeded,
            Some(format!("{wpath}.entries")),
            format!(
              "Map widget has {} entries (recommended <= {MAX_LINEAR_ITEMS})",
              mp.entries.len()
            ),
            Some("Show the active subset of keys (<= 12) for slide clarity."),
          ));
        }
        for (ei, entry) in mp.entries.iter().enumerate() {
          if entry.key.trim().is_empty() {
            out.push(Diagnostic::error(
              DiagnosticCode::IrSchemaError,
              Some(format!("{wpath}.entries[{ei}].key")),
              "Map entry `key` cannot be empty",
              Some("Provide a non-empty key string for every map entry."),
            ));
          }
        }
      }
      VisualWidget::List(list) => {
        let len = list.nodes.len();
        if len > MAX_LIST_NODES {
          out.push(Diagnostic::warning(
            DiagnosticCode::VisualDensityExceeded,
            Some(format!("{wpath}.nodes")),
            format!("Linked list has {len} nodes (recommended <= {MAX_LIST_NODES})"),
            Some(
              "Trim the linked list example to <= 8–10 nodes so arrows and pointers stay crisp.",
            ),
          ));
        }
        for (pi, ptr) in list.pointers.iter().enumerate() {
          if ptr.name.trim().is_empty() {
            out.push(Diagnostic::error(
              DiagnosticCode::IrSchemaError,
              Some(format!("{wpath}.pointers[{pi}].name")),
              "List pointer `name` cannot be empty",
              Some("Provide a short pointer label such as `head`, `prev`, or `curr`."),
            ));
          }
          if ptr.index >= len {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.pointers[{pi}].index")),
              format!(
                "List pointer '{}' targets index {} on list of length {len}",
                ptr.name, ptr.index
              ),
              Some(if len == 0 {
                "Add nodes to `list.nodes` or remove pointers on an empty list.".to_string()
              } else {
                format!("Use an index in `0..={}`.", len - 1)
              }),
            ));
          }
        }
        for (hi, hl) in list.highlights.iter().enumerate() {
          if hl.index >= len {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.highlights[{hi}].index")),
              format!(
                "List highlight targets index {} on list of length {len}",
                hl.index
              ),
              Some(if len == 0 {
                "Add nodes to `list.nodes` or remove highlights on an empty list.".to_string()
              } else {
                format!("Use an index in `0..={}`.", len - 1)
              }),
            ));
          }
        }
      }
      VisualWidget::Tree(tree) => {
        let len = tree.nodes.len();
        let has_any = tree.nodes.iter().any(Option::is_some);
        if !has_any {
          out.push(Diagnostic::error(
            DiagnosticCode::VisualOutOfBounds,
            Some(format!("{wpath}.nodes")),
            "Tree widget must contain at least one non-null node",
            Some("Provide a level-order `nodes` array starting with a non-null root at index 0."),
          ));
        }
        if len > MAX_TREE_SLOTS {
          out.push(Diagnostic::warning(
            DiagnosticCode::VisualDensityExceeded,
            Some(format!("{wpath}.nodes")),
            format!(
              "Tree widget has {len} level-order slots (recommended <= {MAX_TREE_SLOTS}, max depth 4)"
            ),
            Some("Keep binary tree / heap examples within 4 levels (<= 15 slots) so node circles stay crisp."),
          ));
        }
        if tree.pointers.len() > MAX_ARRAY_POINTERS {
          out.push(Diagnostic::warning(
            DiagnosticCode::VisualDensityExceeded,
            Some(format!("{wpath}.pointers")),
            format!(
              "Tree widget has {} pointers (recommended <= {MAX_ARRAY_POINTERS})",
              tree.pointers.len()
            ),
            Some("Keep only active traversal or sift pointers visible (typically 1–3)."),
          ));
        }
        for (ni, slot) in tree.nodes.iter().enumerate() {
          if ni > 0 && slot.is_some() {
            let parent = (ni - 1) / 2;
            if tree.nodes.get(parent).and_then(Option::as_ref).is_none() {
              out.push(Diagnostic::error(
                DiagnosticCode::VisualOutOfBounds,
                Some(format!("{wpath}.nodes[{ni}]")),
                format!("Orphan tree node at slot {ni}: parent slot {parent} is null"),
                Some(format!(
                  "Populate parent slot {parent} or set slot {ni} to `null`."
                )),
              ));
            }
          }
        }
        for (pi, ptr) in tree.pointers.iter().enumerate() {
          if ptr.name.trim().is_empty() {
            out.push(Diagnostic::error(
              DiagnosticCode::IrSchemaError,
              Some(format!("{wpath}.pointers[{pi}].name")),
              "Tree pointer `name` cannot be empty",
              Some("Provide a short pointer label such as `i`, `parent`, or `curr`."),
            ));
          }
          if ptr.index >= len || tree.nodes[ptr.index].is_none() {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.pointers[{pi}].index")),
              format!(
                "Tree pointer '{}' targets missing/null slot {} (length {len})",
                ptr.name, ptr.index
              ),
              Some("Point to a non-null slot index in `tree.nodes`."),
            ));
          }
        }
        for (hi, hl) in tree.highlights.iter().enumerate() {
          if hl.index >= len || tree.nodes[hl.index].is_none() {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.highlights[{hi}].index")),
              format!(
                "Tree highlight targets missing/null slot {} (length {len})",
                hl.index
              ),
              Some("Target a non-null slot index in `tree.nodes`."),
            ));
          }
        }
        for (ei, &child) in tree.active_edges.iter().enumerate() {
          let valid = child > 0
            && child < len
            && tree.nodes[child].is_some()
            && tree.nodes[(child - 1) / 2].is_some();
          if !valid {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.active_edges[{ei}]")),
              format!(
                "Tree `active_edges` entry {child} does not reference a valid non-root child with a non-null parent"
              ),
              Some("Use a child slot index `c >= 1` where both `nodes[c]` and `nodes[(c - 1) / 2]` are non-null."),
            ));
          }
        }
      }
      VisualWidget::Graph(graph) => {
        if graph.nodes.is_empty() {
          out.push(Diagnostic::error(
            DiagnosticCode::VisualOutOfBounds,
            Some(format!("{wpath}.nodes")),
            "Graph widget must contain at least 1 node",
            Some("Add 2–8 nodes to `graph.nodes` or remove the graph widget."),
          ));
        }
        if graph.nodes.len() > MAX_GRAPH_NODES {
          out.push(Diagnostic::warning(
            DiagnosticCode::VisualDensityExceeded,
            Some(format!("{wpath}.nodes")),
            format!(
              "Graph widget has {} nodes (recommended <= {MAX_GRAPH_NODES})",
              graph.nodes.len()
            ),
            Some(
              "Trim to <= 10 teaching nodes in `CodeCard`, or delegate large graphs to `SpecDraw`.",
            ),
          ));
        }
        if graph.edges.len() > MAX_GRAPH_EDGES {
          out.push(Diagnostic::warning(
            DiagnosticCode::VisualDensityExceeded,
            Some(format!("{wpath}.edges")),
            format!(
              "Graph widget has {} edges (recommended <= {MAX_GRAPH_EDGES})",
              graph.edges.len()
            ),
            Some("Keep teaching graphs sparse (<= 20 edges) so weights and directions stay crisp."),
          ));
        }
        if graph.pointers.len() > MAX_ARRAY_POINTERS {
          out.push(Diagnostic::warning(
            DiagnosticCode::VisualDensityExceeded,
            Some(format!("{wpath}.pointers")),
            format!(
              "Graph widget has {} pointers (recommended <= {MAX_ARRAY_POINTERS})",
              graph.pointers.len()
            ),
            Some("Keep only active traversal pointers visible (typically 1–3)."),
          ));
        }
        let mut node_ids = BTreeSet::new();
        for (ni, node) in graph.nodes.iter().enumerate() {
          if node.id.trim().is_empty() {
            out.push(Diagnostic::error(
              DiagnosticCode::IrSchemaError,
              Some(format!("{wpath}.nodes[{ni}].id")),
              "Graph node `id` cannot be empty",
              Some("Give each graph node a short unique id such as `A`, `B`, or `0`."),
            ));
          } else if !node_ids.insert(node.id.as_str()) {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.nodes[{ni}].id")),
              format!("Duplicate graph node id '{}'", node.id),
              Some("Ensure every node in `graph.nodes` has a unique `id`."),
            ));
          }
          let check_coord = |val: f32| val.is_finite() && (0.0..=1.0).contains(&val);
          if graph.layout == crate::ir::GraphLayoutMode::Coords {
            let ok = node.x.is_some_and(check_coord) && node.y.is_some_and(check_coord);
            if !ok {
              out.push(Diagnostic::error(
                DiagnosticCode::VisualOutOfBounds,
                Some(format!("{wpath}.nodes[{ni}]")),
                format!(
                  "Graph node '{}' requires finite `x` and `y` in `0.0..=1.0` when `layout: \"coords\"`",
                  node.id
                ),
                Some("Provide normalized `x` and `y` in `[0.0, 1.0]`, or use `layout: \"circle\"` / `\"grid\"`."),
              ));
            }
          } else {
            if let Some(x) = node.x
              && !check_coord(x)
            {
              out.push(Diagnostic::error(
                DiagnosticCode::VisualOutOfBounds,
                Some(format!("{wpath}.nodes[{ni}].x")),
                format!(
                  "Graph node '{}' coordinate `x` ({x}) must be in `0.0..=1.0`",
                  node.id
                ),
                Some("Clamp `x` to `[0.0, 1.0]`."),
              ));
            }
            if let Some(y) = node.y
              && !check_coord(y)
            {
              out.push(Diagnostic::error(
                DiagnosticCode::VisualOutOfBounds,
                Some(format!("{wpath}.nodes[{ni}].y")),
                format!(
                  "Graph node '{}' coordinate `y` ({y}) must be in `0.0..=1.0`",
                  node.id
                ),
                Some("Clamp `y` to `[0.0, 1.0]`."),
              ));
            }
          }
        }
        for (ei, edge) in graph.edges.iter().enumerate() {
          if !node_ids.contains(edge.from.as_str()) {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.edges[{ei}].from")),
              format!(
                "Graph edge source '{}' does not match any node `id`",
                edge.from
              ),
              Some("Use an existing `id` from `graph.nodes`."),
            ));
          }
          if !node_ids.contains(edge.to.as_str()) {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.edges[{ei}].to")),
              format!(
                "Graph edge target '{}' does not match any node `id`",
                edge.to
              ),
              Some("Use an existing `id` from `graph.nodes`."),
            ));
          }
        }
        for (pi, ptr) in graph.pointers.iter().enumerate() {
          if ptr.name.trim().is_empty() {
            out.push(Diagnostic::error(
              DiagnosticCode::IrSchemaError,
              Some(format!("{wpath}.pointers[{pi}].name")),
              "Graph pointer `name` cannot be empty",
              Some("Provide a short pointer label such as `u`, `curr`, or `src`."),
            ));
          }
          if !node_ids.contains(ptr.node.as_str()) {
            out.push(Diagnostic::error(
              DiagnosticCode::VisualOutOfBounds,
              Some(format!("{wpath}.pointers[{pi}].node")),
              format!(
                "Graph pointer '{}' targets unknown node '{}'",
                ptr.name, ptr.node
              ),
              Some("Set `node` to an existing `id` from `graph.nodes`."),
            ));
          }
        }
      }
    }
  }
}

fn collect_layout_diagnostics(
  doc: &Document,
  layout: &CardLayout,
  step_idx: usize,
  is_multi_step: bool,
  out: &mut Vec<Diagnostic>,
) {
  let step_note = if is_multi_step {
    format!(" (step {})", step_idx + 1)
  } else {
    String::new()
  };

  for anchor_err in &layout.metrics.anchor_errors {
    out.push(Diagnostic::error(
      DiagnosticCode::AnchorNotFound,
      Some(anchor_err.path.clone()),
      anchor_err.message.clone(),
      anchor_err.suggestion.clone(),
    ));
  }

  for anchor_warn in &layout.metrics.anchor_warnings {
    out.push(Diagnostic::warning(
      DiagnosticCode::AmbiguousAnchor,
      Some(anchor_warn.path.clone()),
      anchor_warn.message.clone(),
      anchor_warn.suggestion.clone(),
    ));
  }

  for ov in &layout.metrics.overflow_lines {
    out.push(
      Diagnostic::error(
        DiagnosticCode::LineOverflow,
        Some(ov.path.clone()),
        format!(
          "Line L{} overflows usable width by {:.1} px{step_note}",
          ov.display_line, ov.overflow_px
        ),
        Some(
          "Set `canvas.wrap: \"auto\"`, widen `canvas.width`, or run `codecard validate --fix`.",
        ),
      )
      .with_fixable(true),
    );
  }

  if layout.effective_font_size + 0.05 < layout.min_font_size {
    out.push(Diagnostic::error(
      DiagnosticCode::FontBelowMin,
      Some("canvas.font_size"),
      format!(
        "Effective font size {:.1} px is below `min_font_size` {:.1} px{step_note}",
        layout.effective_font_size, layout.min_font_size
      ),
      Some("Reduce visible lines with `focus.context_lines` / `fold`, or split into a `sequence`."),
    ));
  }

  if let Some(max_lines) = doc.canvas.preset.recommended_max_lines() {
    let max_pane_lines = layout
      .panes
      .iter()
      .map(|p| {
        p.rows
          .iter()
          .filter(|r| matches!(r, crate::layout::PaneRow::Code(_)))
          .count()
      })
      .max()
      .unwrap_or(0);
    if max_pane_lines > max_lines {
      out.push(Diagnostic::warning(
        DiagnosticCode::ExcessiveDensity,
        Some("card"),
        format!(
          "Visible code line count ({max_pane_lines}) exceeds recommended cap ({max_lines}) for preset {:?}{step_note}",
          doc.canvas.preset
        ),
        Some("Use `focus.context_lines` to fold surrounding lines or split into multiple `sequence` steps."),
      ));
    }
  }

  let mut seen_missing = BTreeSet::new();
  for mg in &layout.metrics.missing_glyphs {
    if !seen_missing.insert((mg.path.clone(), mg.display_line, mg.hit.codepoint)) {
      continue;
    }
    let loc = mg
      .display_line
      .map_or_else(String::new, |l| format!(" on L{l}"));
    let reason = if mg.hit.is_emoji_or_vs {
      "unsupported color emoji / variation selector"
    } else {
      "missing glyph (.notdef)"
    };
    out.push(Diagnostic::error(
      DiagnosticCode::MissingGlyph,
      Some(mg.path.clone()),
      format!(
        "Character '{}' (U+{:04X}) triggered {reason}{loc}{step_note}",
        mg.hit.ch, mg.hit.codepoint
      ),
      Some("Replace with vector-safe symbols (`✓`, `✗`, `⚠`, `①`) or pass `--font-dir` with a covering font."),
    ));
  }

  for col in &layout.metrics.annotation_collisions {
    out.push(
      Diagnostic::error(
        DiagnosticCode::AnnotationCollision,
        Some(col.path.clone()),
        format!(
          "Callout '{}' overlaps '{}' in rendered layout{step_note}",
          col.label_a, col.label_b
        ),
        Some("Shorten the label, switch `placement: \"below\"`, or run `codecard validate --fix`."),
      )
      .with_fixable(true),
    );
  }
}

fn check_contrast(theme: &ResolvedTheme, layouts: &[CardLayout], out: &mut Vec<Diagnostic>) {
  let bg = theme.card_bg;
  let text_ratio = theme.text_fg.contrast_ratio(bg);
  if text_ratio < 4.5 {
    out.push(Diagnostic::warning(
      DiagnosticCode::ContrastBelowAa,
      Some("theme.tokens"),
      format!("Primary text contrast {text_ratio:.2}:1 is below WCAG-AA (4.5:1)"),
      Some("Choose a built-in WCAG-AA theme preset or increase foreground/background contrast."),
    ));
  }

  for (name, color) in [
    ("keyword", theme.syntax.keyword),
    ("string", theme.syntax.string),
    ("function", theme.syntax.function),
    ("type_name", theme.syntax.type_name),
  ] {
    let ratio = color.contrast_ratio(bg);
    if ratio < 4.5 {
      out.push(Diagnostic::warning(
        DiagnosticCode::ContrastBelowAa,
        Some(format!("theme.tokens.{name}")),
        format!("Syntax token '{name}' contrast {ratio:.2}:1 is below WCAG-AA (4.5:1)"),
        Some("Adjust `theme.tokens` or revert to the preset default."),
      ));
    }
  }

  let min_dim = layouts
    .iter()
    .filter_map(|l| l.metrics.effective_dim_opacity)
    .reduce(f32::min);
  if let Some(alpha) = min_dim {
    let dimmed = theme.text_fg.blend_over(bg, alpha);
    let ratio = dimmed.contrast_ratio(bg);
    if ratio < 2.5 {
      out.push(Diagnostic::warning(
        DiagnosticCode::ContrastBelowAa,
        Some("card.focus.dim_opacity"),
        format!(
          "Dimmed context contrast {ratio:.2}:1 at dim_opacity={alpha:.2} is below readability floor (2.5:1)"
        ),
        Some("Increase `focus.dim_opacity` (recommended >= 0.35 on dark themes, >= 0.55 on light/PDF themes)."),
      ));
    }
  }

  if layouts.iter().any(|l| l.cover.is_some()) {
    let title_ratio = theme.title_fg.contrast_ratio(bg);
    if title_ratio < 4.5 {
      out.push(Diagnostic::warning(
        DiagnosticCode::ContrastBelowAa,
        Some("theme.tokens.title_fg"),
        format!("Cover title contrast {title_ratio:.2}:1 is below WCAG-AA (4.5:1)"),
        Some("Increase `theme.tokens.title_fg` contrast against `card_bg`."),
      ));
    }
    let subtitle_ratio = theme.subtitle_fg.contrast_ratio(bg);
    if subtitle_ratio < 4.5 {
      out.push(Diagnostic::warning(
        DiagnosticCode::ContrastBelowAa,
        Some("theme.tokens.subtitle_fg"),
        format!("Cover subtitle contrast {subtitle_ratio:.2}:1 is below WCAG-AA (4.5:1)"),
        Some("Increase `theme.tokens.subtitle_fg` contrast against `card_bg`."),
      ));
    }
  }

  let mut checked_tones = BTreeSet::new();
  for layout in layouts {
    for &tone in &layout.metrics.focus_tones {
      if !checked_tones.insert(tone_key(tone)) {
        continue;
      }
      let pal = theme.tone(tone);
      let label_ratio = pal.label_fg.contrast_ratio(bg);
      if label_ratio < 4.5 {
        out.push(Diagnostic::warning(
          DiagnosticCode::ContrastBelowAa,
          Some(format!("theme.tokens.{}", tone_key(tone))),
          format!(
            "Focus tone '{}' label contrast {label_ratio:.2}:1 is below WCAG-AA (4.5:1)",
            tone_key(tone)
          ),
          Some("Adjust the tone color override or use the built-in theme preset."),
        ));
      }
    }
  }
}

const fn tone_key(tone: Tone) -> &'static str {
  match tone {
    Tone::Accent => "accent",
    Tone::Info => "info",
    Tone::Warning => "warning",
    Tone::Danger => "danger",
    Tone::Success => "success",
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ir::AnnotationOverride;

  const FIXTURE_PPT: &str = include_str!("../../../fixtures/ppt-tokio-mutex.codecard.yaml");
  const FIXTURE_PDF: &str = include_str!("../../../fixtures/pdf-lock-comparison.codecard.yaml");
  const FIXTURE_DIFF: &str =
    include_str!("../../../fixtures/diff-auth-constant-time.codecard.yaml");
  const FIXTURE_VIDEO: &str = include_str!("../../../fixtures/video-auth-refactor.codecard.json");

  fn minimal_single_yaml(extra_canvas: &str, extra_theme: &str, extra_card: &str) -> String {
    format!(
      r#"version: "0.1"
meta:
  title: "Lint Gate Test"
canvas:
  preset: "ppt-16x9"
{extra_canvas}
theme:
  preset: "tokyo-night"
{extra_theme}
card:
  kind: "single"
  language: "rust"
  code: |
    pub fn add(a: i32, b: i32) -> i32 {{
      a + b
    }}
{extra_card}
"#
    )
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn all_four_golden_fixtures_pass_strict_lint_with_zero_errors_and_zero_warnings() {
    let mut engine = TextEngine::with_default_fonts();
    for (name, raw) in [
      ("ppt", FIXTURE_PPT),
      ("pdf", FIXTURE_PDF),
      ("diff", FIXTURE_DIFF),
      ("video", FIXTURE_VIDEO),
    ] {
      let report = validate_source(raw, &mut engine);
      assert!(
        report.is_strict_ok(),
        "{name} failed strict lint: {} -> {:?}",
        report.summary,
        report.diagnostics
      );
    }
  }

  // Gate 1 (Red -> Green): IR_SCHEMA_ERROR
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_ir_schema_error_red_then_green() {
    let mut engine = TextEngine::with_default_fonts();
    let red = minimal_single_yaml("  padding: 999", "", "");
    let r_red = validate_source(&red, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::IrSchemaError)
    );

    let green = minimal_single_yaml("  padding: 32", "", "");
    let r_green = validate_source(&green, &mut engine);
    assert!(r_green.is_strict_ok(), "{:?}", r_green.diagnostics);
  }

  // Gate 2 (Red -> Green): UNSUPPORTED_LANGUAGE
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_unsupported_language_red_then_green() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse");
    if let Card::Single(ref mut c) = doc.card {
      c.language = "rsut".to_string();
    }
    let r_red = validate_document(&doc, &mut engine);
    let diag = r_red
      .diagnostics
      .iter()
      .find(|d| d.code == DiagnosticCode::UnsupportedLanguage)
      .expect("expected UNSUPPORTED_LANGUAGE");
    assert!(diag.suggestion.as_deref().unwrap_or("").contains("rust"));

    if let Card::Single(ref mut c) = doc.card {
      c.language = "rust".to_string();
    }
    assert!(validate_document(&doc, &mut engine).is_strict_ok());
  }

  // Gate 3 (Red -> Green): ANCHOR_NOT_FOUND
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_anchor_not_found_red_then_green() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse");
    if let Card::Single(ref mut c) = doc.card
      && let Some(ref mut f) = c.focus
    {
      f.items[1].target = crate::ir::Anchor::Match {
        pattern: "state.tx.nonexistent_call()".to_string(),
        occurrence: None,
      };
    }
    let r_red = validate_document(&doc, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::AnchorNotFound)
    );

    let green = Document::parse(FIXTURE_PPT).expect("parse");
    assert!(validate_document(&green, &mut engine).is_strict_ok());
  }

  // Gate 4 (Red -> Green): EMPTY_CODE
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_empty_code_red_then_green() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(&minimal_single_yaml("", "", "")).expect("parse");
    if let Card::Single(ref mut c) = doc.card {
      c.code = "   \n  ".to_string();
    }
    let r_red = validate_document(&doc, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::EmptyCode)
    );

    if let Card::Single(ref mut c) = doc.card {
      c.code = "fn ok() {}".to_string();
    }
    assert!(validate_document(&doc, &mut engine).is_strict_ok());
  }

  // Gate 5 (Red -> Green + --fix): LINE_OVERFLOW
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_line_overflow_red_then_autofix_green() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(&minimal_single_yaml(
      "  wrap: \"none\"\n  font_size: 20.0",
      "",
      "",
    ))
    .expect("parse");
    if let Card::Single(ref mut c) = doc.card {
      c.code = format!(
        "pub fn very_long_signature({}) -> Result<()> {{ Ok(()) }}",
        "arg_name: String, ".repeat(12)
      );
    }
    let r_red = validate_document(&doc, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::LineOverflow && d.fixable)
    );

    let fixed = fix_document(&mut doc, &mut engine);
    assert!(
      fixed
        .actions
        .iter()
        .any(|a| a.code == DiagnosticCode::LineOverflow)
    );
    assert!(
      fixed.report.is_strict_ok(),
      "{:?}",
      fixed.report.diagnostics
    );
  }

  // Gate 6 (Red -> Green): FONT_BELOW_MIN
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_font_below_min_red_then_green() {
    let mut engine = TextEngine::with_default_fonts();
    let red = minimal_single_yaml("  font_size: 12.0\n  min_font_size: 16.0", "", "");
    let r_red = validate_source(&red, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::FontBelowMin)
    );

    let green = minimal_single_yaml("  font_size: 18.0\n  min_font_size: 16.0", "", "");
    assert!(validate_source(&green, &mut engine).is_strict_ok());
  }

  // Gate 7 (Red -> Green): EXCESSIVE_DENSITY
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_excessive_density_red_then_green() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc =
      Document::parse(&minimal_single_yaml("  min_font_size: 10.0", "", "")).expect("parse");
    if let Card::Single(ref mut c) = doc.card {
      c.code = (1..=26)
        .map(|i| format!("let v{i} = {i};"))
        .collect::<Vec<_>>()
        .join("\n");
    }
    let r_red = validate_document(&doc, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::ExcessiveDensity)
    );

    if let Card::Single(ref mut c) = doc.card {
      c.code = (1..=10)
        .map(|i| format!("let v{i} = {i};"))
        .collect::<Vec<_>>()
        .join("\n");
    }
    assert!(validate_document(&doc, &mut engine).is_strict_ok());
  }

  // Gate 8 (Red -> Green): MISSING_GLYPH
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_missing_glyph_red_then_green() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(&minimal_single_yaml("", "", "")).expect("parse");
    if let Card::Single(ref mut c) = doc.card {
      c.code = "// 🚀 rocket emoji breaks monochrome font\nfn launch() {}".to_string();
    }
    let r_red = validate_document(&doc, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::MissingGlyph)
    );

    if let Card::Single(ref mut c) = doc.card {
      c.code = "// ✓ vector-safe check\nfn launch() {}".to_string();
    }
    assert!(validate_document(&doc, &mut engine).is_strict_ok());
  }

  // Gate 9 (Red -> Green + --fix): ANNOTATION_COLLISION
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_annotation_collision_red_then_autofix_green() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse");
    doc.overrides.annotations.insert(
      "snapshot_copy".to_string(),
      AnnotationOverride {
        dx: 0.0,
        dy: -40.0,
        placement: Some(AnnotationPlacement::Below),
      },
    );
    let r_red = validate_document(&doc, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::AnnotationCollision && d.fixable)
    );

    let fixed = fix_document(&mut doc, &mut engine);
    assert!(
      fixed
        .actions
        .iter()
        .any(|a| a.code == DiagnosticCode::AnnotationCollision)
    );
    assert!(
      fixed.report.is_strict_ok(),
      "{:?}",
      fixed.report.diagnostics
    );
  }

  // Gate 10 (Red -> Green): CONTRAST_BELOW_AA
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_contrast_below_aa_red_then_green() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse");
    // Dimming too aggressively on light theme drops contrast below 2.5:1.
    doc.theme.preset = crate::ir::ThemePreset::AcademicPrint;
    if let Card::Single(ref mut c) = doc.card
      && let Some(ref mut f) = c.focus
    {
      f.dim_opacity = Some(0.18);
    }
    let r_red = validate_document(&doc, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::ContrastBelowAa)
    );

    if let Card::Single(ref mut c) = doc.card
      && let Some(ref mut f) = c.focus
    {
      f.dim_opacity = Some(0.62);
    }
    assert!(validate_document(&doc, &mut engine).is_strict_ok());
  }

  // Gate 11 (Red -> Green + --fix): ORPHAN_OVERRIDE
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_orphan_override_red_then_autofix_green() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse");
    doc
      .overrides
      .annotations
      .insert("stale_id".to_string(), AnnotationOverride::default());
    let r_red = validate_document(&doc, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::OrphanOverride && d.fixable)
    );

    let fixed = fix_document(&mut doc, &mut engine);
    assert!(
      fixed
        .actions
        .iter()
        .any(|a| a.code == DiagnosticCode::OrphanOverride)
    );
    assert!(fixed.report.is_strict_ok());
  }

  // Gate 12 (Red -> Green): FORBIDDEN_TERM
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_forbidden_term_red_then_green() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse");
    if let Card::Single(ref mut c) = doc.card {
      c.code.push_str("\n// TODO_PLACEHOLDER\n");
    }
    let r_red = validate_document(&doc, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::ForbiddenTerm)
    );

    let mut wm_doc = Document::parse(FIXTURE_PPT).expect("parse");
    wm_doc.meta.watermark = Some("@dev · TODO_PLACEHOLDER".to_string());
    let wm_red = validate_document(&wm_doc, &mut engine);
    assert!(wm_red.diagnostics.iter().any(
      |d| d.code == DiagnosticCode::ForbiddenTerm && d.path.as_deref() == Some("meta.watermark")
    ));

    wm_doc.meta.watermark = Some("@codecard · codecard.dev".to_string());
    assert!(validate_document(&wm_doc, &mut engine).is_strict_ok());

    let clean = Document::parse(FIXTURE_PPT).expect("parse");
    assert!(validate_document(&clean, &mut engine).is_strict_ok());
  }

  // Gate 13 (Red -> Green): INVALID_TIMELINE
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_invalid_timeline_red_then_green() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_VIDEO).expect("parse");
    if let Card::Sequence(ref mut seq) = doc.card {
      seq.steps[2].at = Some("00:02.000".to_string()); // Earlier than step 1 ("00:03.500")!
    }
    let r_red = validate_document(&doc, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::InvalidTimeline)
    );

    let clean = Document::parse(FIXTURE_VIDEO).expect("parse");
    assert!(validate_document(&clean, &mut engine).is_strict_ok());
  }

  // Gate 14 (Red -> Green): FONT_NOT_FOUND
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_font_not_found_red_then_green() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse");
    doc.theme.font_family = Some("NonExistentCodeFontXYZ".to_string());
    let r_red = validate_document(&doc, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::FontNotFound
          && d.path.as_deref() == Some("theme.font_family")),
      "expected FONT_NOT_FOUND warning, got: {:?}",
      r_red.diagnostics
    );

    doc.theme.font_family = Some("JetBrains Mono".to_string());
    assert!(validate_document(&doc, &mut engine).is_strict_ok());
  }

  // Gate 15 (Red -> Green): Invalid custom gradient backdrop rejected cleanly
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_invalid_backdrop_red_then_green() {
    use crate::ir::{Backdrop, BackdropPreset, GradientStop, LinearGradientBackdrop};

    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse");
    doc.canvas.backdrop = Some(Backdrop::Linear(LinearGradientBackdrop {
      angle: 135.0,
      stops: vec![GradientStop {
        color: "#ff0000".to_string(),
        offset: Some(0.0),
      }],
      radius: None,
    }));
    let r_red = validate_document(&doc, &mut engine);
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::IrSchemaError
          && d.path.as_deref() == Some("canvas.backdrop")),
      "expected IR_SCHEMA_ERROR for 1-stop gradient, got: {:?}",
      r_red.diagnostics
    );

    doc.canvas.backdrop = Some(Backdrop::Preset(BackdropPreset::Aurora));
    assert!(validate_document(&doc, &mut engine).is_strict_ok());
  }

  // Gate 16 (Red -> Green): Social 3:4 carousel cover step (empty title, forbidden term, contrast)
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_social_carousel_cover_red_then_green() {
    let base = r#"version: "0.1"
meta:
  slug: "social-demo"
  title: "Rust Concurrency Tip"
  watermark: "@hal"
  forbidden:
    - "SECRET_TOKEN"
canvas:
  preset: "social-3x4"
  backdrop: "aurora"
  padding: 44
card:
  kind: "sequence"
  language: "rust"
  progress_badge: true
  steps:
    - id: "cover"
      duration_ms: 2500
      cover:
        eyebrow: "RUST · SERIES"
        title: "Avoid Holding Mutex Across .await"
        subtitle: "Scope the guard so futures remain Send"
        tags: ["Rust", "Tokio", "Async"]
        tone: "accent"
    - id: "step_1"
      title: "01 · Drop guard before .await"
      transition: "fade"
      filename: "src/worker.rs"
      code: |
        let snapshot = {
          let guard = state.lock()?;
          guard.clone()
        };
        tx.send(snapshot).await?;
"#;
    let mut engine = TextEngine::with_default_fonts();
    let clean = Document::from_yaml(base).expect("parse valid social carousel");
    assert!(
      validate_document(&clean, &mut engine).is_strict_ok(),
      "clean social carousel should pass strictly: {:?}",
      validate_document(&clean, &mut engine).diagnostics
    );

    // Red 1: empty cover title -> IR_SCHEMA_ERROR
    let mut empty_title = clean.clone();
    if let Card::Sequence(ref mut seq) = empty_title.card
      && let Some(ref mut cov) = seq.steps[0].cover
    {
      cov.title = "   ".to_string();
    }
    assert!(
      validate_document(&empty_title, &mut engine)
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::IrSchemaError
          && d.path.as_deref() == Some("card.steps[0].cover.title"))
    );

    // Red 2: forbidden term inside cover tags -> FORBIDDEN_TERM
    let mut leaked = clean.clone();
    if let Card::Sequence(ref mut seq) = leaked.card
      && let Some(ref mut cov) = seq.steps[0].cover
    {
      cov.tags.push("SECRET_TOKEN".to_string());
    }
    assert!(
      validate_document(&leaked, &mut engine)
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::ForbiddenTerm
          && d.path.as_deref() == Some("card.steps[0].cover.tags[3]"))
    );

    // Red 3: low-contrast cover title token -> CONTRAST_BELOW_AA
    let mut low_contrast = clean;
    low_contrast
      .theme
      .tokens
      .insert("title_fg".to_string(), "#1f2335".to_string());
    assert!(
      validate_document(&low_contrast, &mut engine)
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::ContrastBelowAa
          && d.path.as_deref() == Some("theme.tokens.title_fg"))
    );

    // Green: restoring clean token clears all warnings/errors
    low_contrast.theme.tokens.remove("title_fg");
    assert!(validate_document(&low_contrast, &mut engine).is_strict_ok());
  }

  // Gate 17 (Red -> Green): Execution-trace value lenses (`values`: anchor, forbidden, contrast, empty text)
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_value_lenses_red_then_green() {
    let base = r#"version: "0.1"
meta:
  slug: "value-lens-test"
  title: "Sliding Window Step"
  forbidden:
    - "LEAKED_VAL"
canvas:
  preset: "ppt-16x9"
card:
  kind: "single"
  filename: "src/window.rs"
  language: "rust"
  code: |
    let mut left = 0;
    let mut sum = 0;
    for right in 0..nums.len() {
      sum += nums[right];
    }
  values:
    - target: { match: "let mut left = 0;" }
      text: "left = 0"
      tone: "info"
    - target: { match: "sum += nums[right];" }
      text: "right = 2, sum = 9"
      tone: "success"
      changed: true
"#;
    let mut engine = TextEngine::with_default_fonts();
    let clean = Document::from_yaml(base).expect("parse value lens yaml");
    assert!(
      validate_document(&clean, &mut engine).is_strict_ok(),
      "clean value lens card should pass strictly: {:?}",
      validate_document(&clean, &mut engine).diagnostics
    );

    // Red 1: broken anchor -> ANCHOR_NOT_FOUND
    let mut bad_anchor = clean.clone();
    if let Card::Single(ref mut c) = bad_anchor.card {
      c.values[0].target = crate::ir::Anchor::Match {
        pattern: "does_not_exist()".to_string(),
        occurrence: None,
      };
    }
    assert!(
      validate_document(&bad_anchor, &mut engine)
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::AnchorNotFound
          && d.path.as_deref() == Some("card.values[0].target"))
    );

    // Red 2: empty value text -> IR_SCHEMA_ERROR
    let mut empty_text = clean.clone();
    if let Card::Single(ref mut c) = empty_text.card {
      c.values[0].text = "  ".to_string();
    }
    assert!(
      validate_document(&empty_text, &mut engine)
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::IrSchemaError
          && d.path.as_deref() == Some("card.values[0].text"))
    );

    // Red 3: forbidden term inside value text -> FORBIDDEN_TERM
    let mut leaked = clean.clone();
    if let Card::Single(ref mut c) = leaked.card {
      c.values[1].text = "token = LEAKED_VAL".to_string();
    }
    assert!(
      validate_document(&leaked, &mut engine)
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::ForbiddenTerm
          && d.path.as_deref() == Some("card.values[1].text"))
    );

    // Red 4: low-contrast tone token -> CONTRAST_BELOW_AA
    let mut low_contrast = clean;
    low_contrast
      .theme
      .tokens
      .insert("info".to_string(), "#1f2335".to_string());
    assert!(
      validate_document(&low_contrast, &mut engine)
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::ContrastBelowAa
          && d.path.as_deref() == Some("theme.tokens.info"))
    );

    // Green: restoring clean tone clears all warnings/errors
    low_contrast.theme.tokens.remove("info");
    assert!(validate_document(&low_contrast, &mut engine).is_strict_ok());
  }

  // Gate 18 (Red -> Green): Per-step language override validation in multi-file sequences
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_sequence_step_language_red_then_green() {
    let base = r#"version: "0.1"
meta:
  slug: "multi-tab-lang"
  title: "Cross-File Fullstack Flow"
canvas:
  preset: "ppt-16x9"
theme:
  chrome: "tabs"
card:
  kind: "sequence"
  language: "rust"
  steps:
    - id: "backend"
      filename: "handler.rs"
      code: |
        pub async fn health() -> &'static str { "ok" }
    - id: "frontend"
      filename: "client.ts"
      language: "typescript"
      code: |
        export const ok = await fetch("/health").then((r) => r.text());
"#;
    let mut engine = TextEngine::with_default_fonts();
    let clean = Document::from_yaml(base).expect("parse multi-tab doc");
    assert!(
      validate_document(&clean, &mut engine).is_strict_ok(),
      "valid multi-file sequence should pass strictly: {:?}",
      validate_document(&clean, &mut engine).diagnostics
    );

    let mut bad_lang = clean;
    if let Card::Sequence(ref mut seq) = bad_lang.card {
      seq.steps[1].language = Some("typescrpt".to_string());
    }
    let r_red = validate_document(&bad_lang, &mut engine);
    assert!(
      r_red.diagnostics.iter().any(|d| {
        d.code == DiagnosticCode::UnsupportedLanguage
          && d.path.as_deref() == Some("card.steps[1].language")
      }),
      "expected UNSUPPORTED_LANGUAGE on step 1, got: {:?}",
      r_red.diagnostics
    );

    if let Card::Sequence(ref mut seq) = bad_lang.card {
      seq.steps[1].language = Some("typescript".to_string());
    }
    assert!(validate_document(&bad_lang, &mut engine).is_strict_ok());
  }

  // Gate 19 (Red -> Green): VISUAL_OUT_OF_BOUNDS across array, matrix, and list widgets
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_visual_out_of_bounds_red_then_green() {
    let base = r#"version: "0.1"
meta:
  slug: "algo-visual-oob"
  title: "Algorithm Bounds Check"
  badges:
    - text: "Time O(n)"
      tone: "success"
canvas:
  preset: "ppt-16x9"
card:
  kind: "single"
  language: "rust"
  code: |
    let mid = lo + (hi - lo) / 2;
    if nums[mid] < target { lo = mid + 1; }
  cursor:
    match: "let mid = lo + (hi - lo) / 2;"
  visual:
    title: "State"
    items:
      - kind: "array"
        label: "nums"
        values: ["1", "3", "5", "7"]
        pointers:
          - { name: "mid", index: 1, tone: "accent" }
        ranges:
          - { start: 0, end: 3, label: "search", tone: "info" }
        highlights:
          - { index: 1, tone: "success", changed: true }
      - kind: "matrix"
        label: "dp"
        row_headers: ["r0", "r1"]
        col_headers: ["c0", "c1", "c2"]
        rows:
          - ["0", "1", "2"]
          - ["0", "2", "4"]
        active: { row: 1, col: 2 }
        sources:
          - { row: 0, col: 2 }
      - kind: "list"
        label: "nodes"
        nodes: ["10", "20"]
        pointers:
          - { name: "curr", index: 1, tone: "info" }
"#;
    let mut engine = TextEngine::with_default_fonts();
    let clean = Document::from_yaml(base).expect("parse visual bounds doc");
    assert!(
      validate_document(&clean, &mut engine).is_strict_ok(),
      "clean visual doc should pass strictly: {:?}",
      validate_document(&clean, &mut engine).diagnostics
    );

    // Red 1: array pointer OOB, inverted range, highlight OOB
    let mut bad_arr = clean.clone();
    if let Card::Single(ref mut c) = bad_arr.card
      && let Some(ref mut vis) = c.visual
      && let VisualWidget::Array(ref mut arr) = vis.items[0]
    {
      arr.pointers[0].index = 9;
      arr.ranges[0].start = 3;
      arr.ranges[0].end = 1;
      arr.highlights[0].index = 4;
    }
    let r_arr = validate_document(&bad_arr, &mut engine);
    assert!(r_arr.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[0].pointers[0].index")
    }));
    assert!(r_arr.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[0].ranges[0]")
    }));
    assert!(r_arr.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[0].highlights[0].index")
    }));

    // Red 2: ragged matrix row + OOB active/source + header mismatch
    let mut bad_mat = clean.clone();
    if let Card::Single(ref mut c) = bad_mat.card
      && let Some(ref mut vis) = c.visual
      && let VisualWidget::Matrix(ref mut mat) = vis.items[1]
    {
      mat.rows[1].pop();
      mat.active = Some(crate::ir::MatrixCoord { row: 4, col: 0 });
      mat.sources[0] = crate::ir::MatrixCoord { row: 0, col: 5 };
      mat.col_headers.push("extra".to_string());
    }
    let r_mat = validate_document(&bad_mat, &mut engine);
    assert!(r_mat.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[1].rows[1]")
    }));
    assert!(r_mat.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[1].active")
    }));
    assert!(r_mat.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[1].sources[0]")
    }));
    assert!(r_mat.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[1].col_headers")
    }));

    // Red 3: list pointer OOB
    let mut bad_list = clean.clone();
    if let Card::Single(ref mut c) = bad_list.card
      && let Some(ref mut vis) = c.visual
      && let VisualWidget::List(ref mut list) = vis.items[2]
    {
      list.pointers[0].index = 2;
    }
    let r_list = validate_document(&bad_list, &mut engine);
    assert!(r_list.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[2].pointers[0].index")
    }));

    // Green: original clean document remains strictly green
    assert!(validate_document(&clean, &mut engine).is_strict_ok());
  }

  // Gate 20 (Red -> Green): VISUAL_DENSITY_EXCEEDED, cursor anchor, and FORBIDDEN_TERM on visual/badges
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_visual_density_cursor_and_forbidden_red_then_green() {
    let base = r#"version: "0.1"
meta:
  slug: "algo-density-cursor"
  title: "Binary Search Trace"
  badges:
    - text: "Time O(log n)"
      tone: "success"
  forbidden:
    - "SECRET_TOKEN"
canvas:
  preset: "ppt-16x9"
card:
  kind: "single"
  language: "rust"
  code: |
    let mut lo = 0usize;
    let mut hi = nums.len();
    let mid = lo + (hi - lo) / 2;
  cursor:
    match: "let mid = lo + (hi - lo) / 2;"
  visual:
    title: "Search Space"
    note: "Invariant: target in [lo, hi)"
    items:
      - kind: "array"
        label: "nums"
        values: ["1", "3", "5", "7", "9"]
"#;
    let mut engine = TextEngine::with_default_fonts();
    let clean = Document::from_yaml(base).expect("parse doc");
    assert!(validate_document(&clean, &mut engine).is_strict_ok());

    // Red 1: oversized array triggers VISUAL_DENSITY_EXCEEDED
    let mut dense = clean.clone();
    if let Card::Single(ref mut c) = dense.card
      && let Some(ref mut vis) = c.visual
      && let VisualWidget::Array(ref mut arr) = vis.items[0]
    {
      arr.values = (0..20).map(|i| i.to_string()).collect();
    }
    let r_dense = validate_document(&dense, &mut engine);
    assert!(r_dense.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualDensityExceeded
        && d.path.as_deref() == Some("card.visual.items[0].values")
    }));

    // Red 2: broken cursor anchor triggers ANCHOR_NOT_FOUND
    let mut bad_cursor = clean.clone();
    if let Card::Single(ref mut c) = bad_cursor.card {
      c.cursor = Some(crate::ir::Anchor::Match {
        pattern: "does_not_exist()".to_string(),
        occurrence: None,
      });
    }
    let r_cursor = validate_document(&bad_cursor, &mut engine);
    assert!(r_cursor.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::AnchorNotFound && d.path.as_deref() == Some("card.cursor")
    }));

    // Red 3: forbidden term inside meta.badges, visual.note, and array value
    let mut leaked = clean.clone();
    leaked.meta.badges[0].text = "SECRET_TOKEN".to_string();
    if let Card::Single(ref mut c) = leaked.card
      && let Some(ref mut vis) = c.visual
    {
      vis.note = Some("Note: SECRET_TOKEN".to_string());
      if let VisualWidget::Array(ref mut arr) = vis.items[0] {
        arr.values[0] = "SECRET_TOKEN".to_string();
      }
    }
    let r_forbid = validate_document(&leaked, &mut engine);
    assert!(r_forbid.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::ForbiddenTerm && d.path.as_deref() == Some("meta.badges[0].text")
    }));
    assert!(r_forbid.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::ForbiddenTerm && d.path.as_deref() == Some("card.visual.note")
    }));
    assert!(r_forbid.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::ForbiddenTerm
        && d.path.as_deref() == Some("card.visual.items[0].values[0]")
    }));

    // Red 4: empty visual.items & empty badge text -> IR_SCHEMA_ERROR
    let mut empty_vis = clean.clone();
    empty_vis.meta.badges[0].text = " ".to_string();
    if let Card::Single(ref mut c) = empty_vis.card
      && let Some(ref mut vis) = c.visual
    {
      vis.items.clear();
    }
    let r_schema = validate_document(&empty_vis, &mut engine);
    assert!(r_schema.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::IrSchemaError && d.path.as_deref() == Some("meta.badges[0].text")
    }));
    assert!(r_schema.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::IrSchemaError && d.path.as_deref() == Some("card.visual.items")
    }));

    // Green: clean doc passes strictly
    assert!(validate_document(&clean, &mut engine).is_strict_ok());
  }

  // Gate 21 (Red -> Green): Tree & Graph VISUAL_OUT_OF_BOUNDS, VISUAL_DENSITY_EXCEEDED, FORBIDDEN_TERM
  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn gate_tree_and_graph_visual_lint_red_then_green() {
    let base = r#"version: "0.1"
meta:
  slug: "tree-graph-gates"
  title: "Heap & Dijkstra Lint Gates"
  forbidden:
    - "LEAKED_SECRET"
canvas:
  preset: "ppt-16x9"
card:
  kind: "single"
  language: "rust"
  code: |
    heap.swap(i, parent);
    dist[v] = dist[u] + w;
  visual:
    title: "State"
    items:
      - kind: "tree"
        label: "min_heap"
        nodes: ["2", "5", "4", "9", null, "6"]
        show_indices: true
        pointers:
          - { name: "i", index: 1, tone: "accent" }
        highlights:
          - { index: 0, tone: "success", changed: true }
        active_edges: [1]
      - kind: "graph"
        label: "dijkstra"
        layout: "coords"
        directed: true
        nodes:
          - { id: "A", badge: "d=0", x: 0.15, y: 0.50, tone: "success" }
          - { id: "B", badge: "d=2", x: 0.85, y: 0.50, tone: "accent" }
        edges:
          - { from: "A", to: "B", weight: "2", active: true }
        pointers:
          - { name: "u", node: "B", tone: "accent" }
"#;
    let mut engine = TextEngine::with_default_fonts();
    let clean = Document::from_yaml(base).expect("parse tree/graph doc");
    assert!(
      validate_document(&clean, &mut engine).is_strict_ok(),
      "clean tree/graph doc must pass strictly: {:?}",
      validate_document(&clean, &mut engine).diagnostics
    );

    // Red 1: Tree OOB (pointer on null slot, orphan node whose parent is null, root in active_edges)
    let mut bad_tree = clean.clone();
    if let Card::Single(ref mut c) = bad_tree.card
      && let Some(ref mut vis) = c.visual
      && let VisualWidget::Tree(ref mut t) = vis.items[0]
    {
      t.pointers[0].index = 4; // slot 4 is null
      t.active_edges = vec![0]; // root has no parent edge
      t.nodes.extend([None, None, None, Some("99".to_string())]); // slot 9 has parent slot 4 (null!)
    }
    let r_tree = validate_document(&bad_tree, &mut engine);
    assert!(r_tree.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[0].pointers[0].index")
    }));
    assert!(r_tree.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[0].active_edges[0]")
    }));
    assert!(r_tree.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[0].nodes[9]")
    }));

    // Red 2: Tree density (> 15 slots)
    let mut dense_tree = clean.clone();
    if let Card::Single(ref mut c) = dense_tree.card
      && let Some(ref mut vis) = c.visual
      && let VisualWidget::Tree(ref mut t) = vis.items[0]
    {
      t.nodes = (0..16).map(|i| Some(i.to_string())).collect();
    }
    let r_dense_tree = validate_document(&dense_tree, &mut engine);
    assert!(r_dense_tree.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualDensityExceeded
        && d.path.as_deref() == Some("card.visual.items[0].nodes")
    }));

    // Red 3: Graph OOB (duplicate node id, out-of-range coord, unknown edge target, unknown pointer)
    let mut bad_graph = clean.clone();
    if let Card::Single(ref mut c) = bad_graph.card
      && let Some(ref mut vis) = c.visual
      && let VisualWidget::Graph(ref mut g) = vis.items[1]
    {
      g.nodes.push(crate::ir::GraphNode {
        id: "A".to_string(),
        label: None,
        badge: None,
        x: Some(1.5),
        y: Some(0.5),
        tone: None,
        changed: false,
        dimmed: false,
      });
      g.edges[0].to = "Z".to_string();
      g.pointers[0].node = "NOPE".to_string();
    }
    let r_graph = validate_document(&bad_graph, &mut engine);
    assert!(r_graph.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[1].nodes[2].id")
    }));
    assert!(r_graph.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[1].nodes[2]")
    }));
    assert!(r_graph.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[1].edges[0].to")
    }));
    assert!(r_graph.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualOutOfBounds
        && d.path.as_deref() == Some("card.visual.items[1].pointers[0].node")
    }));

    // Red 4: Graph density (> 10 nodes & > 20 edges)
    let mut dense_graph = clean.clone();
    if let Card::Single(ref mut c) = dense_graph.card
      && let Some(ref mut vis) = c.visual
      && let VisualWidget::Graph(ref mut g) = vis.items[1]
    {
      g.layout = crate::ir::GraphLayoutMode::Circle;
      g.nodes = (0..11)
        .map(|i| crate::ir::GraphNode {
          id: format!("N{i}"),
          label: None,
          badge: None,
          x: None,
          y: None,
          tone: None,
          changed: false,
          dimmed: false,
        })
        .collect();
      g.edges = (0..21)
        .map(|i| crate::ir::GraphEdge {
          from: format!("N{}", i % 11),
          to: format!("N{}", (i + 1) % 11),
          weight: None,
          tone: None,
          active: false,
          dimmed: false,
        })
        .collect();
      g.pointers[0].node = "N0".to_string();
    }
    let r_dense_g = validate_document(&dense_graph, &mut engine);
    assert!(r_dense_g.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualDensityExceeded
        && d.path.as_deref() == Some("card.visual.items[1].nodes")
    }));
    assert!(r_dense_g.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::VisualDensityExceeded
        && d.path.as_deref() == Some("card.visual.items[1].edges")
    }));

    // Red 5: FORBIDDEN_TERM inside tree node & graph badge/weight
    let mut leaked = clean.clone();
    if let Card::Single(ref mut c) = leaked.card
      && let Some(ref mut vis) = c.visual
    {
      if let VisualWidget::Tree(ref mut t) = vis.items[0] {
        t.nodes[0] = Some("LEAKED_SECRET".to_string());
      }
      if let VisualWidget::Graph(ref mut g) = vis.items[1] {
        g.nodes[1].badge = Some("LEAKED_SECRET".to_string());
        g.edges[0].weight = Some("LEAKED_SECRET".to_string());
      }
    }
    let r_forbid = validate_document(&leaked, &mut engine);
    assert!(r_forbid.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::ForbiddenTerm
        && d.path.as_deref() == Some("card.visual.items[0].nodes[0]")
    }));
    assert!(r_forbid.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::ForbiddenTerm
        && d.path.as_deref() == Some("card.visual.items[1].nodes[1].badge")
    }));
    assert!(r_forbid.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::ForbiddenTerm
        && d.path.as_deref() == Some("card.visual.items[1].edges[0].weight")
    }));

    // Green: original clean doc passes strictly
    assert!(validate_document(&clean, &mut engine).is_strict_ok());
  }

  #[test]
  fn red_green_duplicate_key_yaml_and_json_with_zero_false_positives_on_list_items() {
    let mut engine = TextEngine::with_default_fonts();

    // Red 1: YAML block mapping duplicate key (`title` repeated in `meta`).
    let dup_yaml = r#"version: "0.1"
meta:
  slug: "dup-test"
  title: "First Title"
  title: "Second Title"
card:
  kind: "single"
  language: "rust"
  code: |
    fn main() {}
"#;
    let r1 = validate_source(dup_yaml, &mut engine);
    assert!(!r1.ok, "duplicate YAML key must fail validation");
    let d1 = r1
      .diagnostics
      .iter()
      .find(|d| d.code == DiagnosticCode::DuplicateKey)
      .expect("DUPLICATE_KEY diagnostic");
    assert_eq!(d1.line, Some(5));
    assert!(d1.message.contains("line 4") && d1.message.contains("line 5"));

    // Red 2: YAML inline flow mapping duplicate key.
    let dup_inline = r#"version: "0.1"
meta:
  slug: "dup-inline"
  title: "Inline Dup"
card:
  kind: "single"
  language: "rust"
  code: |
    fn main() { let x = 1; }
  focus:
    items:
      - { target: { match: "let x = 1;" }, tone: "accent", tone: "success" }
"#;
    let r2 = validate_source(dup_inline, &mut engine);
    assert!(!r2.ok);
    assert!(
      r2.diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::DuplicateKey && d.line == Some(12))
    );

    // Red 3: JSON duplicate key.
    let dup_json = r#"{
  "version": "0.1",
  "meta": {
    "slug": "dup-json",
    "title": "One",
    "title": "Two"
  },
  "card": {
    "kind": "single",
    "language": "rust",
    "code": "fn main() {}\n"
  }
}"#;
    let r3 = validate_source(dup_json, &mut engine);
    assert!(!r3.ok);
    let d3 = r3
      .diagnostics
      .iter()
      .find(|d| d.code == DiagnosticCode::DuplicateKey)
      .expect("JSON DUPLICATE_KEY");
    assert_eq!(d3.line, Some(6));
    assert!(d3.message.contains("line 5") && d3.message.contains("line 6"));

    // Green: distinct YAML list items sharing the same keys (`id`/`title`) + clean `meta`.
    let clean_yaml = r#"version: "0.1"
meta:
  slug: "clean-list"
  title: "Distinct List Items"
card:
  kind: "sequence"
  language: "rust"
  steps:
    - id: "s1"
      title: "Step 1"
      code: |
        let a = 1;
        let b = 2;
    - id: "s2"
      title: "Step 2"
      code: |
        let a = 1;
        let b = 3;
"#;
    let r_ok = validate_source(clean_yaml, &mut engine);
    assert!(
      r_ok.is_strict_ok(),
      "clean YAML sequence must pass strictly: {:?}",
      r_ok.diagnostics
    );
  }

  #[test]
  fn red_green_ir_syntax_hygiene_fences_tabs_and_unquoted_version() {
    let mut engine = TextEngine::with_default_fonts();

    // Red 1: Stray Markdown fences around YAML.
    let fenced = "```yaml\nversion: \"0.1\"\nmeta:\n  slug: \"fenced\"\n  title: \"Fenced\"\ncard:\n  kind: \"single\"\n  language: \"rust\"\n  code: |\n    fn main() {}\n```\n";
    let r_fence = validate_source(fenced, &mut engine);
    assert!(!r_fence.ok);
    assert!(
      r_fence
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::IrSyntaxHygiene && d.fixable && d.line == Some(1))
    );

    // Red 2: Leading Tab indentation in YAML mapping.
    let tabbed = "version: \"0.1\"\nmeta:\n\tslug: \"tabbed\"\n  title: \"Tabbed\"\ncard:\n  kind: \"single\"\n  language: \"rust\"\n  code: |\n    fn main() {}\n";
    let r_tab = validate_source(tabbed, &mut engine);
    assert!(!r_tab.ok);
    assert!(
      r_tab
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::IrSyntaxHygiene && d.fixable && d.line == Some(3))
    );

    // Red 3: Unquoted numeric `version: 0.1`.
    let unquoted = "version: 0.1\nmeta:\n  slug: \"ver\"\n  title: \"Unquoted Version\"\ncard:\n  kind: \"single\"\n  language: \"rust\"\n  code: |\n    fn main() {}\n";
    let r_ver = validate_source(unquoted, &mut engine);
    assert!(
      !r_ver.is_strict_ok(),
      "unquoted version: 0.1 must fail strict check"
    );
    assert!(
      r_ver
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::IrSyntaxHygiene
          && d.path.as_deref() == Some("version")
          && d.fixable),
      "expected fixable IR_SYNTAX_HYGIENE on version, got: {:?}",
      r_ver.diagnostics
    );

    // Green: Tabs INSIDE a YAML `code: |` block scalar (e.g. Makefile) must NOT trigger Tab hygiene error.
    let makefile_card = "version: \"0.1\"\nmeta:\n  slug: \"make-tabs\"\n  title: \"Makefile Tabs\"\ncard:\n  kind: \"single\"\n  language: \"makefile\"\n  code: |\n    build:\n    \tcargo build --release\n";
    let r_make = validate_source(makefile_card, &mut engine);
    assert!(
      r_make.is_strict_ok(),
      "tabs inside code block scalar must not trigger IR_SYNTAX_HYGIENE: {:?}",
      r_make.diagnostics
    );
  }

  #[test]
  fn red_green_ambiguous_anchor_blocks_strict_until_disambiguated() {
    let mut engine = TextEngine::with_default_fonts();

    // Red 1: Ambiguous `match` without explicit `occurrence`.
    let amb_match = r#"version: "0.1"
meta:
  slug: "amb-match"
  title: "Ambiguous Match"
card:
  kind: "single"
  language: "rust"
  line_start: 10
  code: |
    fn check(x: i32) -> i32 {
      if x < 0 { return -1; }
      if x == 0 { return 0; }
      return x * 2;
    }
  focus:
    items:
      - target: { match: "return" }
        tone: "accent"
"#;
    let r_red = validate_source(amb_match, &mut engine);
    assert!(
      !r_red.is_strict_ok(),
      "ambiguous match anchor must fail --strict"
    );
    let diag = r_red
      .diagnostics
      .iter()
      .find(|d| d.code == DiagnosticCode::AmbiguousAnchor)
      .expect("AMBIGUOUS_ANCHOR diagnostic");
    assert!(
      diag.message.contains("L11") && diag.message.contains("L12") && diag.message.contains("L13"),
      "expected all matched lines listed: {}",
      diag.message
    );

    // Green 1a: Explicit `occurrence: 1` clears AMBIGUOUS_ANCHOR and survives YAML round-trip.
    let explicit_occ = amb_match.replace(
      r#"{ match: "return" }"#,
      r#"{ match: "return", occurrence: 1 }"#,
    );
    let parsed_explicit = Document::parse_with_diagnostics(&explicit_occ).expect("parse explicit");
    let roundtripped = parsed_explicit.to_yaml().expect("serialize");
    assert!(
      roundtripped.contains("occurrence: 1"),
      "explicit occurrence: 1 must survive YAML serialization round-trip:\n{roundtripped}"
    );
    assert!(
      validate_source(&roundtripped, &mut engine).is_strict_ok(),
      "explicit occurrence must pass strictly"
    );

    // Green 1b: Unique longer substring also clears AMBIGUOUS_ANCHOR.
    let unique_sub = amb_match.replace(r#"{ match: "return" }"#, r#"{ match: "return x * 2;" }"#);
    assert!(
      validate_source(&unique_sub, &mut engine).is_strict_ok(),
      "unique substring must pass strictly"
    );

    // Red 2 -> Green 2: Ambiguous `range` start_match/end_match.
    let amb_range = r#"version: "0.1"
meta:
  slug: "amb-range"
  title: "Ambiguous Range"
card:
  kind: "single"
  language: "rust"
  code: |
    let a = {
      1
    };
    let b = {
      2
    };
  focus:
    items:
      - target:
          range:
            start_match: "let a = {"
            end_match: "};"
        tone: "accent"
"#;
    let r_range_red = validate_source(amb_range, &mut engine);
    assert!(
      r_range_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::AmbiguousAnchor && d.message.contains("end_occurrence")),
      "ambiguous end_match must emit AMBIGUOUS_ANCHOR: {:?}",
      r_range_red.diagnostics
    );

    let fixed_range = amb_range.replace(
      "end_match: \"};\"",
      "end_match: \"};\"\n            end_occurrence: 1",
    );
    assert!(
      validate_source(&fixed_range, &mut engine).is_strict_ok(),
      "explicit end_occurrence must pass strictly"
    );
  }

  #[test]
  fn red_green_placeholder_content_and_allow_placeholders_opt_out() {
    let mut engine = TextEngine::with_default_fonts();

    // Red 1: Comment ellipsis truncation `// ...` and `<YOUR_API_KEY>`.
    let with_stub = r#"version: "0.1"
meta:
  slug: "stub-card"
  title: "Auth Setup"
card:
  kind: "single"
  language: "rust"
  code: |
    fn connect() {
      let key = "<YOUR_API_KEY>";
      // ... rest of implementation
      println!("{key}");
    }
"#;
    let r_red = validate_source(with_stub, &mut engine);
    assert!(!r_red.is_strict_ok());
    assert!(
      r_red
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::PlaceholderContent),
      "expected PLACEHOLDER_CONTENT, got: {:?}",
      r_red.diagnostics
    );

    // Green 1a: Explicit `meta.allow_placeholders: true` opts out cleanly.
    let allowed = with_stub.replace(
      "  title: \"Auth Setup\"",
      "  title: \"Auth Setup\"\n  allow_placeholders: true",
    );
    assert!(
      validate_source(&allowed, &mut engine).is_strict_ok(),
      "meta.allow_placeholders: true must suppress PLACEHOLDER_CONTENT"
    );

    // Green 1b: Replacing stub with real code (including JS spread `...items` & Rust `1..=5`!) passes strictly.
    let real_js = r#"version: "0.1"
meta:
  slug: "real-spread"
  title: "Array Spread"
card:
  kind: "single"
  language: "js"
  code: |
    function merge(a, b) {
      return [...a, ...b];
    }
"#;
    assert!(
      validate_source(real_js, &mut engine).is_strict_ok(),
      "legitimate JS spread `...a` must never trigger PLACEHOLDER_CONTENT"
    );
  }

  #[test]
  fn red_green_dead_field_on_cover_redundant_step_and_safe_slug() {
    let mut engine = TextEngine::with_default_fonts();

    // Red 1: Unsafe `meta.slug` with path traversal / template braces.
    let bad_slug = r#"version: "0.1"
meta:
  slug: "../bad/{{slug}}"
  title: "Bad Slug"
card:
  kind: "single"
  language: "rust"
  code: |
    fn main() {}
"#;
    let r_slug = validate_source(bad_slug, &mut engine);
    assert!(!r_slug.ok);
    assert!(
      r_slug
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::IrSchemaError && d.path.as_deref() == Some("meta.slug"))
    );

    // Red 2: `cover` step carrying ignored `code` and `focus` (`DEAD_FIELD`, fixable!).
    let dead_cover = r#"version: "0.1"
meta:
  slug: "cover-dead"
  title: "Cover Deck"
canvas:
  preset: "social-3x4"
card:
  kind: "sequence"
  language: "rust"
  steps:
    - id: "cover"
      duration_ms: 2000
      cover:
        title: "Rust Concurrency"
      code: |
        fn ignored() {}
      focus:
        items:
          - target: { match: "fn ignored()" }
    - id: "code_1"
      duration_ms: 2400
      code: |
        fn real_code() {
          println!("ok");
        }
"#;
    let mut doc = Document::parse_with_diagnostics(dead_cover).expect("parse");
    let r_dead = validate_document(&doc, &mut engine);
    assert!(
      r_dead
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::DeadField && d.fixable),
      "cover step with code/focus must emit fixable DEAD_FIELD: {:?}",
      r_dead.diagnostics
    );
    let fixed = fix_document(&mut doc, &mut engine);
    assert!(
      fixed
        .actions
        .iter()
        .any(|a| a.code == DiagnosticCode::DeadField),
      "fix_document must strip DEAD_FIELD"
    );
    assert!(
      fixed.report.is_strict_ok(),
      "after fix_document cover deck must pass strictly: {:?}",
      fixed.report.diagnostics
    );

    // Red 3 -> Green 3: Identical consecutive steps (`REDUNDANT_STEP`).
    let redundant_seq = r#"version: "0.1"
meta:
  slug: "dup-steps"
  title: "Redundant Steps"
card:
  kind: "sequence"
  language: "rust"
  steps:
    - id: "s1"
      title: "Same"
      code: |
        let x = 1;
    - id: "s2"
      title: "Same"
"#;
    let r_dup = validate_source(redundant_seq, &mut engine);
    assert!(
      r_dup
        .diagnostics
        .iter()
        .any(|d| d.code == DiagnosticCode::RedundantStep),
      "identical consecutive steps must emit REDUNDANT_STEP: {:?}",
      r_dup.diagnostics
    );
    let distinct_seq = redundant_seq.replace(
      "    - id: \"s2\"\n      title: \"Same\"",
      "    - id: \"s2\"\n      title: \"Step 2\"",
    );
    assert!(validate_source(&distinct_seq, &mut engine).is_strict_ok());
  }

  #[test]
  fn red_green_svg_render_invariants_and_source_hygiene_fix() {
    let mut engine = TextEngine::with_default_fonts();

    // Red: broken SVGs with `<foreignObject>`, `NaN`, duplicate `id`, invalid `viewBox`.
    let bad_svg = r#"<svg viewBox="0 0 NaN 100"><foreignObject/><g id="dup"/><g id="dup"/><rect x="inf" y="0"/></svg>"#;
    let inv = audit_svg_invariants(bad_svg, "test");
    assert!(
      inv.len() >= 4,
      "expected >= 4 invariant errors, got: {inv:?}"
    );
    assert!(
      inv
        .iter()
        .all(|d| d.code == DiagnosticCode::RenderInvariantViolation)
    );

    // Green: real SVG with JS `NaN`/`Infinity` inside text content (not geometric attributes!) passes cleanly.
    let js_nan_card = r#"version: "0.1"
meta:
  slug: "js-nan"
  title: "Number Checks"
card:
  kind: "single"
  language: "js"
  code: |
    const ok = Number.isNaN(NaN) && !Number.isFinite(Infinity);
"#;
    let rep = validate_source_with_options(js_nan_card, &mut engine, true);
    assert!(
      rep.is_strict_ok(),
      "JS code displaying NaN/Infinity text must pass --verify-render cleanly: {:?}",
      rep.diagnostics
    );

    // Red -> Green: `fix_source_hygiene` repairs stray Markdown fences, YAML Tabs, and unquoted `version: 0.1`.
    let messy = "```yaml\nversion: 0.1\nmeta:\n\tslug: \"fixed-doc\"\n  title: \"Fixed\"\ncard:\n  kind: \"single\"\n  language: \"makefile\"\n  code: |\n    build:\n    \tcargo test\n```\n";
    let r_before = validate_source(messy, &mut engine);
    assert!(!r_before.ok);
    let (cleaned, actions) = fix_source_hygiene(messy);
    assert!(
      actions.len() >= 3,
      "expected fence/tab/version fixes, got: {actions:?}"
    );
    assert!(
      cleaned.contains("    \tcargo test"),
      "tabs inside code block scalar must be preserved:\n{cleaned}"
    );
    let r_after = validate_source_with_options(&cleaned, &mut engine, true);
    assert!(
      r_after.is_strict_ok(),
      "hygiene-fixed IR must pass strict + verify-render: {:?}",
      r_after.diagnostics
    );
  }

  #[test]
  fn red_green_step_narration_enforces_forbidden_terms_and_placeholder_checks() {
    let mut engine = TextEngine::with_default_fonts();
    let bad_narration = r#"version: "0.1"
meta:
  slug: "narration-lint"
  title: "Narration Lint"
  forbidden:
    - "SECRET_TOKEN"
card:
  kind: "sequence"
  language: "rust"
  steps:
    - id: "s1"
      title: "Step 1"
      narration: "Never expose SECRET_TOKEN in logs."
      code: |
        let a = 1;
    - id: "s2"
      title: "Step 2"
      narration: "Explain <YOUR_TOPIC> next."
      code: |
        let a = 2;
"#;
    let r_bad = validate_source(bad_narration, &mut engine);
    assert!(r_bad.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::ForbiddenTerm
        && d.path.as_deref() == Some("card.steps[0].narration")
    }));
    assert!(r_bad.diagnostics.iter().any(|d| {
      d.code == DiagnosticCode::PlaceholderContent
        && d.path.as_deref() == Some("card.steps[1].narration")
    }));

    let clean = bad_narration
      .replace("Never expose SECRET_TOKEN", "Never expose credentials")
      .replace("<YOUR_TOPIC>", "error handling");
    let r_clean = validate_source_with_options(&clean, &mut engine, true);
    assert!(
      r_clean.is_strict_ok(),
      "clean narration doc must pass strictly: {:?}",
      r_clean.diagnostics
    );
  }
}
