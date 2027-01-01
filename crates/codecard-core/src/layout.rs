//! Adaptive readability layout engine for `single`, `split`, `diff`, and `sequence`
//! code cards: canvas sizing, readable font scaling, long-line wrapping, explicit &
//! `context_lines` auto-folding, single/multi/disjoint `focus` emphasis (`spotlight`/
//! `band`/`box`/`popout`), collision-free annotations, and terminal dock layout.

use std::collections::{BTreeMap, BTreeSet};

use crate::anchor::{prettify_badge, resolve_anchor};
use crate::diff::{DiffLineKind, DiffRow, compute_diff, parse_unified_patch};
use crate::highlight::{FontStyle, HighlightedLine, StyledSpan, highlight_ansi, highlight_code};
use crate::ir::{
  Anchor, Annotation, AnnotationPlacement, CanvasPreset, Card, ChromeStyle, CodePane, CoverSpec,
  DiffCard, DiffMark, DiffMarkKind, DiffView, Document, FocusMode, FocusSpec, FoldRange, Overrides,
  SingleCard, SplitCard, SplitLayout, TerminalDock, ThemeConfig, Tone, ValueLens, VisualPanel,
  VisualWidget, WrapMode,
};
use crate::text::{FontRole, MissingGlyphHit, ShapedLine, ShapedRun, TextEngine, TextRenderMode};
use crate::theme::{BackdropError, ResolvedBackdrop, ResolvedTheme, ThemeError};
use crate::visual::{
  VisualDockSide, VisualPanelLayout, choose_visual_placement, layout_visual_panel,
  right_dock_width, shift_visual_layout_y,
};

/// Axis-aligned rectangle in logical SVG pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
  pub x: f32,
  pub y: f32,
  pub w: f32,
  pub h: f32,
}

impl Rect {
  #[must_use]
  pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
    Self { x, y, w, h }
  }

  #[must_use]
  pub fn right(self) -> f32 {
    self.x + self.w
  }

  #[must_use]
  pub fn bottom(self) -> f32 {
    self.y + self.h
  }

  /// Returns `true` when two rectangles overlap with strictly positive area.
  #[must_use]
  pub fn intersects(self, other: Self) -> bool {
    let eps = 0.5;
    self.x + eps < other.right()
      && other.x + eps < self.right()
      && self.y + eps < other.bottom()
      && other.y + eps < self.bottom()
  }
}

/// Recorded line overflow event consumed by `lint` (`LINE_OVERFLOW`).
#[derive(Debug, Clone, PartialEq)]
pub struct OverflowHit {
  pub path: String,
  pub display_line: u32,
  pub overflow_px: f32,
}

/// Recorded missing glyph or unsupported emoji event consumed by `lint` (`MISSING_GLYPH`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineMissingGlyph {
  pub path: String,
  pub display_line: Option<u32>,
  pub hit: MissingGlyphHit,
}

/// Recorded anchor resolution error consumed by `lint` (`ANCHOR_NOT_FOUND`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorDiagnostic {
  pub path: String,
  pub message: String,
  pub suggestion: Option<String>,
}

/// Recorded geometric collision between callouts or between a callout and code text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollisionHit {
  pub path: String,
  pub label_a: String,
  pub label_b: String,
}

/// Metrics accumulated during deterministic layout for `lint` and CLI summaries.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutMetrics {
  pub visible_code_lines: usize,
  pub max_overflow_px: f32,
  pub overflow_lines: Vec<OverflowHit>,
  pub missing_glyphs: Vec<LineMissingGlyph>,
  pub anchor_errors: Vec<AnchorDiagnostic>,
  pub anchor_warnings: Vec<AnchorDiagnostic>,
  pub annotation_collisions: Vec<CollisionHit>,
  pub has_focus: bool,
  pub effective_dim_opacity: Option<f32>,
  pub focus_tones: Vec<Tone>,
}

/// One compact complexity or category pill rendered in the card header (`meta.badges`).
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderBadgeLayout {
  pub text: String,
  pub tone: Tone,
  pub rect: Rect,
  pub text_x: f32,
  pub text_y: f32,
  pub runs: Vec<ShapedRun>,
}

/// Outer or embedded title + subtitle block rendered cleanly for the card.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderBlockLayout {
  pub rect: Rect,
  pub embedded: bool,
  pub title_x: f32,
  pub title_lines: Vec<(f32, Vec<ShapedRun>)>,
  pub subtitle_lines: Vec<(f32, Vec<ShapedRun>)>,
  pub badges: Vec<HeaderBadgeLayout>,
}

/// Collision-free slide/step progress capsule (e.g., `02 / 06`) for `sequence` cards.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressBadgeLayout {
  pub text: String,
  pub rect: Rect,
  pub text_x: f32,
  pub text_y: f32,
  pub runs: Vec<ShapedRun>,
  pub tone: Tone,
  /// `true` when rendered inside `<g clip-path="url(#card-clip)">`, `false` in the outer header.
  pub in_card: bool,
}

/// One laid-out topic tag pill on a [`CoverLayout`].
#[derive(Debug, Clone, PartialEq)]
pub struct CoverTagLayout {
  pub rect: Rect,
  pub text_x: f32,
  pub text_y: f32,
  pub runs: Vec<ShapedRun>,
}

/// Typographic cover slide layout replacing the code pane on a cover [`SequenceStep`].
#[derive(Debug, Clone, PartialEq)]
pub struct CoverLayout {
  pub tone: Tone,
  pub accent_bar_rect: Rect,
  pub eyebrow_rect: Option<Rect>,
  pub eyebrow_x: f32,
  pub eyebrow_y: f32,
  pub eyebrow_runs: Vec<ShapedRun>,
  pub title_x: f32,
  pub title_lines: Vec<(f32, Vec<ShapedRun>)>,
  pub divider_rect: Rect,
  pub subtitle_x: f32,
  pub subtitle_lines: Vec<(f32, Vec<ShapedRun>)>,
  pub tags: Vec<CoverTagLayout>,
}

/// One IDE file tab inside a multi-file `ChromeStyle::Tabs` (or multi-filename sequence) bar.
#[derive(Debug, Clone, PartialEq)]
pub struct ChromeTabLayout {
  pub label: String,
  pub active: bool,
  pub rect: Rect,
  pub text_x: f32,
  pub text_y: f32,
  pub runs: Vec<ShapedRun>,
}

/// Window chrome bar layout (macOS traffic lights / tabs / minimal / terminal / none).
#[derive(Debug, Clone, PartialEq)]
pub struct ChromeLayout {
  pub style: ChromeStyle,
  pub rect: Rect,
  pub filename: Option<String>,
  pub filename_runs: Vec<ShapedRun>,
  pub filename_x: f32,
  pub filename_y: f32,
  pub tabs: Vec<ChromeTabLayout>,
  pub language_badge: Option<String>,
  pub language_runs: Vec<ShapedRun>,
  pub language_rect: Option<Rect>,
  pub language_y: f32,
}

/// One visual code row inside a pane (may be a wrapped continuation of a logical source line).
#[derive(Debug, Clone, PartialEq)]
pub struct CodeRowLayout {
  pub source_line_idx: usize,
  pub display_line_no: Option<u32>,
  pub old_line_no: Option<u32>,
  pub is_continuation: bool,
  pub y: f32,
  pub height: f32,
  pub baseline_y: f32,
  pub diff_kind: Option<DiffLineKind>,
  pub word_highlights: Vec<(f32, f32)>,
  pub focus_group_idx: Option<usize>,
  pub opacity: f32,
  pub runs: Vec<ShapedRun>,
  pub measured_width: f32,
  pub overflow_px: f32,
}

/// Collapsed code band (`··· K lines hidden ···`).
#[derive(Debug, Clone, PartialEq)]
pub struct FoldRowLayout {
  pub y: f32,
  pub height: f32,
  pub baseline_y: f32,
  pub hidden_count: usize,
  pub label: String,
  pub runs: Vec<ShapedRun>,
  pub text_x: f32,
}

/// Inline callout banner placed neatly below a focused block or annotated token.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineCalloutRowLayout {
  pub key: String,
  pub is_annotation: bool,
  pub tone: Tone,
  pub badge: Option<String>,
  pub anchor_x: f32,
  pub anchor_w: f32,
  pub anchor_row_y: f32,
  pub anchor_row_h: f32,
  pub pill_rect: Rect,
  pub text_x: f32,
  pub text_y: f32,
  pub line_height: f32,
  pub text_lines: Vec<ShapedLine>,
  pub badge_rect: Option<Rect>,
  pub badge_runs: Vec<ShapedRun>,
  pub badge_y: f32,
}

/// Floating right-margin callout box with orthogonal connector line.
#[derive(Debug, Clone, PartialEq)]
pub struct SideCalloutLayout {
  pub key: String,
  pub is_annotation: bool,
  pub tone: Tone,
  pub badge: Option<String>,
  pub anchor_x: f32,
  pub anchor_y: f32,
  pub anchor_w: f32,
  pub code_end_x: f32,
  pub box_rect: Rect,
  pub text_x: f32,
  pub text_y: f32,
  pub line_height: f32,
  pub text_lines: Vec<ShapedLine>,
  pub badge_rect: Option<Rect>,
  pub badge_runs: Vec<ShapedRun>,
  pub badge_y: f32,
}

/// One row item inside a pane's vertical flow.
#[derive(Debug, Clone, PartialEq)]
pub enum PaneRow {
  Code(CodeRowLayout),
  Fold(FoldRowLayout),
  InlineCallout(InlineCalloutRowLayout),
}

/// Contiguous emphasized band/box/popout region for one [`FocusItem`].
#[derive(Debug, Clone, PartialEq)]
pub struct FocusGroupLayout {
  pub item_index: usize,
  pub mode: FocusMode,
  pub tone: Tone,
  pub badge: Option<String>,
  pub rect: Rect,
  pub popout_scale: f32,
  pub badge_rect: Option<Rect>,
  pub badge_runs: Vec<ShapedRun>,
  pub badge_y: f32,
}

/// Optional pane header strip (used by `split` left/right comparison headers).
#[derive(Debug, Clone, PartialEq)]
pub struct PaneHeaderLayout {
  pub rect: Rect,
  pub label: String,
  pub tone: Tone,
  pub runs: Vec<ShapedRun>,
  pub text_x: f32,
  pub text_y: f32,
  pub filename: Option<String>,
  pub filename_runs: Vec<ShapedRun>,
  pub filename_x: f32,
}

/// Laid-out execution-trace value capsule (`Live Value Lens`) placed at line end or
/// cleanly below a long code line.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueLensLayout {
  pub source_line_idx: usize,
  pub text: String,
  pub tone: Tone,
  pub changed: bool,
  pub inline: bool,
  pub rect: Rect,
  pub text_x: f32,
  pub text_y: f32,
  pub runs: Vec<ShapedRun>,
  /// Optional subtle horizontal connector tick `(x1, y, x2)` for inline line-end lenses.
  pub connector: Option<(f32, f32, f32)>,
}

/// One laid-out code pane (1 for `single`/`diff`/`sequence`, 2 for `split`).
#[derive(Debug, Clone, PartialEq)]
pub struct PaneLayout {
  pub path_prefix: String,
  pub rect: Rect,
  pub header: Option<PaneHeaderLayout>,
  pub gutter_x: f32,
  pub gutter_width: f32,
  pub show_line_numbers: bool,
  pub is_diff_pane: bool,
  pub code_x: f32,
  pub code_max_width: f32,
  pub font_size: f32,
  pub line_height: f32,
  pub rows: Vec<PaneRow>,
  pub focus_groups: Vec<FocusGroupLayout>,
  pub side_callouts: Vec<SideCalloutLayout>,
  pub value_lenses: Vec<ValueLensLayout>,
  /// Resolved 0-based source line index for the debugger-style `▶` execution cursor.
  pub cursor_line: Option<usize>,
}

/// Laid-out bottom terminal output dock.
#[derive(Debug, Clone, PartialEq)]
pub struct TerminalLayout {
  pub rect: Rect,
  pub font_size: f32,
  pub line_height: f32,
  pub command_y: Option<f32>,
  pub command_x: f32,
  pub command_runs: Vec<ShapedRun>,
  pub exit_code: Option<i32>,
  pub exit_badge_rect: Option<Rect>,
  pub exit_badge_runs: Vec<ShapedRun>,
  pub exit_badge_y: f32,
  pub output_lines: Vec<(f32, Vec<ShapedRun>)>,
  pub output_x: f32,
}

/// Optional subtle bottom caption below the card frame.
#[derive(Debug, Clone, PartialEq)]
pub struct CaptionLayout {
  pub x: f32,
  pub y: f32,
  pub runs: Vec<ShapedRun>,
}

/// Complete, pixel-exact layout ready for zero-`<foreignObject>` SVG/PNG/PDF rendering
/// and deterministic quality linting.
#[derive(Debug, Clone, PartialEq)]
pub struct CardLayout {
  pub canvas_width: f32,
  pub canvas_height: f32,
  pub transparent: bool,
  pub backdrop: Option<ResolvedBackdrop>,
  pub theme: ResolvedTheme,
  pub theme_config: ThemeConfig,
  /// Resolved primary code font family (e.g. `"Monaco"` or `"JetBrains Mono"`).
  pub code_font_family: String,
  /// CSS `font-family` fallback stack for `BrowserClean` SVG output.
  pub code_font_css: String,
  pub effective_font_size: f32,
  pub min_font_size: f32,
  pub header: Option<HeaderBlockLayout>,
  pub progress_badge: Option<ProgressBadgeLayout>,
  pub cover: Option<CoverLayout>,
  pub card_rect: Rect,
  pub chrome: ChromeLayout,
  pub split_layout: Option<SplitLayout>,
  pub panes: Vec<PaneLayout>,
  /// Optional declarative pure-vector algorithm data-structure panel.
  pub visual: Option<VisualPanelLayout>,
  pub terminal: Option<TerminalLayout>,
  pub caption: Option<CaptionLayout>,
  pub watermark: Option<CaptionLayout>,
  pub metrics: LayoutMetrics,
}

/// Errors that prevent constructing a layout (e.g., invalid theme token or backdrop override).
#[derive(Debug, thiserror::Error)]
pub enum LayoutError {
  #[error(transparent)]
  Theme(#[from] ThemeError),
  #[error(transparent)]
  Backdrop(#[from] BackdropError),
  #[error("sequence step index {index} out of bounds (len {len})")]
  StepOutOfBounds { index: usize, len: usize },
}

/// Optional cross-step layout constraints used by multi-step storyboards (`sequence`)
/// to keep font size, canvas dimensions, gutter alignment, and card top edge locked
/// across consecutive steps without jarring jumps.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StepLayoutOverrides {
  /// Force an exact code font size (skipping per-step adaptive font shrinking).
  pub font_size: Option<f32>,
  /// Force an exact logical canvas width (useful for unifying `auto` preset width across steps).
  pub canvas_width: Option<f32>,
  /// Reserve gutter width for at least this many line-number digits.
  pub min_gutter_digits: Option<usize>,
  /// Reserve diff sign gutter (`+`/`-`) even on steps without explicit `diff` marks.
  pub reserve_diff_gutter: bool,
  /// Reserve left execution-cursor gutter (`▶`) across all sequence steps so `code_x` never shifts.
  pub reserve_cursor_gutter: bool,
  /// Lock the visual dock side (`Bottom` / `Right`) across all sequence steps.
  pub visual_side: Option<VisualDockSide>,
  /// Enforce a minimum visual dock height across sequence steps for zero-jitter transitions.
  pub visual_min_height: Option<f32>,
  /// Skip per-step vertical centering so a storyboard can apply one uniform top alignment.
  pub skip_vertical_center: bool,
}

impl CardLayout {
  /// Returns the effective SVG `font-family` string for code gutters, diff signs, and
  /// terminal chrome matching `text_mode` (`BrowserClean` CSS stack vs exact `UsvgExact` name).
  #[must_use]
  pub fn gutter_font_family(&self, text_mode: TextRenderMode) -> &str {
    match text_mode {
      TextRenderMode::BrowserClean => &self.code_font_css,
      TextRenderMode::UsvgExact => &self.code_font_family,
    }
  }

  /// Returns the natural vertical span (content bottom + canvas padding) of this layout
  /// before any extra fixed-height centering margin is added.
  #[must_use]
  pub fn natural_height(&self, canvas_padding: f32) -> f32 {
    let bottom = self
      .caption
      .as_ref()
      .map_or(self.card_rect.bottom(), |c| c.y + 12.0)
      .max(
        self
          .watermark
          .as_ref()
          .map_or(self.card_rect.bottom(), |w| w.y + 12.0),
      );
    bottom + canvas_padding
  }
}

/// Computes the deterministic layout for a static document (`single`, `split`, `diff`)
/// or step `0` of a `sequence` document.
pub fn layout_document(
  doc: &Document,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
) -> Result<CardLayout, LayoutError> {
  layout_document_step(doc, 0, text_engine, mode)
}

/// Computes the deterministic layout for a specific `step_index` of a `sequence` document
/// (or ignores `step_index` for static cards).
pub fn layout_document_step(
  doc: &Document,
  step_index: usize,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
) -> Result<CardLayout, LayoutError> {
  layout_document_step_with_overrides(
    doc,
    step_index,
    StepLayoutOverrides::default(),
    text_engine,
    mode,
  )
}

/// Computes the deterministic layout for a specific `step_index` while applying optional
/// cross-step storyboard alignment constraints ([`StepLayoutOverrides`]).
pub fn layout_document_step_with_overrides(
  doc: &Document,
  step_index: usize,
  overrides: StepLayoutOverrides,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
) -> Result<CardLayout, LayoutError> {
  let theme = ResolvedTheme::resolve(&doc.theme)?;
  let backdrop = doc
    .canvas
    .backdrop
    .as_ref()
    .map(ResolvedBackdrop::resolve)
    .transpose()?;
  let min_font = doc.canvas.effective_min_font_size();
  let is_split_horizontal = matches!(
    &doc.card,
    Card::Split(split) if split.layout == SplitLayout::Horizontal
  );

  // Determine target canvas dimensions.
  let (preset_w, preset_h) = doc.canvas.preset.default_dimensions();
  let fixed_w = overrides
    .canvas_width
    .or_else(|| doc.canvas.width.or(preset_w).map(|v| v as f32));
  let fixed_h = doc.canvas.height.or(preset_h).map(|v| v as f32);

  // Pick starting font size.
  let initial_font = overrides
    .font_size
    .or(doc.canvas.font_size)
    .unwrap_or_else(|| {
      let base = default_start_font_size(doc.canvas.preset);
      if is_split_horizontal {
        (base * 0.85).max(min_font)
      } else {
        base
      }
    });

  // For adaptive sizing (when neither caller nor IR hardcodes font size), step down
  // smoothly until the card fits within a fixed height or non-wrapping width budget.
  let mut font_size = initial_font;
  let mut best_layout = build_layout_pass(
    doc,
    step_index,
    &theme,
    backdrop.as_ref(),
    font_size,
    fixed_w,
    fixed_h,
    overrides,
    text_engine,
    mode,
  )?;

  if overrides.font_size.is_none() && doc.canvas.font_size.is_none() {
    let floor = (min_font - 4.0).clamp(10.0, initial_font);
    let pad = doc.canvas.padding as f32;
    while font_size > floor + 0.01 {
      let height_overflow = fixed_h.is_some_and(|h| {
        let bottom = best_layout
          .caption
          .as_ref()
          .map_or(best_layout.card_rect.bottom(), |c| c.y + 18.0)
          .max(
            best_layout
              .watermark
              .as_ref()
              .map_or(best_layout.card_rect.bottom(), |w| w.y + 18.0),
          );
        bottom + pad > h + 0.5
      });
      let width_overflow =
        doc.canvas.wrap == WrapMode::None && best_layout.metrics.max_overflow_px > 0.5;

      if !height_overflow && !width_overflow {
        break;
      }

      font_size = (font_size - 0.5).max(floor);
      best_layout = build_layout_pass(
        doc,
        step_index,
        &theme,
        backdrop.as_ref(),
        font_size,
        fixed_w,
        fixed_h,
        overrides,
        text_engine,
        mode,
      )?;
    }
  }

  Ok(best_layout)
}

const fn default_start_font_size(preset: CanvasPreset) -> f32 {
  match preset {
    CanvasPreset::Auto => 16.0,
    CanvasPreset::Ppt16x9 => 21.0,
    CanvasPreset::PptHalf => 17.0,
    CanvasPreset::Video16x9 => 25.0,
    CanvasPreset::Video9x16 => 23.0,
    CanvasPreset::Social3x4 => 23.0,
    CanvasPreset::Square => 20.0,
    CanvasPreset::A4Print => 13.0,
  }
}

/// Internal intermediate descriptor unifying `SingleCard`, `CodePane`, `DiffCard`, and `SequenceStep`.
struct PaneInput<'a> {
  path_prefix: String,
  scope_prefix: Option<String>,
  label: Option<String>,
  tone: Option<Tone>,
  filename: Option<String>,
  line_start: u32,
  lines: Vec<HighlightedLine>,
  diff_rows: Option<Vec<DiffRow>>,
  cursor: Option<&'a Anchor>,
  focus: Option<&'a FocusSpec>,
  diff_marks: &'a [DiffMark],
  folds: &'a [FoldRange],
  annotations: &'a [Annotation],
  values: &'a [ValueLens],
}

#[allow(clippy::too_many_arguments)]
fn build_layout_pass(
  doc: &Document,
  step_index: usize,
  theme: &ResolvedTheme,
  backdrop: Option<&ResolvedBackdrop>,
  font_size: f32,
  fixed_w: Option<f32>,
  fixed_h: Option<f32>,
  step_overrides: StepLayoutOverrides,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
) -> Result<CardLayout, LayoutError> {
  let pad = doc.canvas.padding as f32;
  let tab_size = doc.canvas.tab_size;
  let custom_font = doc.theme.font_family.as_deref();
  if let Some(requested) = text_engine
    .requested_code_family(custom_font)
    .map(str::to_owned)
  {
    text_engine.ensure_family_loaded(&requested);
  }
  let code_font_family = text_engine.primary_family(FontRole::Code, custom_font);
  let code_font_css = text_engine.css_font_stack(FontRole::Code, custom_font);
  let mut metrics = LayoutMetrics::default();
  for badge in &doc.meta.badges {
    metrics.focus_tones.push(badge.tone);
  }
  let step_visual: Option<&VisualPanel> = match &doc.card {
    Card::Single(c) => c.visual.as_ref(),
    Card::Sequence(seq) => seq.steps.get(step_index).and_then(|s| s.visual.as_ref()),
    Card::Split(_) | Card::Diff(_) => None,
  };
  if let Some(panel) = step_visual {
    record_visual_tones(panel, &mut metrics.focus_tones);
  }

  // Optional progress badge label for multi-step sequence cards (`01 / 06`).
  let progress_label = match &doc.card {
    Card::Sequence(seq) if seq.progress_badge && !seq.steps.is_empty() => {
      let total = seq.steps.len();
      let width = if total >= 100 { 3 } else { 2 };
      let current = (step_index + 1).min(total);
      Some(format!("{current:0width$} / {total:0width$}"))
    }
    _ => None,
  };

  // Dedicated typographic cover step layout when `step.cover` is set on a sequence step.
  if let Card::Sequence(seq) = &doc.card {
    if step_index >= seq.steps.len() {
      return Err(LayoutError::StepOutOfBounds {
        index: step_index,
        len: seq.steps.len(),
      });
    }
    if let Some(ref cover_spec) = seq.steps[step_index].cover {
      return build_cover_card_layout(
        doc,
        step_index,
        cover_spec,
        progress_label.as_deref(),
        theme,
        backdrop,
        font_size,
        fixed_w,
        fixed_h,
        step_overrides,
        code_font_family,
        code_font_css,
        text_engine,
        mode,
        metrics,
      );
    }
  }

  // Extract normalized pane inputs, header filename/language, and terminal dock.
  let (
    pane_inputs,
    split_layout,
    split_ratio,
    chrome_filename,
    chrome_lang,
    terminal_dock,
    step_subtitle,
  ) = extract_card_inputs(doc, step_index, theme, tab_size)?;

  // Compute canvas width: either fixed or content-driven for `auto`.
  let canvas_width = if let Some(w) = fixed_w {
    w
  } else {
    estimate_auto_canvas_width(&pane_inputs, doc, font_size, pad, custom_font, text_engine)
  };
  let card_w = (canvas_width - 2.0 * pad).max(280.0);
  let card_x = ((canvas_width - card_w) * 0.5).max(pad);

  // Measure optional progress badge pill up front so headers reserve clean collision-free room.
  let embed_header = doc.canvas.transparent || backdrop.is_some();
  let badge_metrics = progress_label.as_deref().map(|lbl| {
    measure_progress_badge(
      lbl,
      Tone::Accent,
      embed_header,
      font_size,
      theme,
      text_engine,
      mode,
      &mut metrics,
    )
  });
  let header_badge_reserve = badge_metrics
    .as_ref()
    .map_or(0.0, |(_, _, bw, _)| *bw + 16.0);

  // 1. Optional outer title + subtitle header (for opaque solid canvas) OR embedded inside card
  //    (when `transparent: true` or a gradient `backdrop` is active, guaranteeing WCAG-AA contrast).
  let mut cursor_y = pad;
  let outer_header = if !embed_header {
    let h = build_header_block(
      doc,
      step_subtitle.as_deref(),
      theme,
      card_x,
      card_w,
      cursor_y,
      font_size,
      false,
      header_badge_reserve,
      text_engine,
      mode,
      &mut metrics,
    );
    if let Some(ref hdr) = h {
      cursor_y = hdr.rect.bottom() + 14.0;
    }
    h
  } else {
    None
  };

  let card_top = cursor_y;

  // Collect IDE tabs when `chrome: "tabs"` OR automatically for multi-file `sequence` cards.
  let sequence_tab_names: Vec<String> = match &doc.card {
    Card::Sequence(seq) => {
      let unique = seq.unique_filenames();
      if doc.theme.chrome == ChromeStyle::Tabs || unique.len() >= 2 {
        unique
      } else {
        Vec::new()
      }
    }
    _ if doc.theme.chrome == ChromeStyle::Tabs => chrome_filename
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(|s| vec![s.to_string()])
      .unwrap_or_default(),
    _ => Vec::new(),
  };

  // 2. Card window chrome bar.
  let chrome = build_chrome_layout(
    doc.theme.chrome,
    chrome_filename.as_deref(),
    chrome_lang.as_deref(),
    &sequence_tab_names,
    theme,
    card_x,
    card_top,
    card_w,
    text_engine,
    mode,
  );
  let mut inner_y = chrome.rect.bottom();

  // 2b. Embedded card title banner when `transparent: true` or gradient `backdrop` is active.
  let embedded_header = if embed_header {
    let h = build_header_block(
      doc,
      step_subtitle.as_deref(),
      theme,
      card_x,
      card_w,
      inner_y,
      font_size,
      true,
      header_badge_reserve,
      text_engine,
      mode,
      &mut metrics,
    );
    if let Some(ref hdr) = h {
      inner_y = hdr.rect.bottom();
    }
    h
  } else {
    None
  };
  let header = outer_header.or(embedded_header);

  // 2c. Place optional progress badge collision-free in header, chrome, or reserved top strip.
  let progress_badge = badge_metrics.map(|(text, runs, bw, bh)| {
    if let Some(ref hdr) = header {
      let right_pad = if hdr.embedded { 20.0 } else { 0.0 };
      let bx = (hdr.rect.right() - right_pad - bw).max(hdr.title_x);
      let by = hdr.rect.y + ((hdr.rect.h - bh) * 0.5).max(0.0);
      finalize_progress_badge(text, runs, bx, by, bw, bh, Tone::Accent, hdr.embedded)
    } else if chrome.style != ChromeStyle::None && chrome.rect.h > 0.0 {
      let right_edge = chrome
        .language_rect
        .map_or(chrome.rect.right() - 14.0, |lr| lr.x - 8.0);
      let bx = (right_edge - bw).max(chrome.rect.x + 14.0);
      let by = chrome.rect.y + ((chrome.rect.h - bh) * 0.5).max(0.0);
      finalize_progress_badge(text, runs, bx, by, bw, bh, Tone::Accent, true)
    } else {
      let bx = (card_x + card_w - 16.0 - bw).max(card_x + 16.0);
      let by = inner_y + 10.0;
      inner_y += bh + 16.0;
      finalize_progress_badge(text, runs, bx, by, bw, bh, Tone::Accent, true)
    }
  });

  // 3. Lay out one or two panes (+ optional declarative data-structure visual dock).
  let visual_path_prefix = match &doc.card {
    Card::Sequence(_) => format!("card.steps[{step_index}].visual"),
    _ => "card.visual".to_string(),
  };
  let mut panes = Vec::with_capacity(pane_inputs.len());
  let mut visual_layout: Option<VisualPanelLayout> = None;

  match (split_layout, pane_inputs.len()) {
    (Some(SplitLayout::Horizontal), 2) => {
      let ratio = split_ratio.clamp(0.25, 0.75);
      let left_w = (card_w * ratio).round();
      let right_w = card_w - left_w;
      let left_pane = layout_pane(
        &pane_inputs[0],
        doc,
        theme,
        &doc.overrides,
        step_overrides,
        card_x,
        inner_y,
        left_w,
        font_size,
        text_engine,
        mode,
        &mut metrics,
      );
      let right_pane = layout_pane(
        &pane_inputs[1],
        doc,
        theme,
        &doc.overrides,
        step_overrides,
        card_x + left_w,
        inner_y,
        right_w,
        font_size,
        text_engine,
        mode,
        &mut metrics,
      );
      let max_h = left_pane.rect.h.max(right_pane.rect.h);
      let mut lp = left_pane;
      let mut rp = right_pane;
      lp.rect.h = max_h;
      rp.rect.h = max_h;
      inner_y += max_h;
      panes.push(lp);
      panes.push(rp);
    }
    _ => {
      if let (Some(vis_panel), Some(single_input)) = (step_visual, pane_inputs.first())
        && pane_inputs.len() == 1
      {
        let max_code_needed =
          estimate_pane_code_width_needed(single_input, doc, font_size, custom_font, text_engine);
        let dock_side = step_overrides
          .visual_side
          .unwrap_or_else(|| choose_visual_placement(vis_panel, card_w, fixed_h, max_code_needed));
        match dock_side {
          VisualDockSide::Right => {
            let right_w = right_dock_width(card_w);
            let left_w = card_w - right_w;
            let mut pane = layout_pane(
              single_input,
              doc,
              theme,
              &doc.overrides,
              step_overrides,
              card_x,
              inner_y,
              left_w,
              font_size,
              text_engine,
              mode,
              &mut metrics,
            );
            let mut vis = layout_visual_panel(
              vis_panel,
              &visual_path_prefix,
              VisualDockSide::Right,
              card_x + left_w,
              inner_y,
              right_w,
              font_size,
              custom_font,
              theme,
              text_engine,
              mode,
              &mut metrics,
            );
            let max_h = pane
              .rect
              .h
              .max(vis.rect.h)
              .max(step_overrides.visual_min_height.unwrap_or(0.0));
            pane.rect.h = max_h;
            vis.rect.h = max_h;
            inner_y += max_h;
            panes.push(pane);
            visual_layout = Some(vis);
          }
          VisualDockSide::Bottom => {
            let pane = layout_pane(
              single_input,
              doc,
              theme,
              &doc.overrides,
              step_overrides,
              card_x,
              inner_y,
              card_w,
              font_size,
              text_engine,
              mode,
              &mut metrics,
            );
            inner_y = pane.rect.bottom();
            panes.push(pane);

            let mut vis = layout_visual_panel(
              vis_panel,
              &visual_path_prefix,
              VisualDockSide::Bottom,
              card_x,
              inner_y,
              card_w,
              font_size,
              custom_font,
              theme,
              text_engine,
              mode,
              &mut metrics,
            );
            if let Some(min_h) = step_overrides.visual_min_height
              && vis.rect.h < min_h
            {
              vis.rect.h = min_h;
            }
            inner_y = vis.rect.bottom();
            visual_layout = Some(vis);
          }
        }
      } else {
        for input in &pane_inputs {
          let pane = layout_pane(
            input,
            doc,
            theme,
            &doc.overrides,
            step_overrides,
            card_x,
            inner_y,
            card_w,
            font_size,
            text_engine,
            mode,
            &mut metrics,
          );
          inner_y = pane.rect.bottom();
          panes.push(pane);
        }
      }
    }
  }

  // 4. Optional terminal output dock inside the bottom of the card frame.
  let terminal = terminal_dock.map(|dock| {
    let term = layout_terminal(
      dock,
      theme,
      card_x,
      inner_y,
      card_w,
      (font_size * 0.84).clamp(11.0, 20.0),
      tab_size,
      custom_font,
      doc.theme.ligatures,
      text_engine,
      mode,
      &mut metrics,
    );
    inner_y = term.rect.bottom();
    term
  });

  let card_rect = Rect::new(card_x, card_top, card_w, (inner_y - card_top).max(60.0));

  // 5. Optional subtle caption & creator watermark below the card frame (collision-free).
  let footer_ink = backdrop.map_or(theme.subtitle_fg, ResolvedBackdrop::contrasting_ink);
  let mut caption_width = 0.0f32;
  let mut caption = doc
    .meta
    .caption
    .as_deref()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(|cap| {
      let cap_size = (font_size * 0.76).clamp(12.0, 16.5);
      let span = StyledSpan {
        text: cap.to_string(),
        color: footer_ink,
        bg: None,
        style: FontStyle::default(),
        byte_start: 0,
        byte_end: cap.len(),
      };
      let shaped = text_engine.shape_spans(&[span], FontRole::Ui, cap_size, None, true, mode);
      caption_width = shaped.width;
      let cap_y = card_rect.bottom() + 26.0;
      let cap_x = card_x + ((card_w - shaped.width) * 0.5).max(0.0);
      CaptionLayout {
        x: cap_x,
        y: cap_y,
        runs: shaped.runs,
      }
    });

  let watermark = doc
    .meta
    .watermark
    .as_deref()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(|wm| {
      let wm_size = (font_size * 0.70).clamp(11.0, 14.5);
      let span = StyledSpan {
        text: wm.to_string(),
        color: footer_ink,
        bg: None,
        style: FontStyle::default(),
        byte_start: 0,
        byte_end: wm.len(),
      };
      let shaped = text_engine.shape_spans(&[span], FontRole::Ui, wm_size, None, true, mode);
      let wm_x = (card_x + card_w - shaped.width - 4.0).max(card_x);
      let mut wm_y = card_rect.bottom() + 26.0;

      if let Some(ref mut cap) = caption
        && cap.x + caption_width + 16.0 > wm_x
      {
        let left_cap_x = card_x + 4.0;
        if left_cap_x + caption_width + 16.0 <= wm_x {
          cap.x = left_cap_x;
        } else {
          wm_y = cap.y + 18.0;
        }
      }

      CaptionLayout {
        x: wm_x,
        y: wm_y,
        runs: shaped.runs,
      }
    });

  let content_bottom = caption
    .as_ref()
    .map_or(card_rect.bottom(), |c| c.y + 12.0)
    .max(
      watermark
        .as_ref()
        .map_or(card_rect.bottom(), |w| w.y + 12.0),
    );
  let natural_height = content_bottom + pad;
  let canvas_height = fixed_h.map_or(natural_height, |h| h.max(natural_height));

  // Center vertically when fixed height exceeds natural content height.
  let mut layout = CardLayout {
    canvas_width,
    canvas_height,
    transparent: doc.canvas.transparent,
    backdrop: backdrop.cloned(),
    theme: theme.clone(),
    theme_config: doc.theme.clone(),
    code_font_family,
    code_font_css,
    effective_font_size: font_size,
    min_font_size: doc.canvas.effective_min_font_size(),
    header,
    progress_badge,
    cover: None,
    card_rect,
    chrome,
    split_layout,
    panes,
    visual: visual_layout,
    terminal,
    caption,
    watermark,
    metrics,
  };

  if !step_overrides.skip_vertical_center
    && let Some(target_h) = fixed_h
    && target_h > natural_height + 2.0
  {
    let dy = ((target_h - natural_height) * 0.5).floor();
    shift_layout_y(&mut layout, dy);
  }

  Ok(layout)
}

#[allow(clippy::type_complexity)]
fn extract_card_inputs<'a>(
  doc: &'a Document,
  step_index: usize,
  theme: &ResolvedTheme,
  tab_size: u8,
) -> Result<
  (
    Vec<PaneInput<'a>>,
    Option<SplitLayout>,
    f32,
    Option<String>,
    Option<String>,
    Option<&'a TerminalDock>,
    Option<String>,
  ),
  LayoutError,
> {
  match &doc.card {
    Card::Single(c) => {
      let lines = highlight_code(&c.code, &c.language, theme, tab_size);
      Ok((
        vec![PaneInput {
          path_prefix: "card".to_string(),
          scope_prefix: None,
          label: None,
          tone: None,
          filename: c.filename.clone(),
          line_start: c.line_start,
          lines,
          diff_rows: None,
          cursor: c.cursor.as_ref(),
          focus: c.focus.as_ref(),
          diff_marks: &c.diff,
          folds: &c.fold,
          annotations: &c.annotations,
          values: &c.values,
        }],
        None,
        1.0,
        c.filename.clone(),
        Some(c.language.clone()),
        c.terminal.as_ref(),
        None,
      ))
    }
    Card::Split(s) => {
      let left_lines = highlight_code(&s.left.code, &s.left.language, theme, tab_size);
      let right_lines = highlight_code(&s.right.code, &s.right.language, theme, tab_size);
      let lang_label = if s.left.language == s.right.language {
        Some(s.left.language.clone())
      } else {
        Some(format!("{} / {}", s.left.language, s.right.language))
      };
      Ok((
        vec![
          pane_input_from_code_pane("card.left", "left", &s.left, left_lines),
          pane_input_from_code_pane("card.right", "right", &s.right, right_lines),
        ],
        Some(s.layout),
        s.ratio,
        None,
        lang_label,
        s.terminal.as_ref(),
        None,
      ))
    }
    Card::Diff(d) => {
      let diff_rows = build_diff_rows(d, tab_size);
      let joined = diff_rows
        .iter()
        .map(|r| r.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
      let lines = highlight_code(&joined, &d.language, theme, tab_size);
      Ok((
        vec![PaneInput {
          path_prefix: "card".to_string(),
          scope_prefix: None,
          label: None,
          tone: None,
          filename: d.filename.clone(),
          line_start: d.line_start,
          lines,
          diff_rows: Some(diff_rows),
          cursor: None,
          focus: d.focus.as_ref(),
          diff_marks: &[],
          folds: &[],
          annotations: &d.annotations,
          values: &[],
        }],
        None,
        1.0,
        d.filename.clone(),
        Some(format!("{} · diff", d.language)),
        d.terminal.as_ref(),
        None,
      ))
    }
    Card::Sequence(seq) => {
      if step_index >= seq.steps.len() {
        return Err(LayoutError::StepOutOfBounds {
          index: step_index,
          len: seq.steps.len(),
        });
      }
      let step = &seq.steps[step_index];
      let code = seq.resolved_code(step_index).unwrap_or("");
      let filename = seq.resolved_filename(step_index).map(String::from);
      let language = seq.resolved_language(step_index);
      let lines = highlight_code(code, language, theme, tab_size);
      Ok((
        vec![PaneInput {
          path_prefix: format!("card.steps[{step_index}]"),
          scope_prefix: Some(step.id.clone()),
          label: None,
          tone: None,
          filename: filename.clone(),
          line_start: seq.line_start,
          lines,
          diff_rows: None,
          cursor: step.cursor.as_ref(),
          focus: step.focus.as_ref(),
          diff_marks: &step.diff,
          folds: &step.fold,
          annotations: &step.annotations,
          values: &step.values,
        }],
        None,
        1.0,
        filename,
        Some(language.to_string()),
        step.terminal.as_ref(),
        step.title.clone(),
      ))
    }
  }
}

fn pane_input_from_code_pane<'a>(
  path_prefix: &str,
  scope: &str,
  pane: &'a CodePane,
  lines: Vec<HighlightedLine>,
) -> PaneInput<'a> {
  PaneInput {
    path_prefix: path_prefix.to_string(),
    scope_prefix: Some(scope.to_string()),
    label: Some(pane.label.clone()),
    tone: pane.tone,
    filename: pane.filename.clone(),
    line_start: pane.line_start,
    lines,
    diff_rows: None,
    cursor: pane.cursor.as_ref(),
    focus: pane.focus.as_ref(),
    diff_marks: &pane.diff,
    folds: &pane.fold,
    annotations: &pane.annotations,
    values: &pane.values,
  }
}

/// Computes diff rows from either `before`/`after` or `patch`.
#[must_use]
pub fn build_diff_rows(diff: &DiffCard, tab_size: u8) -> Vec<DiffRow> {
  let word_inline = diff.view == DiffView::WordInline;
  if let Some(patch) = diff.patch.as_deref() {
    parse_unified_patch(patch, diff.line_start, tab_size, word_inline)
  } else {
    let before = diff.before.as_deref().unwrap_or("");
    let after = diff.after.as_deref().unwrap_or("");
    compute_diff(before, after, diff.line_start, tab_size, word_inline)
  }
}

fn estimate_auto_canvas_width(
  panes: &[PaneInput<'_>],
  doc: &Document,
  font_size: f32,
  pad: f32,
  custom_font: Option<&str>,
  text_engine: &mut TextEngine,
) -> f32 {
  let mut max_line_w = 0.0f32;
  let mut has_values = false;
  for pane in panes {
    if !pane.values.is_empty() {
      has_values = true;
    }
    for line in &pane.lines {
      let w = text_engine.measure_text(
        &line.text,
        FontRole::Code,
        font_size,
        FontStyle::default(),
        custom_font,
      );
      max_line_w = max_line_w.max(w);
    }
  }
  let gutter = if doc.theme.line_numbers { 56.0 } else { 20.0 };
  let value_allowance = if has_values { 220.0 } else { 0.0 };
  let multiplier = match &doc.card {
    Card::Split(s) if s.layout == SplitLayout::Horizontal => 2.0,
    _ => 1.0,
  };
  let has_visual = match &doc.card {
    Card::Single(c) => c.visual.is_some(),
    Card::Sequence(seq) => seq.steps.iter().any(|s| s.visual.is_some()),
    Card::Split(_) | Card::Diff(_) => false,
  };
  let min_w = if has_visual { 680.0 } else { 540.0 };
  let desired = (max_line_w + gutter + 56.0 + value_allowance) * multiplier + pad * 2.0;
  desired.clamp(min_w, 1280.0).ceil()
}

#[allow(clippy::too_many_arguments)]
fn measure_progress_badge(
  label: &str,
  tone: Tone,
  in_card: bool,
  code_font_size: f32,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> (String, Vec<ShapedRun>, f32, f32) {
  let badge_sz = (code_font_size * 0.66).clamp(11.5, 15.0);
  let ink = if in_card {
    theme.callout_label_fg(tone)
  } else {
    theme.title_fg
  };
  let span = StyledSpan {
    text: label.to_string(),
    color: ink,
    bg: None,
    style: FontStyle {
      bold: true,
      italic: false,
      underline: false,
    },
    byte_start: 0,
    byte_end: label.len(),
  };
  let shaped = text_engine.shape_spans(&[span], FontRole::Ui, badge_sz, None, true, mode);
  for hit in shaped.missing_glyphs {
    metrics.missing_glyphs.push(LineMissingGlyph {
      path: "card.progress_badge".to_string(),
      display_line: None,
      hit,
    });
  }
  let bw = (shaped.width + 20.0).max(58.0);
  let bh = (badge_sz + 12.0).clamp(24.0, 30.0);
  (label.to_string(), shaped.runs, bw, bh)
}

#[allow(clippy::too_many_arguments)]
fn finalize_progress_badge(
  text: String,
  runs: Vec<ShapedRun>,
  x: f32,
  y: f32,
  w: f32,
  h: f32,
  tone: Tone,
  in_card: bool,
) -> ProgressBadgeLayout {
  let font_sz = runs.first().map_or(13.0, |r| r.font_size);
  ProgressBadgeLayout {
    text,
    rect: Rect::new(x, y, w, h),
    text_x: x + 10.0,
    text_y: y + h * 0.5 + font_sz * 0.34,
    runs,
    tone,
    in_card,
  }
}

#[allow(clippy::too_many_arguments)]
fn build_cover_card_layout(
  doc: &Document,
  step_index: usize,
  cover_spec: &CoverSpec,
  progress_label: Option<&str>,
  theme: &ResolvedTheme,
  backdrop: Option<&ResolvedBackdrop>,
  code_font_size: f32,
  fixed_w: Option<f32>,
  fixed_h: Option<f32>,
  step_overrides: StepLayoutOverrides,
  code_font_family: String,
  code_font_css: String,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  mut metrics: LayoutMetrics,
) -> Result<CardLayout, LayoutError> {
  let pad = doc.canvas.padding as f32;
  let canvas_width = fixed_w.unwrap_or(960.0);
  let card_w = (canvas_width - 2.0 * pad).max(280.0);
  let card_x = ((canvas_width - card_w) * 0.5).max(pad);
  let card_top = pad;
  let inner_pad_x = (card_w * 0.085).clamp(32.0, 72.0);
  let content_x = card_x + inner_pad_x;
  let content_w = (card_w - inner_pad_x * 2.0).max(200.0);
  let step_path = format!("card.steps[{step_index}].cover");
  metrics.focus_tones.push(cover_spec.tone);

  // Measure optional progress badge at top-right inside the cover card.
  let progress_badge = progress_label.map(|lbl| {
    let (text, runs, bw, bh) = measure_progress_badge(
      lbl,
      cover_spec.tone,
      true,
      code_font_size,
      theme,
      text_engine,
      mode,
      &mut metrics,
    );
    let bx = (card_x + card_w - inner_pad_x - bw).max(content_x);
    let by = card_top + 30.0;
    finalize_progress_badge(text, runs, bx, by, bw, bh, cover_spec.tone, true)
  });

  let top_safe = progress_badge
    .as_ref()
    .map_or(card_top + 48.0, |b| b.rect.bottom() + 24.0);
  let bottom_pad = 52.0f32;
  let has_footer = doc
    .meta
    .caption
    .as_deref()
    .is_some_and(|s| !s.trim().is_empty())
    || doc
      .meta
      .watermark
      .as_deref()
      .is_some_and(|s| !s.trim().is_empty());
  let footer_reserve = if has_footer { 42.0 } else { 0.0 };

  // Pick generous display title scale and gracefully step down if a long title would overflow
  // the fixed vertical canvas height.
  let max_stack_h = fixed_h.map(|h| {
    let avail_card = (h - pad * 2.0 - footer_reserve).max(320.0);
    (avail_card - (top_safe - card_top) - bottom_pad).max(220.0)
  });

  let mut title_size = (card_w * 0.056).clamp(26.0, 56.0);
  let min_title_size = 24.0f32;

  let mut layout_cover_stack = |t_sz: f32, record_glyphs: bool, metrics: &mut LayoutMetrics| {
    let mut stack_y = 0.0f32;

    // 1. Optional eyebrow pill.
    let (eyebrow_rect, eyebrow_x, eyebrow_y, eyebrow_runs) = if let Some(eyebrow) = cover_spec
      .eyebrow
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      let eb_sz = (t_sz * 0.32).clamp(13.0, 18.0);
      let eb_span = StyledSpan {
        text: eyebrow.to_string(),
        color: theme.callout_label_fg(cover_spec.tone),
        bg: None,
        style: FontStyle {
          bold: true,
          italic: false,
          underline: false,
        },
        byte_start: 0,
        byte_end: eyebrow.len(),
      };
      let shaped = text_engine.shape_spans(&[eb_span], FontRole::Ui, eb_sz, None, true, mode);
      if record_glyphs {
        for hit in shaped.missing_glyphs {
          metrics.missing_glyphs.push(LineMissingGlyph {
            path: format!("{step_path}.eyebrow"),
            display_line: None,
            hit,
          });
        }
      }
      let eb_w = (shaped.width + 24.0).min(content_w);
      let eb_h = (eb_sz + 14.0).clamp(28.0, 34.0);
      let rect = Rect::new(content_x, stack_y, eb_w, eb_h);
      let tx = rect.x + 12.0;
      let ty = rect.y + eb_h * 0.5 + eb_sz * 0.34;
      stack_y += eb_h + 22.0;
      (Some(rect), tx, ty, shaped.runs)
    } else {
      (None, content_x, stack_y, Vec::new())
    };

    // 2. Hero bold wrapped title.
    let title_text = cover_spec.title.trim();
    let title_lh = (t_sz * 1.26).round().max(t_sz + 8.0);
    let title_span = StyledSpan {
      text: title_text.to_string(),
      color: theme.title_fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: title_text.len(),
    };
    let wrapped_title =
      text_engine.wrap_spans(&[title_span], FontRole::Ui, t_sz, None, content_w, false);
    let mut title_lines = Vec::with_capacity(wrapped_title.len());
    for chunk in &wrapped_title {
      let shaped = text_engine.shape_spans(chunk, FontRole::Ui, t_sz, None, true, mode);
      if record_glyphs {
        for hit in shaped.missing_glyphs {
          metrics.missing_glyphs.push(LineMissingGlyph {
            path: format!("{step_path}.title"),
            display_line: None,
            hit,
          });
        }
      }
      title_lines.push((stack_y + t_sz * 0.90, shaped.runs));
      stack_y += title_lh;
    }

    // 3. Short accent divider rule.
    stack_y += 14.0;
    let divider_rect = Rect::new(content_x, stack_y, 72.0, 4.0);
    stack_y += 28.0;

    // 4. Optional supporting subtitle.
    let mut subtitle_lines = Vec::new();
    if let Some(sub) = cover_spec
      .subtitle
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      let sub_sz = (t_sz * 0.44).clamp(16.0, 26.0);
      let sub_lh = (sub_sz * 1.44).round().max(sub_sz + 6.0);
      let sub_span = StyledSpan {
        text: sub.to_string(),
        color: theme.subtitle_fg,
        bg: None,
        style: FontStyle::default(),
        byte_start: 0,
        byte_end: sub.len(),
      };
      let wrapped_sub =
        text_engine.wrap_spans(&[sub_span], FontRole::Ui, sub_sz, None, content_w, false);
      for chunk in &wrapped_sub {
        let shaped = text_engine.shape_spans(chunk, FontRole::Ui, sub_sz, None, true, mode);
        if record_glyphs {
          for hit in shaped.missing_glyphs {
            metrics.missing_glyphs.push(LineMissingGlyph {
              path: format!("{step_path}.subtitle"),
              display_line: None,
              hit,
            });
          }
        }
        subtitle_lines.push((stack_y + sub_sz * 0.88, shaped.runs));
        stack_y += sub_lh;
      }
      stack_y += 22.0;
    }

    // 5. Optional wrapped topic tag pills.
    let mut tags = Vec::new();
    let non_empty_tags: Vec<&str> = cover_spec
      .tags
      .iter()
      .map(|s| s.trim())
      .filter(|s| !s.is_empty())
      .collect();
    if !non_empty_tags.is_empty() {
      let tag_sz = (t_sz * 0.34).clamp(13.5, 19.0);
      let tag_h = (tag_sz + 16.0).clamp(30.0, 38.0);
      let gap_x = 10.0f32;
      let gap_y = 10.0f32;
      let mut tx = content_x;
      let mut ty = stack_y;
      for (tag_idx, tag) in non_empty_tags.iter().enumerate() {
        let tag_span = StyledSpan {
          text: (*tag).to_string(),
          color: theme.title_fg,
          bg: None,
          style: FontStyle {
            bold: true,
            italic: false,
            underline: false,
          },
          byte_start: 0,
          byte_end: tag.len(),
        };
        let shaped = text_engine.shape_spans(&[tag_span], FontRole::Ui, tag_sz, None, true, mode);
        if record_glyphs {
          for hit in shaped.missing_glyphs {
            metrics.missing_glyphs.push(LineMissingGlyph {
              path: format!("{step_path}.tags[{tag_idx}]"),
              display_line: None,
              hit,
            });
          }
        }
        let pill_w = (shaped.width + 26.0).min(content_w);
        if tx > content_x + 0.5 && tx + pill_w > content_x + content_w + 0.5 {
          tx = content_x;
          ty += tag_h + gap_y;
        }
        tags.push(CoverTagLayout {
          rect: Rect::new(tx, ty, pill_w, tag_h),
          text_x: tx + 13.0,
          text_y: ty + tag_h * 0.5 + tag_sz * 0.34,
          runs: shaped.runs,
        });
        tx += pill_w + gap_x;
      }
      stack_y = ty + tag_h;
    }

    (
      stack_y,
      eyebrow_rect,
      eyebrow_x,
      eyebrow_y,
      eyebrow_runs,
      title_lines,
      divider_rect,
      subtitle_lines,
      tags,
    )
  };

  if let Some(budget_h) = max_stack_h {
    while title_size > min_title_size + 0.5 {
      let (stack_h, ..) = layout_cover_stack(title_size, false, &mut metrics);
      if stack_h <= budget_h {
        break;
      }
      title_size = (title_size - 2.0).max(min_title_size);
    }
  }

  let (
    stack_h,
    mut eyebrow_rect,
    eyebrow_x,
    mut eyebrow_y,
    eyebrow_runs,
    mut title_lines,
    mut divider_rect,
    mut subtitle_lines,
    mut tags,
  ) = layout_cover_stack(title_size, true, &mut metrics);

  let min_card_h = (top_safe - card_top) + stack_h + bottom_pad;
  let card_h = match fixed_h {
    Some(h) => {
      let avail_h = (h - pad * 2.0 - footer_reserve).max(min_card_h);
      let target_h = (avail_h * 0.72).round().max(min_card_h);
      target_h.min(avail_h)
    }
    None => min_card_h.max(400.0),
  };
  let card_rect = Rect::new(card_x, card_top, card_w, card_h);

  // Optically center the hero typography stack vertically inside [top_safe .. card_bottom - bottom_pad].
  let avail_inner_h = (card_rect.bottom() - bottom_pad - top_safe).max(stack_h);
  let stack_offset_y = top_safe + ((avail_inner_h - stack_h) * 0.46).max(0.0);

  if let Some(ref mut er) = eyebrow_rect {
    er.y += stack_offset_y;
  }
  eyebrow_y += stack_offset_y;
  for (ly, _) in &mut title_lines {
    *ly += stack_offset_y;
  }
  divider_rect.y += stack_offset_y;
  for (ly, _) in &mut subtitle_lines {
    *ly += stack_offset_y;
  }
  for tag in &mut tags {
    tag.rect.y += stack_offset_y;
    tag.text_y += stack_offset_y;
  }

  let cover = CoverLayout {
    tone: cover_spec.tone,
    accent_bar_rect: Rect::new(card_x, card_top, card_w, 6.0),
    eyebrow_rect,
    eyebrow_x,
    eyebrow_y,
    eyebrow_runs,
    title_x: content_x,
    title_lines,
    divider_rect,
    subtitle_x: content_x,
    subtitle_lines,
    tags,
  };

  let chrome = ChromeLayout {
    style: ChromeStyle::None,
    rect: Rect::new(card_x, card_top, card_w, 0.0),
    filename: None,
    filename_runs: Vec::new(),
    filename_x: card_x,
    filename_y: card_top,
    tabs: Vec::new(),
    language_badge: None,
    language_runs: Vec::new(),
    language_rect: None,
    language_y: card_top,
  };

  // Optional caption & creator watermark shared cleanly below the cover card frame.
  let footer_ink = backdrop.map_or(theme.subtitle_fg, ResolvedBackdrop::contrasting_ink);
  let mut caption_width = 0.0f32;
  let mut caption = doc
    .meta
    .caption
    .as_deref()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(|cap| {
      let cap_size = (code_font_size * 0.76).clamp(12.0, 16.5);
      let span = StyledSpan {
        text: cap.to_string(),
        color: footer_ink,
        bg: None,
        style: FontStyle::default(),
        byte_start: 0,
        byte_end: cap.len(),
      };
      let shaped = text_engine.shape_spans(&[span], FontRole::Ui, cap_size, None, true, mode);
      caption_width = shaped.width;
      let cap_y = card_rect.bottom() + 26.0;
      let cap_x = card_x + ((card_w - shaped.width) * 0.5).max(0.0);
      CaptionLayout {
        x: cap_x,
        y: cap_y,
        runs: shaped.runs,
      }
    });

  let watermark = doc
    .meta
    .watermark
    .as_deref()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(|wm| {
      let wm_size = (code_font_size * 0.70).clamp(11.0, 14.5);
      let span = StyledSpan {
        text: wm.to_string(),
        color: footer_ink,
        bg: None,
        style: FontStyle::default(),
        byte_start: 0,
        byte_end: wm.len(),
      };
      let shaped = text_engine.shape_spans(&[span], FontRole::Ui, wm_size, None, true, mode);
      let wm_x = (card_x + card_w - shaped.width - 4.0).max(card_x);
      let mut wm_y = card_rect.bottom() + 26.0;
      if let Some(ref mut cap) = caption
        && cap.x + caption_width + 16.0 > wm_x
      {
        let left_cap_x = card_x + 4.0;
        if left_cap_x + caption_width + 16.0 <= wm_x {
          cap.x = left_cap_x;
        } else {
          wm_y = cap.y + 18.0;
        }
      }
      CaptionLayout {
        x: wm_x,
        y: wm_y,
        runs: shaped.runs,
      }
    });

  let content_bottom = caption
    .as_ref()
    .map_or(card_rect.bottom(), |c| c.y + 12.0)
    .max(
      watermark
        .as_ref()
        .map_or(card_rect.bottom(), |w| w.y + 12.0),
    );
  let natural_height = content_bottom + pad;
  let canvas_height = fixed_h.map_or(natural_height, |h| h.max(natural_height));

  let mut layout = CardLayout {
    canvas_width,
    canvas_height,
    transparent: doc.canvas.transparent,
    backdrop: backdrop.cloned(),
    theme: theme.clone(),
    theme_config: doc.theme.clone(),
    code_font_family,
    code_font_css,
    effective_font_size: code_font_size.max(doc.canvas.effective_min_font_size()),
    min_font_size: doc.canvas.effective_min_font_size(),
    header: None,
    progress_badge,
    cover: Some(cover),
    card_rect,
    chrome,
    split_layout: None,
    panes: Vec::new(),
    visual: None,
    terminal: None,
    caption,
    watermark,
    metrics,
  };

  if !step_overrides.skip_vertical_center
    && let Some(target_h) = fixed_h
    && target_h > natural_height + 2.0
  {
    let dy = ((target_h - natural_height) * 0.5).floor();
    shift_layout_y(&mut layout, dy);
  }

  Ok(layout)
}

#[allow(clippy::too_many_arguments)]
fn build_header_block(
  doc: &Document,
  step_subtitle: Option<&str>,
  theme: &ResolvedTheme,
  x: f32,
  w: f32,
  y: f32,
  code_font_size: f32,
  embedded: bool,
  right_reserve: f32,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> Option<HeaderBlockLayout> {
  let title = doc.meta.title.trim();
  if title.is_empty() {
    return None;
  }
  let pad_x = if embedded { 20.0 } else { 0.0 };
  let pad_top = if embedded { 13.0 } else { 0.0 };
  let pad_bot = if embedded { 11.0 } else { 0.0 };
  let max_text_w = (w - pad_x * 2.0 - right_reserve).max(160.0);
  let title_size = if embedded {
    (code_font_size * 1.04).clamp(15.0, 24.0)
  } else {
    (code_font_size * 1.25).clamp(16.0, 32.0)
  };
  let title_lh = (title_size * 1.3).round().max(title_size + 4.0);
  let title_span = StyledSpan {
    text: title.to_string(),
    color: theme.title_fg,
    bg: None,
    style: FontStyle {
      bold: true,
      italic: false,
      underline: false,
    },
    byte_start: 0,
    byte_end: title.len(),
  };
  let wrapped_title = text_engine.wrap_spans(
    &[title_span],
    FontRole::Ui,
    title_size,
    None,
    max_text_w,
    false,
  );
  let mut height = pad_top;
  let mut title_lines = Vec::with_capacity(wrapped_title.len());
  for chunk in &wrapped_title {
    let shaped = text_engine.shape_spans(chunk, FontRole::Ui, title_size, None, true, mode);
    for hit in shaped.missing_glyphs {
      metrics.missing_glyphs.push(LineMissingGlyph {
        path: "meta.title".to_string(),
        display_line: None,
        hit,
      });
    }
    title_lines.push((y + height + title_size * 0.92, shaped.runs));
    height += title_lh;
  }

  let subtitle_text = step_subtitle.filter(|s| !s.trim().is_empty()).or_else(|| {
    doc
      .meta
      .subtitle
      .as_deref()
      .filter(|s| !s.trim().is_empty())
  });

  let mut subtitle_lines = Vec::new();
  if let Some(sub) = subtitle_text {
    let sub_size = (code_font_size * 0.78).clamp(12.0, 17.0);
    let sub_lh = (sub_size * 1.35).round().max(sub_size + 4.0);
    let sub_span = StyledSpan {
      text: sub.to_string(),
      color: theme.subtitle_fg,
      bg: None,
      style: FontStyle::default(),
      byte_start: 0,
      byte_end: sub.len(),
    };
    let wrapped_sub =
      text_engine.wrap_spans(&[sub_span], FontRole::Ui, sub_size, None, max_text_w, false);
    for chunk in &wrapped_sub {
      let shaped = text_engine.shape_spans(chunk, FontRole::Ui, sub_size, None, true, mode);
      for hit in shaped.missing_glyphs {
        metrics.missing_glyphs.push(LineMissingGlyph {
          path: "meta.subtitle".to_string(),
          display_line: None,
          hit,
        });
      }
      subtitle_lines.push((y + height + sub_size * 0.88, shaped.runs));
      height += sub_lh;
    }
  }
  // Optional complexity / category badges (`meta.badges`) wrapped neatly below subtitle/title.
  let mut badges = Vec::new();
  if !doc.meta.badges.is_empty() {
    let badge_sz = (code_font_size * 0.66).clamp(10.5, 13.0);
    let badge_h = (badge_sz + 9.0).clamp(20.0, 24.0);
    let gap_x = 7.0f32;
    let gap_y = 6.0f32;
    let start_x = x + pad_x;
    let mut bx = start_x;
    let mut by = y + height + 6.0;

    for (idx, badge) in doc.meta.badges.iter().enumerate() {
      let text = badge.text.trim();
      if text.is_empty() {
        continue;
      }
      let fg = theme.callout_label_fg(badge.tone);
      let span = StyledSpan {
        text: text.to_string(),
        color: fg,
        bg: None,
        style: FontStyle {
          bold: true,
          italic: false,
          underline: false,
        },
        byte_start: 0,
        byte_end: text.len(),
      };
      let shaped = text_engine.shape_spans(&[span], FontRole::Ui, badge_sz, None, true, mode);
      for hit in shaped.missing_glyphs {
        metrics.missing_glyphs.push(LineMissingGlyph {
          path: format!("meta.badges[{idx}].text"),
          display_line: None,
          hit,
        });
      }
      let pill_w = (shaped.width + 18.0).min(max_text_w);
      if bx > start_x + 0.5 && bx + pill_w > start_x + max_text_w + 0.5 {
        bx = start_x;
        by += badge_h + gap_y;
      }
      badges.push(HeaderBadgeLayout {
        text: text.to_string(),
        tone: badge.tone,
        rect: Rect::new(bx, by, pill_w, badge_h),
        text_x: bx + 9.0,
        text_y: by + badge_h * 0.5 + badge_sz * 0.34,
        runs: shaped.runs,
      });
      bx += pill_w + gap_x;
    }
    if !badges.is_empty() {
      height = (by + badge_h - y) + 2.0;
    }
  }
  height += pad_bot;

  Some(HeaderBlockLayout {
    rect: Rect::new(x, y, w, height),
    embedded,
    title_x: x + pad_x,
    title_lines,
    subtitle_lines,
    badges,
  })
}

#[allow(clippy::too_many_arguments)]
fn build_chrome_layout(
  style: ChromeStyle,
  filename: Option<&str>,
  language: Option<&str>,
  tab_names: &[String],
  theme: &ResolvedTheme,
  x: f32,
  y: f32,
  w: f32,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
) -> ChromeLayout {
  let height = match style {
    ChromeStyle::Tabs => 42.0,
    ChromeStyle::Macos | ChromeStyle::Terminal => 40.0,
    ChromeStyle::Minimal => 32.0,
    ChromeStyle::None => 0.0,
  };
  let rect = Rect::new(x, y, w, height);
  if style == ChromeStyle::None {
    return ChromeLayout {
      style,
      rect,
      filename: None,
      filename_runs: Vec::new(),
      filename_x: x,
      filename_y: y,
      tabs: Vec::new(),
      language_badge: None,
      language_runs: Vec::new(),
      language_rect: None,
      language_y: y,
    };
  }

  let (language_runs, language_rect) = if let Some(lang) = language.filter(|s| !s.is_empty()) {
    let badge_sz = 11.5f32;
    let span = StyledSpan {
      text: lang.to_string(),
      color: theme.subtitle_fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: lang.len(),
    };
    let shaped = text_engine.shape_spans(&[span], FontRole::Ui, badge_sz, None, true, mode);
    let bw = shaped.width + 16.0;
    let bh = 20.0;
    let bx = x + w - bw - 14.0;
    let by = y + (height - bh) * 0.5;
    (shaped.runs, Some(Rect::new(bx, by, bw, bh)))
  } else {
    (Vec::new(), None)
  };

  // Multi-file IDE tab bar (when `ChromeStyle::Tabs` or multi-filename `sequence` on macos/minimal).
  let allow_tabs = matches!(
    style,
    ChromeStyle::Tabs | ChromeStyle::Macos | ChromeStyle::Minimal
  ) && !tab_names.is_empty();
  let mut tabs = Vec::new();
  if allow_tabs {
    let tab_font_sz = 12.2f32;
    let tabs_start_x = match style {
      ChromeStyle::Minimal => x + 12.0,
      _ => x + 76.0,
    };
    let tabs_end_x = language_rect.map_or(x + w - 14.0, |lr| lr.x - 10.0);
    let avail_tabs_w = (tabs_end_x - tabs_start_x).max(80.0);
    let tab_gap = 4.0f32;
    let tab_pad_x = 12.0f32;

    // Use full tab names if they fit; otherwise cleanly fall back to path basenames.
    let full_total_w: f32 = tab_names
      .iter()
      .map(|name| {
        text_engine.measure_text(
          name,
          FontRole::Ui,
          tab_font_sz,
          FontStyle {
            bold: true,
            italic: false,
            underline: false,
          },
          None,
        ) + tab_pad_x * 2.0
      })
      .sum::<f32>()
      + tab_gap * (tab_names.len().saturating_sub(1) as f32);
    let use_basenames = full_total_w > avail_tabs_w;

    let tab_y = y + if height >= 40.0 { 7.0 } else { 4.0 };
    let tab_h = (y + height - tab_y).max(24.0);
    let mut cursor_x = tabs_start_x;

    for raw_name in tab_names {
      let active = filename.is_some_and(|f| f.trim() == raw_name.as_str());
      let display_label = if use_basenames {
        raw_name
          .rsplit(['/', '\\'])
          .next()
          .filter(|s| !s.is_empty())
          .unwrap_or(raw_name.as_str())
      } else {
        raw_name.as_str()
      };
      let span = StyledSpan {
        text: display_label.to_string(),
        color: if active {
          theme.title_fg
        } else {
          theme.subtitle_fg
        },
        bg: None,
        style: FontStyle {
          bold: active,
          italic: false,
          underline: false,
        },
        byte_start: 0,
        byte_end: display_label.len(),
      };
      let shaped = text_engine.shape_spans(&[span], FontRole::Ui, tab_font_sz, None, true, mode);
      let tab_w = (shaped.width + tab_pad_x * 2.0).max(52.0);
      if cursor_x + tab_w > tabs_end_x + 0.5 && !tabs.is_empty() {
        break;
      }
      let clamped_w = tab_w.min((tabs_end_x - cursor_x).max(44.0));
      tabs.push(ChromeTabLayout {
        label: display_label.to_string(),
        active,
        rect: Rect::new(cursor_x, tab_y, clamped_w, tab_h),
        text_x: cursor_x + tab_pad_x,
        text_y: tab_y + tab_h * 0.5 + tab_font_sz * 0.34,
        runs: shaped.runs,
      });
      cursor_x += clamped_w + tab_gap;
    }
  }

  let font_sz = 13.0f32;
  let baseline_y = y + height * 0.5 + font_sz * 0.34;

  let (filename_runs, filename_x) = if tabs.is_empty()
    && let Some(name) = filename.filter(|s| !s.is_empty())
  {
    let span = StyledSpan {
      text: name.to_string(),
      color: theme.title_fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: name.len(),
    };
    let shaped = text_engine.shape_spans(&[span], FontRole::Ui, font_sz, None, true, mode);
    let fx = match style {
      ChromeStyle::Macos | ChromeStyle::Tabs => x + (w - shaped.width) * 0.5,
      ChromeStyle::Terminal => x + 38.0,
      ChromeStyle::Minimal => x + 16.0,
      ChromeStyle::None => x,
    };
    (shaped.runs, fx.max(x + 78.0))
  } else {
    (Vec::new(), x + 16.0)
  };

  ChromeLayout {
    style,
    rect,
    filename: filename.map(String::from),
    filename_runs,
    filename_x,
    filename_y: baseline_y,
    tabs,
    language_badge: language.map(String::from),
    language_runs,
    language_rect,
    language_y: y + height * 0.5 + 4.0,
  }
}

/// Resolved inline annotation waiting to be placed on a specific source line.
struct ResolvedAnnotation<'a> {
  ann: &'a Annotation,
  line_idx: usize,
  token_span: Option<(usize, usize)>,
}

/// Resolved execution-trace value lens anchored to a specific source line.
struct ResolvedValueLens<'a> {
  index: usize,
  lens: &'a ValueLens,
  line_idx: usize,
}

/// Resolved focus item targeting `[start_line..=end_line]`.
struct ResolvedFocusItem<'a> {
  item_idx: usize,
  end_line: usize,
  tone: Tone,
  badge: Option<String>,
  pretty_badge: Option<String>,
  label: Option<&'a str>,
}

#[allow(clippy::too_many_arguments)]
fn layout_pane(
  input: &PaneInput<'_>,
  doc: &Document,
  theme: &ResolvedTheme,
  overrides: &Overrides,
  step_overrides: StepLayoutOverrides,
  x: f32,
  y: f32,
  w: f32,
  font_size: f32,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> PaneLayout {
  let custom_font = doc.theme.font_family.as_deref();
  let plain_lines: Vec<String> = input.lines.iter().map(|l| l.text.clone()).collect();
  let line_count = plain_lines.len();
  let is_diff_pane = input.diff_rows.is_some();

  // Optional split-pane header strip.
  let mut cursor_y = y;
  let header = input.label.as_deref().map(|label| {
    let tone = input.tone.unwrap_or(Tone::Accent);
    let h = 34.0;
    let rect = Rect::new(x, cursor_y, w, h);
    let pal = theme.tone(tone);
    let label_span = StyledSpan {
      text: label.to_string(),
      color: pal.label_fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: label.len(),
    };
    let shaped_label = text_engine.shape_spans(&[label_span], FontRole::Ui, 13.0, None, true, mode);

    let (fn_runs, fn_x) = if let Some(fname) = input.filename.as_deref().filter(|s| !s.is_empty()) {
      let fn_span = StyledSpan {
        text: fname.to_string(),
        color: theme.subtitle_fg,
        bg: None,
        style: FontStyle::default(),
        byte_start: 0,
        byte_end: fname.len(),
      };
      let shaped_fn =
        text_engine.shape_spans(&[fn_span], FontRole::Code, 11.5, custom_font, true, mode);
      let fx = (x + w - shaped_fn.width - 14.0).max(x + 16.0 + shaped_label.width + 12.0);
      (shaped_fn.runs, fx)
    } else {
      (Vec::new(), x + w - 14.0)
    };

    cursor_y += h;
    PaneHeaderLayout {
      rect,
      label: label.to_string(),
      tone,
      runs: shaped_label.runs,
      text_x: x + 16.0,
      text_y: rect.y + 21.5,
      filename: input.filename.clone(),
      filename_runs: fn_runs,
      filename_x: fn_x,
    }
  });

  // Resolve all focus items.
  let mut focus_items: Vec<ResolvedFocusItem<'_>> = Vec::new();
  let mut focused_lines: BTreeMap<usize, usize> = BTreeMap::new(); // line_idx -> focus_group_idx
  let mut focus_mode = FocusMode::Spotlight;
  let mut dim_opacity = 1.0f32;

  if let Some(focus) = input.focus {
    focus_mode = focus.mode;
    metrics.has_focus = true;
    dim_opacity = match focus.mode {
      FocusMode::Band => 1.0,
      FocusMode::Box => focus.dim_opacity.unwrap_or(1.0),
      FocusMode::Spotlight | FocusMode::Popout => focus
        .dim_opacity
        .unwrap_or(theme.default_dim_opacity)
        .clamp(0.15, 1.0),
    };
    if matches!(focus.mode, FocusMode::Spotlight | FocusMode::Popout) || focus.dim_opacity.is_some()
    {
      metrics.effective_dim_opacity = Some(
        metrics
          .effective_dim_opacity
          .map_or(dim_opacity, |prev| prev.min(dim_opacity)),
      );
    }

    for (idx, item) in focus.items.iter().enumerate() {
      metrics.focus_tones.push(item.tone);
      let path = format!("{}.focus.items[{idx}].target", input.path_prefix);
      match resolve_anchor(&item.target, &plain_lines, input.line_start) {
        Ok(res) => {
          if let Some(amb) = res.ambiguity {
            metrics.anchor_warnings.push(AnchorDiagnostic {
              path,
              message: amb.message(),
              suggestion: Some(amb.suggestion()),
            });
          }
          let group_idx = focus_items.len();
          for line_idx in res.start_line..=res.end_line {
            focused_lines.entry(line_idx).or_insert(group_idx);
          }
          focus_items.push(ResolvedFocusItem {
            item_idx: idx,
            end_line: res.end_line,
            tone: item.tone,
            badge: item.badge.clone(),
            pretty_badge: item.badge.as_deref().map(prettify_badge),
            label: item.label.as_deref(),
          });
        }
        Err(err) => {
          metrics.anchor_errors.push(AnchorDiagnostic {
            path,
            message: err.message,
            suggestion: err.suggestion,
          });
        }
      }
    }
  }

  // Resolve explicit line diff marks (for single/split/sequence).
  let mut line_diff_kinds: BTreeMap<usize, DiffLineKind> = BTreeMap::new();
  if let Some(ref diff_rows) = input.diff_rows {
    for (idx, row) in diff_rows.iter().enumerate() {
      if row.kind != DiffLineKind::Context {
        line_diff_kinds.insert(idx, row.kind);
      }
    }
  } else {
    for (idx, mark) in input.diff_marks.iter().enumerate() {
      let path = format!("{}.diff[{idx}].target", input.path_prefix);
      match resolve_anchor(&mark.target, &plain_lines, input.line_start) {
        Ok(res) => {
          if let Some(amb) = res.ambiguity {
            metrics.anchor_warnings.push(AnchorDiagnostic {
              path,
              message: amb.message(),
              suggestion: Some(amb.suggestion()),
            });
          }
          let dk = match mark.kind {
            DiffMarkKind::Added => DiffLineKind::Added,
            DiffMarkKind::Removed => DiffLineKind::Removed,
            DiffMarkKind::Modified => DiffLineKind::Modified,
          };
          for line_idx in res.start_line..=res.end_line {
            line_diff_kinds.insert(line_idx, dk);
          }
        }
        Err(err) => {
          metrics.anchor_errors.push(AnchorDiagnostic {
            path,
            message: err.message,
            suggestion: err.suggestion,
          });
        }
      }
    }
  }

  // Resolve explicit fold ranges + `focus.context_lines` auto-folding.
  let mut hidden_labels: BTreeMap<usize, Option<String>> = BTreeMap::new();
  for (idx, fold) in input.folds.iter().enumerate() {
    let path = format!("{}.fold[{idx}].target", input.path_prefix);
    match resolve_anchor(&fold.target, &plain_lines, input.line_start) {
      Ok(res) => {
        if let Some(amb) = res.ambiguity {
          metrics.anchor_warnings.push(AnchorDiagnostic {
            path,
            message: amb.message(),
            suggestion: Some(amb.suggestion()),
          });
        }
        for line_idx in res.start_line..=res.end_line {
          hidden_labels.insert(line_idx, fold.label.clone());
        }
      }
      Err(err) => {
        metrics.anchor_errors.push(AnchorDiagnostic {
          path,
          message: err.message,
          suggestion: err.suggestion,
        });
      }
    }
  }

  if let Some(focus) = input.focus
    && let Some(ctx) = focus.context_lines
    && !focused_lines.is_empty()
  {
    let ctx_usize = usize::from(ctx);
    let mut keep = BTreeSet::new();
    for &f_line in focused_lines.keys() {
      let lo = f_line.saturating_sub(ctx_usize);
      let hi = (f_line + ctx_usize).min(line_count.saturating_sub(1));
      for k in lo..=hi {
        keep.insert(k);
      }
    }
    for line_idx in 0..line_count {
      if !keep.contains(&line_idx) {
        hidden_labels.entry(line_idx).or_insert(None);
      }
    }
  }

  // Resolve inline token annotations.
  let mut resolved_annotations: Vec<ResolvedAnnotation<'_>> = Vec::new();
  for (idx, ann) in input.annotations.iter().enumerate() {
    let path = format!("{}.annotations[{idx}].target", input.path_prefix);
    match resolve_anchor(&ann.target, &plain_lines, input.line_start) {
      Ok(res) => {
        if let Some(amb) = res.ambiguity {
          metrics.anchor_warnings.push(AnchorDiagnostic {
            path,
            message: amb.message(),
            suggestion: Some(amb.suggestion()),
          });
        }
        resolved_annotations.push(ResolvedAnnotation {
          ann,
          line_idx: res.start_line,
          token_span: res.token_span,
        });
      }
      Err(err) => {
        metrics.anchor_errors.push(AnchorDiagnostic {
          path,
          message: err.message,
          suggestion: err.suggestion,
        });
      }
    }
  }

  // Resolve optional execution cursor (`▶` pointer decoupled from `focus`).
  let cursor_line = if let Some(cursor_anchor) = input.cursor {
    let path = format!("{}.cursor", input.path_prefix);
    match resolve_anchor(cursor_anchor, &plain_lines, input.line_start) {
      Ok(res) => {
        if let Some(amb) = res.ambiguity {
          metrics.anchor_warnings.push(AnchorDiagnostic {
            path,
            message: amb.message(),
            suggestion: Some(amb.suggestion()),
          });
        }
        Some(res.start_line)
      }
      Err(err) => {
        metrics.anchor_errors.push(AnchorDiagnostic {
          path,
          message: err.message,
          suggestion: err.suggestion,
        });
        None
      }
    }
  } else {
    None
  };

  // Resolve execution-trace value lenses (`values`).
  let mut resolved_values: Vec<ResolvedValueLens<'_>> = Vec::new();
  for (idx, lens) in input.values.iter().enumerate() {
    metrics.focus_tones.push(lens.tone);
    let path = format!("{}.values[{idx}].target", input.path_prefix);
    match resolve_anchor(&lens.target, &plain_lines, input.line_start) {
      Ok(res) => {
        if let Some(amb) = res.ambiguity {
          metrics.anchor_warnings.push(AnchorDiagnostic {
            path,
            message: amb.message(),
            suggestion: Some(amb.suggestion()),
          });
        }
        resolved_values.push(ResolvedValueLens {
          index: idx,
          lens,
          line_idx: res.start_line,
        });
      }
      Err(err) => {
        metrics.anchor_errors.push(AnchorDiagnostic {
          path,
          message: err.message,
          suggestion: err.suggestion,
        });
      }
    }
  }

  // Compute gutter width & usable code area.
  let max_line_no = input.line_start.saturating_add(line_count as u32);
  let digits = max_line_no
    .to_string()
    .len()
    .max(2)
    .max(step_overrides.min_gutter_digits.unwrap_or(0));
  let char_w = text_engine
    .measure_text(
      "0",
      FontRole::Code,
      font_size,
      FontStyle::default(),
      custom_font,
    )
    .max(font_size * 0.6);

  let is_split_pane = input.label.is_some();
  let show_line_numbers = doc.theme.line_numbers;
  let has_diff_gutter = !line_diff_kinds.is_empty() || step_overrides.reserve_diff_gutter;
  let has_cursor_gutter = cursor_line.is_some() || step_overrides.reserve_cursor_gutter;
  let cursor_pad = if has_cursor_gutter { 16.0 } else { 0.0 };
  let gutter_x = x + if is_split_pane { 10.0 } else { 14.0 } + cursor_pad;
  let gutter_width = if show_line_numbers {
    let base = (digits as f32) * char_w + if is_split_pane { 10.0 } else { 16.0 };
    if is_diff_pane {
      base + (digits as f32) * char_w + 30.0
    } else if has_diff_gutter {
      base + 24.0
    } else {
      base
    }
  } else if is_diff_pane || has_diff_gutter {
    28.0
  } else {
    8.0
  };

  let code_x = gutter_x + gutter_width + if is_split_pane { 6.0 } else { 12.0 };
  let right_pad = if is_split_pane { 14.0 } else { 22.0 };
  let code_max_width = (x + w - code_x - right_pad).max(120.0);
  let line_height = (font_size * 1.52).round().max(font_size + 6.0);
  let top_pad = 14.0;
  let bottom_pad = 16.0;

  cursor_y += top_pad;
  let mut rows: Vec<PaneRow> = Vec::new();
  let mut side_callouts: Vec<SideCalloutLayout> = Vec::new();
  let mut value_lenses: Vec<ValueLensLayout> = Vec::new();
  let mut focus_group_bounds: BTreeMap<usize, (f32, f32)> = BTreeMap::new(); // group_idx -> (top, bottom)

  let mut line_idx = 0usize;
  while line_idx < line_count {
    // Emit collapsed fold band for contiguous hidden lines.
    if hidden_labels.contains_key(&line_idx) {
      let fold_start = line_idx;
      let mut custom_label = hidden_labels.get(&line_idx).and_then(|l| l.clone());
      while line_idx < line_count && hidden_labels.contains_key(&line_idx) {
        if custom_label.is_none() {
          custom_label = hidden_labels.get(&line_idx).and_then(|l| l.clone());
        }
        line_idx += 1;
      }
      let hidden_count = line_idx - fold_start;
      let label = custom_label.unwrap_or_else(|| {
        if hidden_count == 1 {
          "··· 1 line hidden ···".to_string()
        } else {
          format!("··· {hidden_count} lines hidden ···")
        }
      });
      let fold_h = (line_height * 0.92).max(22.0);
      let fold_sz = (font_size * 0.78).clamp(11.0, 14.0);
      let fold_span = StyledSpan {
        text: label.clone(),
        color: theme.fold_fg,
        bg: None,
        style: FontStyle {
          bold: false,
          italic: true,
          underline: false,
        },
        byte_start: 0,
        byte_end: label.len(),
      };
      let shaped = text_engine.shape_spans(&[fold_span], FontRole::Ui, fold_sz, None, true, mode);
      rows.push(PaneRow::Fold(FoldRowLayout {
        y: cursor_y,
        height: fold_h,
        baseline_y: cursor_y + fold_h * 0.5 + fold_sz * 0.34,
        hidden_count,
        label,
        runs: shaped.runs,
        text_x: code_x + 8.0,
      }));
      cursor_y += fold_h;
      continue;
    }

    let hl_line = &input.lines[line_idx];
    let display_no = input
      .diff_rows
      .as_ref()
      .and_then(|dr| dr.get(line_idx).and_then(|r| r.new_line.or(r.old_line)))
      .unwrap_or(input.line_start + line_idx as u32);
    let old_no = input
      .diff_rows
      .as_ref()
      .and_then(|dr| dr.get(line_idx).and_then(|r| r.old_line));
    let new_no = input
      .diff_rows
      .as_ref()
      .and_then(|dr| dr.get(line_idx).and_then(|r| r.new_line));

    let focus_group_idx = focused_lines.get(&line_idx).copied();
    let row_opacity = if !focused_lines.is_empty() && focus_group_idx.is_none() {
      dim_opacity
    } else {
      1.0
    };
    let diff_kind = line_diff_kinds.get(&line_idx).copied();

    // Wrap long lines according to `canvas.wrap`.
    let wrapped_chunks: Vec<Vec<StyledSpan>> = match doc.canvas.wrap {
      WrapMode::None => vec![hl_line.spans.clone()],
      WrapMode::Auto => text_engine.wrap_spans(
        &hl_line.spans,
        FontRole::Code,
        font_size,
        custom_font,
        code_max_width,
        false,
      ),
      WrapMode::Hard => text_engine.wrap_spans(
        &hl_line.spans,
        FontRole::Code,
        font_size,
        custom_font,
        code_max_width,
        true,
      ),
    };

    let mut first_row_y = cursor_y;
    let mut first_row_w = 0.0f32;
    let mut last_row_y = cursor_y;
    let mut last_row_w = 0.0f32;
    let mut last_row_bottom = cursor_y;

    for (chunk_idx, chunk_spans) in wrapped_chunks.iter().enumerate() {
      let shaped = text_engine.shape_spans(
        chunk_spans,
        FontRole::Code,
        font_size,
        custom_font,
        doc.theme.ligatures,
        mode,
      );

      for hit in shaped.missing_glyphs {
        metrics.missing_glyphs.push(LineMissingGlyph {
          path: format!("{}.code", input.path_prefix),
          display_line: Some(display_no),
          hit,
        });
      }

      let overflow_px = (shaped.width - code_max_width).max(0.0);
      if overflow_px > 0.5 && doc.canvas.wrap == WrapMode::None {
        metrics.max_overflow_px = metrics.max_overflow_px.max(overflow_px);
        metrics.overflow_lines.push(OverflowHit {
          path: format!("{}.code", input.path_prefix),
          display_line: display_no,
          overflow_px,
        });
      }

      // Compute measured intraline word-diff highlight rectangles for this chunk.
      let mut word_highlights = Vec::new();
      if chunk_idx == 0
        && let Some(ref diff_rows) = input.diff_rows
        && let Some(drow) = diff_rows.get(line_idx)
      {
        for &(ws, we) in &drow.word_highlights {
          let (wx, ww) = text_engine.measure_byte_range(
            &hl_line.text,
            ws,
            we,
            FontRole::Code,
            font_size,
            custom_font,
          );
          if ww > 0.5 {
            word_highlights.push((code_x + wx, ww));
          }
        }
      }

      let row_y = cursor_y;
      let baseline_y = row_y + (line_height + font_size * 0.72) * 0.5;
      if chunk_idx == 0 {
        first_row_y = row_y;
        first_row_w = shaped.width;
      }
      last_row_y = row_y;
      last_row_w = shaped.width;
      last_row_bottom = row_y + line_height;

      if let Some(g_idx) = focus_group_idx {
        let entry = focus_group_bounds
          .entry(g_idx)
          .or_insert((row_y, row_y + line_height));
        entry.0 = entry.0.min(row_y);
        entry.1 = entry.1.max(row_y + line_height);
      }

      rows.push(PaneRow::Code(CodeRowLayout {
        source_line_idx: line_idx,
        display_line_no: if chunk_idx == 0 {
          if is_diff_pane {
            new_no
          } else {
            Some(display_no)
          }
        } else {
          None
        },
        old_line_no: if chunk_idx == 0 { old_no } else { None },
        is_continuation: chunk_idx > 0,
        y: row_y,
        height: line_height,
        baseline_y,
        diff_kind,
        word_highlights,
        focus_group_idx,
        opacity: row_opacity,
        runs: shaped.runs,
        measured_width: shaped.width,
        overflow_px,
      }));
      metrics.visible_code_lines += 1;
      cursor_y += line_height;
    }

    // Place execution-trace value lenses (`values`) at line end, or cleanly below long lines.
    let mut line_occupied_right = code_x + first_row_w;
    let has_focus_badge_here = focus_group_idx
      .and_then(|gi| focus_items.get(gi))
      .is_some_and(|fi| fi.badge.is_some());
    let inline_right_limit = if has_focus_badge_here {
      x + w - 48.0
    } else {
      x + w - 16.0
    };
    let mut inline_cursor_x = code_x + last_row_w + 18.0;
    let mut inline_connector_start = code_x + last_row_w + 6.0;

    for rv in resolved_values.iter().filter(|v| v.line_idx == line_idx) {
      let lens_text = rv.lens.text.trim();
      if lens_text.is_empty() {
        continue;
      }
      let val_sz = (font_size * 0.74).clamp(11.0, 15.5);
      let ink = theme.callout_label_fg(rv.lens.tone);
      let span = StyledSpan {
        text: lens_text.to_string(),
        color: ink,
        bg: None,
        style: FontStyle {
          bold: rv.lens.changed,
          italic: false,
          underline: false,
        },
        byte_start: 0,
        byte_end: lens_text.len(),
      };
      let shaped =
        text_engine.shape_spans(&[span], FontRole::Code, val_sz, custom_font, false, mode);
      for hit in shaped.missing_glyphs {
        metrics.missing_glyphs.push(LineMissingGlyph {
          path: format!("{}.values[{}].text", input.path_prefix, rv.index),
          display_line: Some(display_no),
          hit,
        });
      }
      let dot_slot = if rv.lens.changed { 13.0 } else { 0.0 };
      let pad_x = 9.0;
      let pill_w = shaped.width + pad_x * 2.0 + dot_slot;
      let pill_h = (val_sz + 8.0).clamp(20.0, (line_height - 2.0).max(20.0));

      if inline_cursor_x + pill_w <= inline_right_limit {
        let px = inline_cursor_x;
        let py = last_row_y + (line_height - pill_h) * 0.5;
        let conn = if px > inline_connector_start + 3.0 {
          Some((inline_connector_start, py + pill_h * 0.5, px - 3.0))
        } else {
          None
        };
        value_lenses.push(ValueLensLayout {
          source_line_idx: line_idx,
          text: lens_text.to_string(),
          tone: rv.lens.tone,
          changed: rv.lens.changed,
          inline: true,
          rect: Rect::new(px, py, pill_w, pill_h),
          text_x: px + pad_x + dot_slot,
          text_y: py + pill_h * 0.5 + val_sz * 0.34,
          runs: shaped.runs,
          connector: conn,
        });
        inline_cursor_x = px + pill_w + 8.0;
        inline_connector_start = px + pill_w + 2.0;
        line_occupied_right = line_occupied_right.max(px + pill_w);
      } else {
        // Long code line or narrow canvas: fold cleanly below the line with zero collision.
        let px = code_x + 12.0;
        let py = cursor_y + 4.0;
        let clamped_w = pill_w.min((code_max_width - 12.0).max(80.0));
        value_lenses.push(ValueLensLayout {
          source_line_idx: line_idx,
          text: lens_text.to_string(),
          tone: rv.lens.tone,
          changed: rv.lens.changed,
          inline: false,
          rect: Rect::new(px, py, clamped_w, pill_h),
          text_x: px + pad_x + dot_slot,
          text_y: py + pill_h * 0.5 + val_sz * 0.34,
          runs: shaped.runs,
          connector: None,
        });
        cursor_y = py + pill_h + 6.0;
        if let Some(g_idx) = focus_group_idx
          && let Some(entry) = focus_group_bounds.get_mut(&g_idx)
        {
          entry.1 = entry.1.max(py + pill_h + 2.0);
        }
      }
    }

    // Place any inline token annotations targeting this line.
    for resolved in resolved_annotations
      .iter()
      .filter(|a| a.line_idx == line_idx)
    {
      let ann = resolved.ann;
      let ov = overrides.annotations.get(&ann.id);
      let effective_placement = ov.and_then(|o| o.placement).unwrap_or(ann.placement);
      let (dx, dy) = ov.map_or((0.0, 0.0), |o| (o.dx, o.dy));

      let (tok_x, tok_w) = if let Some((bs, be)) = resolved.token_span {
        let (rx, rw) = text_engine.measure_byte_range(
          &hl_line.text,
          bs,
          be,
          FontRole::Code,
          font_size,
          custom_font,
        );
        (code_x + rx, rw.max(12.0))
      } else {
        (code_x, first_row_w.clamp(24.0, code_max_width))
      };

      let right_space = (x + w - 16.0) - (line_occupied_right + 24.0);
      let use_right = match effective_placement {
        AnnotationPlacement::Right => true,
        AnnotationPlacement::Below => false,
        AnnotationPlacement::Auto => right_space >= 240.0 && input.label.is_none(),
      };

      if use_right {
        let callout = build_side_callout(
          ann.id.clone(),
          true,
          ann.tone,
          None,
          &ann.label,
          tok_x,
          first_row_y,
          tok_w,
          line_occupied_right,
          (line_occupied_right + 26.0).min(x + w - 180.0),
          (x + w - 16.0) - (line_occupied_right + 26.0).min(x + w - 180.0),
          dx,
          dy,
          font_size,
          theme,
          text_engine,
          mode,
          &side_callouts,
        );
        side_callouts.push(callout);
      } else {
        let callout = build_inline_callout(
          ann.id.clone(),
          true,
          ann.tone,
          None,
          &ann.label,
          tok_x,
          tok_w,
          first_row_y,
          last_row_bottom - first_row_y,
          code_x,
          code_max_width,
          cursor_y + 7.0,
          dx,
          dy,
          font_size,
          theme,
          text_engine,
          mode,
        );
        cursor_y = callout.pill_rect.bottom() + 8.0;
        rows.push(PaneRow::InlineCallout(callout));
      }
    }

    // If this line is the LAST line of a FocusItem with an inline `label`, place the focus label.
    for item in &focus_items {
      if item.end_line != line_idx {
        continue;
      }
      let Some(label_text) = item.label.filter(|s| !s.trim().is_empty()) else {
        continue;
      };
      let ov = lookup_focus_override(overrides, input.scope_prefix.as_deref(), item);
      let (dx, dy) = ov.map_or((0.0, 0.0), |o| (o.dx, o.dy));
      let base_key = item
        .badge
        .clone()
        .unwrap_or_else(|| format!("item:{}", item.item_idx));
      let key = match input.scope_prefix.as_deref() {
        Some(prefix) => format!("{prefix}:{base_key}"),
        None => base_key,
      };
      let focus_callout_gap = if focus_mode == FocusMode::Popout {
        14.0
      } else {
        9.0
      };
      let callout = build_inline_callout(
        key,
        false,
        item.tone,
        item.badge.clone(),
        label_text,
        code_x,
        (first_row_w).clamp(32.0, code_max_width),
        first_row_y,
        last_row_bottom - first_row_y,
        code_x,
        code_max_width,
        cursor_y + focus_callout_gap,
        dx,
        dy,
        font_size,
        theme,
        text_engine,
        mode,
      );
      cursor_y = callout.pill_rect.bottom() + 11.0;
      rows.push(PaneRow::InlineCallout(callout));
    }

    line_idx += 1;
  }

  // Build FocusGroupLayout boxes covering each resolved FocusItem.
  let mut focus_groups = Vec::new();
  for (g_idx, item) in focus_items.iter().enumerate() {
    let Some(&(top_y, bot_y)) = focus_group_bounds.get(&g_idx) else {
      continue;
    };
    let rect = Rect::new(
      x + 4.0,
      top_y - 2.0,
      (w - 8.0).max(40.0),
      (bot_y - top_y) + 4.0,
    );
    let popout_scale = if focus_mode == FocusMode::Popout {
      1.035
    } else {
      1.0
    };

    let (badge_rect, badge_runs, badge_y) = if let Some(ref btext) = item.badge {
      let pal = theme.tone(item.tone);
      let b_sz = (font_size * 0.68).clamp(11.0, 14.5);
      let b_span = StyledSpan {
        text: btext.clone(),
        color: pal.badge_fg,
        bg: None,
        style: FontStyle {
          bold: true,
          italic: false,
          underline: false,
        },
        byte_start: 0,
        byte_end: btext.len(),
      };
      let shaped = text_engine.shape_spans(&[b_span], FontRole::Ui, b_sz, None, true, mode);
      let bw = (shaped.width + 12.0).max(22.0);
      let bh = 22.0;
      let bx = rect.right() - bw - 10.0;
      let by = rect.y + ((rect.h - bh) * 0.5).clamp(2.0, 8.0);
      (
        Some(Rect::new(bx, by, bw, bh)),
        shaped.runs,
        by + bh * 0.5 + b_sz * 0.34,
      )
    } else {
      (None, Vec::new(), rect.y)
    };

    focus_groups.push(FocusGroupLayout {
      item_index: item.item_idx,
      mode: focus_mode,
      tone: item.tone,
      badge: item.pretty_badge.clone(),
      rect,
      popout_scale,
      badge_rect,
      badge_runs,
      badge_y,
    });
  }

  // Audit geometric collisions among callouts, value lenses, and code text.
  detect_pane_collisions(
    &input.path_prefix,
    code_x,
    &rows,
    &side_callouts,
    &value_lenses,
    metrics,
  );

  // Ensure pane height covers all rows AND any vertically stacked side callouts.
  let max_side_bottom = side_callouts
    .iter()
    .map(|c| c.box_rect.bottom())
    .fold(cursor_y, f32::max);
  let pane_bottom = cursor_y.max(max_side_bottom) + bottom_pad;

  PaneLayout {
    path_prefix: input.path_prefix.clone(),
    rect: Rect::new(x, y, w, (pane_bottom - y).max(48.0)),
    header,
    gutter_x,
    gutter_width,
    show_line_numbers,
    is_diff_pane,
    code_x,
    code_max_width,
    font_size,
    line_height,
    rows,
    focus_groups,
    side_callouts,
    value_lenses,
    cursor_line,
  }
}

fn estimate_pane_code_width_needed(
  input: &PaneInput<'_>,
  doc: &Document,
  font_size: f32,
  custom_font: Option<&str>,
  text_engine: &mut TextEngine,
) -> f32 {
  let max_line_w = input
    .lines
    .iter()
    .map(|l| {
      text_engine.measure_text(
        &l.text,
        FontRole::Code,
        font_size,
        FontStyle::default(),
        custom_font,
      )
    })
    .fold(0.0f32, f32::max);
  let gutter_est = if doc.theme.line_numbers { 64.0 } else { 24.0 }
    + if input.cursor.is_some() { 16.0 } else { 0.0 };
  // Value Lenses auto-drop below long lines in `layout_pane`, so only measure actual code lines
  // here to avoid forcing a landscape side-by-side visual dock prematurely to `Bottom`.
  gutter_est + max_line_w + 36.0
}

fn record_visual_tones(panel: &VisualPanel, tones: &mut Vec<Tone>) {
  for widget in &panel.items {
    match widget {
      VisualWidget::Array(arr) => {
        for ptr in &arr.pointers {
          tones.push(ptr.tone);
        }
        for range in &arr.ranges {
          tones.push(range.tone);
        }
        for hl in &arr.highlights {
          tones.push(hl.tone);
        }
      }
      VisualWidget::Matrix(mat) => {
        tones.push(mat.tone);
        for hl in &mat.highlights {
          tones.push(hl.tone);
        }
      }
      VisualWidget::Stack(st) => tones.push(st.tone),
      VisualWidget::Queue(q) => tones.push(q.tone),
      VisualWidget::Map(mp) => {
        for entry in &mp.entries {
          if let Some(tone) = entry.tone {
            tones.push(tone);
          }
        }
      }
      VisualWidget::List(list) => {
        for ptr in &list.pointers {
          tones.push(ptr.tone);
        }
        for hl in &list.highlights {
          tones.push(hl.tone);
        }
      }
      VisualWidget::Tree(tree) => {
        tones.push(tree.tone);
        for ptr in &tree.pointers {
          tones.push(ptr.tone);
        }
        for hl in &tree.highlights {
          tones.push(hl.tone);
        }
      }
      VisualWidget::Graph(graph) => {
        for node in &graph.nodes {
          if let Some(tone) = node.tone {
            tones.push(tone);
          }
        }
        for edge in &graph.edges {
          if let Some(tone) = edge.tone {
            tones.push(tone);
          }
        }
        for ptr in &graph.pointers {
          tones.push(ptr.tone);
        }
      }
    }
  }
}

fn lookup_focus_override<'a>(
  overrides: &'a Overrides,
  scope: Option<&str>,
  item: &ResolvedFocusItem<'_>,
) -> Option<&'a crate::ir::OffsetOverride> {
  if let Some(badge) = item.badge.as_deref() {
    if let Some(prefix) = scope
      && let Some(ov) = overrides.focus_labels.get(&format!("{prefix}:{badge}"))
    {
      return Some(ov);
    }
    if let Some(ov) = overrides.focus_labels.get(badge) {
      return Some(ov);
    }
  }
  let idx_key = format!("item:{}", item.item_idx);
  if let Some(prefix) = scope
    && let Some(ov) = overrides.focus_labels.get(&format!("{prefix}:{idx_key}"))
  {
    return Some(ov);
  }
  overrides.focus_labels.get(&idx_key)
}

#[allow(clippy::too_many_arguments)]
fn build_inline_callout(
  key: String,
  is_annotation: bool,
  tone: Tone,
  badge: Option<String>,
  label: &str,
  anchor_x: f32,
  anchor_w: f32,
  anchor_row_y: f32,
  anchor_row_h: f32,
  code_x: f32,
  code_max_width: f32,
  top_y: f32,
  dx: f32,
  dy: f32,
  code_font_size: f32,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
) -> InlineCalloutRowLayout {
  let pal = theme.tone(tone);
  let label_sz = (code_font_size * 0.76).clamp(11.5, 16.0);
  let label_lh = (label_sz * 1.42).round().max(label_sz + 4.0);
  let pad_x = 12.0;
  let pad_y = 6.0;
  let badge_slot = if badge.is_some() { 26.0 } else { 0.0 };
  let max_text_w = (code_max_width - pad_x * 2.0 - badge_slot - 8.0).max(120.0);

  let label_fg = theme.callout_label_fg(tone);
  let span = StyledSpan {
    text: label.to_string(),
    color: label_fg,
    bg: None,
    style: FontStyle {
      bold: false,
      italic: false,
      underline: false,
    },
    byte_start: 0,
    byte_end: label.len(),
  };
  let wrapped = text_engine.wrap_spans(&[span], FontRole::Ui, label_sz, None, max_text_w, false);
  let mut shaped_lines = Vec::with_capacity(wrapped.len());
  let mut max_w = 0.0f32;
  for chunk in &wrapped {
    let sl = text_engine.shape_spans(chunk, FontRole::Ui, label_sz, None, true, mode);
    max_w = max_w.max(sl.width);
    shaped_lines.push(sl);
  }

  let pill_w = (max_w + pad_x * 2.0 + badge_slot).min(code_max_width);
  let pill_h = (shaped_lines.len() as f32) * label_lh + pad_y * 2.0;

  // Align pill left near anchor_x while keeping it cleanly inside [code_x, code_x + code_max_width].
  let ideal_x = anchor_x.min(code_x + code_max_width - pill_w).max(code_x);
  let pill_rect = Rect::new(ideal_x + dx, top_y + dy, pill_w, pill_h);

  let (badge_rect, badge_runs, badge_y) = if let Some(ref btext) = badge {
    let b_sz = (label_sz * 0.92).clamp(11.0, 14.0);
    let b_span = StyledSpan {
      text: btext.clone(),
      color: pal.badge_fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: btext.len(),
    };
    let shaped = text_engine.shape_spans(&[b_span], FontRole::Ui, b_sz, None, true, mode);
    let bw = (shaped.width + 8.0).max(20.0);
    let bh = 20.0;
    let bx = pill_rect.x + 8.0;
    let by = pill_rect.y + (pill_rect.h - bh) * 0.5;
    (
      Some(Rect::new(bx, by, bw, bh)),
      shaped.runs,
      by + bh * 0.5 + b_sz * 0.34,
    )
  } else {
    (None, Vec::new(), pill_rect.y)
  };

  InlineCalloutRowLayout {
    key,
    is_annotation,
    tone,
    badge,
    anchor_x,
    anchor_w,
    anchor_row_y,
    anchor_row_h,
    pill_rect,
    text_x: pill_rect.x + pad_x + badge_slot,
    text_y: pill_rect.y + pad_y + label_sz * 0.88,
    line_height: label_lh,
    text_lines: shaped_lines,
    badge_rect,
    badge_runs,
    badge_y,
  }
}

#[allow(clippy::too_many_arguments)]
fn build_side_callout(
  key: String,
  is_annotation: bool,
  tone: Tone,
  badge: Option<String>,
  label: &str,
  anchor_x: f32,
  anchor_y: f32,
  anchor_w: f32,
  code_end_x: f32,
  box_x: f32,
  avail_w: f32,
  dx: f32,
  dy: f32,
  code_font_size: f32,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  existing: &[SideCalloutLayout],
) -> SideCalloutLayout {
  let label_sz = (code_font_size * 0.74).clamp(11.5, 15.0);
  let label_lh = (label_sz * 1.38).round().max(label_sz + 4.0);
  let pad_x = 10.0;
  let pad_y = 6.0;
  let max_w = (avail_w - pad_x * 2.0).max(120.0);

  let label_fg = theme.callout_label_fg(tone);
  let span = StyledSpan {
    text: label.to_string(),
    color: label_fg,
    bg: None,
    style: FontStyle::default(),
    byte_start: 0,
    byte_end: label.len(),
  };
  let wrapped = text_engine.wrap_spans(&[span], FontRole::Ui, label_sz, None, max_w, false);
  let mut shaped_lines = Vec::with_capacity(wrapped.len());
  let mut text_w = 0.0f32;
  for chunk in &wrapped {
    let sl = text_engine.shape_spans(chunk, FontRole::Ui, label_sz, None, true, mode);
    text_w = text_w.max(sl.width);
    shaped_lines.push(sl);
  }

  let box_w = (text_w + pad_x * 2.0).min(avail_w.max(140.0));
  let box_h = (shaped_lines.len() as f32) * label_lh + pad_y * 2.0;

  // Auto-stack below existing side callouts when dx/dy are zero.
  let mut box_y = anchor_y - 2.0;
  if dx.abs() < 0.01 && dy.abs() < 0.01 {
    for prev in existing {
      let candidate = Rect::new(box_x, box_y, box_w, box_h);
      if candidate.intersects(prev.box_rect) {
        box_y = prev.box_rect.bottom() + 6.0;
      }
    }
  }

  let box_rect = Rect::new(box_x + dx, box_y + dy, box_w, box_h);
  SideCalloutLayout {
    key,
    is_annotation,
    tone,
    badge,
    anchor_x,
    anchor_y,
    anchor_w,
    code_end_x,
    box_rect,
    text_x: box_rect.x + pad_x,
    text_y: box_rect.y + pad_y + label_sz * 0.88,
    line_height: label_lh,
    text_lines: shaped_lines,
    badge_rect: None,
    badge_runs: Vec::new(),
    badge_y: box_rect.y,
  }
}

fn detect_pane_collisions(
  path_prefix: &str,
  code_x: f32,
  rows: &[PaneRow],
  side_callouts: &[SideCalloutLayout],
  value_lenses: &[ValueLensLayout],
  metrics: &mut LayoutMetrics,
) {
  let mut code_boxes: Vec<(String, Rect)> = Vec::new();
  let mut callout_boxes: Vec<(String, Rect)> = Vec::new();

  for row in rows {
    match row {
      PaneRow::Code(c) if c.measured_width > 0.5 => {
        let label = c.display_line_no.map_or_else(
          || format!("row@{}", c.source_line_idx + 1),
          |n| format!("L{n}"),
        );
        code_boxes.push((label, Rect::new(code_x, c.y, c.measured_width, c.height)));
      }
      PaneRow::InlineCallout(ic) => {
        callout_boxes.push((ic.key.clone(), ic.pill_rect));
      }
      _ => {}
    }
  }
  for sc in side_callouts {
    callout_boxes.push((sc.key.clone(), sc.box_rect));
  }
  for (idx, vl) in value_lenses.iter().enumerate() {
    callout_boxes.push((format!("value[{idx}]"), vl.rect));
  }

  // Pairwise callout-callout collision check.
  for i in 0..callout_boxes.len() {
    for j in (i + 1)..callout_boxes.len() {
      if callout_boxes[i].1.intersects(callout_boxes[j].1) {
        metrics.annotation_collisions.push(CollisionHit {
          path: format!("{path_prefix}.annotations"),
          label_a: callout_boxes[i].0.clone(),
          label_b: callout_boxes[j].0.clone(),
        });
      }
    }
    // Callout vs code text collision check.
    for (code_label, code_rect) in &code_boxes {
      if callout_boxes[i].1.intersects(*code_rect) {
        metrics.annotation_collisions.push(CollisionHit {
          path: format!("{path_prefix}.annotations"),
          label_a: callout_boxes[i].0.clone(),
          label_b: code_label.clone(),
        });
        break;
      }
    }
  }
}

#[allow(clippy::too_many_arguments)]
fn layout_terminal(
  dock: &TerminalDock,
  theme: &ResolvedTheme,
  x: f32,
  y: f32,
  w: f32,
  font_size: f32,
  tab_size: u8,
  custom_font: Option<&str>,
  ligatures: bool,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> TerminalLayout {
  let line_height = (font_size * 1.48).round().max(font_size + 5.0);
  let pad_x = 18.0;
  let pad_y = 12.0;
  let mut cursor_y = y + pad_y;

  let mut command_y = None;
  let mut command_runs = Vec::new();
  if let Some(cmd) = dock.command.as_deref().filter(|s| !s.trim().is_empty()) {
    let prompt_span = StyledSpan {
      text: "$ ".to_string(),
      color: theme.tone(Tone::Success).stroke,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: 2,
    };
    let cmd_span = StyledSpan {
      text: cmd.to_string(),
      color: theme.title_fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 2,
      byte_end: 2 + cmd.len(),
    };
    let shaped = text_engine.shape_spans(
      &[prompt_span, cmd_span],
      FontRole::Code,
      font_size,
      custom_font,
      ligatures,
      mode,
    );
    for hit in shaped.missing_glyphs {
      metrics.missing_glyphs.push(LineMissingGlyph {
        path: "card.terminal.command".to_string(),
        display_line: None,
        hit,
      });
    }
    command_y = Some(cursor_y + font_size * 0.9);
    command_runs = shaped.runs;
    cursor_y += line_height;
  }

  let (exit_badge_rect, exit_badge_runs, exit_badge_y) = if let Some(code) = dock.exit_code {
    let (tone, text) = if code == 0 {
      (Tone::Success, "✓ exit 0".to_string())
    } else {
      (Tone::Danger, format!("✗ exit {code}"))
    };
    let pal = theme.tone(tone);
    let b_sz = (font_size * 0.82).clamp(10.5, 13.0);
    let span = StyledSpan {
      text,
      color: pal.badge_fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: 0,
    };
    let shaped = text_engine.shape_spans(&[span], FontRole::Ui, b_sz, None, true, mode);
    let bw = shaped.width + 14.0;
    let bh = 20.0;
    let bx = x + w - bw - 14.0;
    let by = y + pad_y - 2.0;
    (
      Some(Rect::new(bx, by, bw, bh)),
      shaped.runs,
      by + bh * 0.5 + b_sz * 0.34,
    )
  } else {
    (None, Vec::new(), y + pad_y)
  };

  let hl_output = if dock.ansi {
    highlight_ansi(&dock.output, theme, tab_size)
  } else {
    highlight_code(&dock.output, "text", theme, tab_size)
  };
  let max_term_w = (w - pad_x * 2.0).max(120.0);
  let mut output_lines = Vec::new();
  for line in &hl_output {
    let wrapped = text_engine.wrap_spans(
      &line.spans,
      FontRole::Code,
      font_size,
      custom_font,
      max_term_w,
      false,
    );
    for chunk in &wrapped {
      let shaped = text_engine.shape_spans(
        chunk,
        FontRole::Code,
        font_size,
        custom_font,
        ligatures,
        mode,
      );
      for hit in shaped.missing_glyphs {
        metrics.missing_glyphs.push(LineMissingGlyph {
          path: "card.terminal.output".to_string(),
          display_line: None,
          hit,
        });
      }
      let baseline_y = cursor_y + font_size * 0.9;
      output_lines.push((baseline_y, shaped.runs));
      cursor_y += line_height;
    }
  }

  let height = (cursor_y - y + pad_y * 0.8).max(40.0);
  TerminalLayout {
    rect: Rect::new(x, y, w, height),
    font_size,
    line_height,
    command_y,
    command_x: x + pad_x,
    command_runs,
    exit_code: dock.exit_code,
    exit_badge_rect,
    exit_badge_runs,
    exit_badge_y,
    output_lines,
    output_x: x + pad_x,
  }
}

/// Vertically shifts every coordinate inside a [`CardLayout`] by `dy` logical pixels.
pub fn shift_layout_y(layout: &mut CardLayout, dy: f32) {
  if let Some(ref mut h) = layout.header {
    h.rect.y += dy;
    for (ly, _) in &mut h.title_lines {
      *ly += dy;
    }
    for (ly, _) in &mut h.subtitle_lines {
      *ly += dy;
    }
    for badge in &mut h.badges {
      badge.rect.y += dy;
      badge.text_y += dy;
    }
  }
  if let Some(ref mut pb) = layout.progress_badge {
    pb.rect.y += dy;
    pb.text_y += dy;
  }
  if let Some(ref mut cov) = layout.cover {
    cov.accent_bar_rect.y += dy;
    if let Some(ref mut er) = cov.eyebrow_rect {
      er.y += dy;
    }
    cov.eyebrow_y += dy;
    for (ly, _) in &mut cov.title_lines {
      *ly += dy;
    }
    cov.divider_rect.y += dy;
    for (ly, _) in &mut cov.subtitle_lines {
      *ly += dy;
    }
    for tag in &mut cov.tags {
      tag.rect.y += dy;
      tag.text_y += dy;
    }
  }
  layout.card_rect.y += dy;
  layout.chrome.rect.y += dy;
  layout.chrome.filename_y += dy;
  for tab in &mut layout.chrome.tabs {
    tab.rect.y += dy;
    tab.text_y += dy;
  }
  layout.chrome.language_y += dy;
  if let Some(ref mut lr) = layout.chrome.language_rect {
    lr.y += dy;
  }
  for pane in &mut layout.panes {
    pane.rect.y += dy;
    if let Some(ref mut ph) = pane.header {
      ph.rect.y += dy;
      ph.text_y += dy;
    }
    for row in &mut pane.rows {
      match row {
        PaneRow::Code(c) => {
          c.y += dy;
          c.baseline_y += dy;
        }
        PaneRow::Fold(f) => {
          f.y += dy;
          f.baseline_y += dy;
        }
        PaneRow::InlineCallout(ic) => {
          ic.anchor_row_y += dy;
          ic.pill_rect.y += dy;
          ic.text_y += dy;
          if let Some(ref mut br) = ic.badge_rect {
            br.y += dy;
          }
          ic.badge_y += dy;
        }
      }
    }
    for fg in &mut pane.focus_groups {
      fg.rect.y += dy;
      if let Some(ref mut br) = fg.badge_rect {
        br.y += dy;
      }
      fg.badge_y += dy;
    }
    for sc in &mut pane.side_callouts {
      sc.anchor_y += dy;
      sc.box_rect.y += dy;
      sc.text_y += dy;
      if let Some(ref mut br) = sc.badge_rect {
        br.y += dy;
      }
      sc.badge_y += dy;
    }
    for vl in &mut pane.value_lenses {
      vl.rect.y += dy;
      vl.text_y += dy;
      if let Some((_, ref mut cy, _)) = vl.connector {
        *cy += dy;
      }
    }
  }
  if let Some(ref mut vis) = layout.visual {
    shift_visual_layout_y(vis, dy);
  }
  if let Some(ref mut term) = layout.terminal {
    term.rect.y += dy;
    if let Some(ref mut cy) = term.command_y {
      *cy += dy;
    }
    if let Some(ref mut eb) = term.exit_badge_rect {
      eb.y += dy;
    }
    term.exit_badge_y += dy;
    for (ly, _) in &mut term.output_lines {
      *ly += dy;
    }
  }
  if let Some(ref mut cap) = layout.caption {
    cap.y += dy;
  }
  if let Some(ref mut wm) = layout.watermark {
    wm.y += dy;
  }
}

/// Helper to create a [`SingleCard`] view from a document's first/only pane if needed.
#[must_use]
pub fn card_is_single_or_diff(card: &Card) -> Option<(&str, Option<&SingleCard>)> {
  match card {
    Card::Single(s) => Some((&s.language, Some(s))),
    Card::Diff(d) => Some((&d.language, None)),
    Card::Split(_) | Card::Sequence(_) => None,
  }
}

/// Helper to check whether `SplitCard` layout is valid (`ratio` in range).
#[must_use]
pub fn is_valid_split_ratio(split: &SplitCard) -> bool {
  (0.25..=0.75).contains(&split.ratio)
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

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn lays_out_all_four_golden_fixtures_without_anchor_errors_or_collisions() {
    let mut engine = TextEngine::with_default_fonts();
    let cases = [
      ("ppt", FIXTURE_PPT, 1usize),
      ("pdf", FIXTURE_PDF, 2usize),
      ("diff", FIXTURE_DIFF, 1usize),
      ("video", FIXTURE_VIDEO, 1usize),
    ];

    for (name, raw, expected_panes) in cases {
      let doc = Document::parse(raw).expect("parse fixture");
      let layout =
        layout_document(&doc, &mut engine, TextRenderMode::UsvgExact).expect("layout fixture");
      assert_eq!(layout.panes.len(), expected_panes, "{name} pane count");
      assert!(
        layout.metrics.anchor_errors.is_empty(),
        "{name} unexpected anchor errors: {:?}",
        layout.metrics.anchor_errors
      );
      assert!(
        layout.metrics.annotation_collisions.is_empty(),
        "{name} unexpected collisions: {:?}",
        layout.metrics.annotation_collisions
      );
      assert!(
        layout.metrics.missing_glyphs.is_empty(),
        "{name} unexpected missing glyphs: {:?}",
        layout.metrics.missing_glyphs
      );
      assert!(
        layout.effective_font_size >= layout.min_font_size,
        "{name} font size {:.1} < min {:.1}",
        layout.effective_font_size,
        layout.min_font_size
      );
    }
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn context_lines_auto_folds_distant_lines_and_preserves_focus_groups() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_PDF).expect("parse pdf fixture");
    let layout = layout_document(&doc, &mut engine, TextRenderMode::UsvgExact).expect("layout");
    assert_eq!(layout.panes.len(), 2);

    // Both panes have `focus.mode: box` and `context_lines: 2`, so early `use anyhow` lines fold!
    for pane in &layout.panes {
      assert!(
        pane.rows.iter().any(|r| matches!(r, PaneRow::Fold(_))),
        "expected context_lines fold row in pane {}",
        pane.path_prefix
      );
      assert_eq!(pane.focus_groups.len(), 1);
      assert_eq!(pane.focus_groups[0].mode, FocusMode::Box);
    }
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn multi_group_spotlight_dims_non_focus_and_places_badges_and_callouts() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_PPT).expect("parse ppt fixture");
    let layout = layout_document(&doc, &mut engine, TextRenderMode::UsvgExact).expect("layout");
    let pane = &layout.panes[0];

    assert_eq!(pane.focus_groups.len(), 2);
    assert_eq!(pane.focus_groups[0].badge.as_deref(), Some("①"));
    assert_eq!(pane.focus_groups[1].badge.as_deref(), Some("②"));

    let dimmed_count = pane
      .rows
      .iter()
      .filter(|r| matches!(r, PaneRow::Code(c) if c.opacity < 0.99))
      .count();
    assert!(dimmed_count >= 2, "expected non-focus lines to be dimmed");

    let callout_count = pane
      .rows
      .iter()
      .filter(|r| matches!(r, PaneRow::InlineCallout(_)))
      .count();
    assert_eq!(
      callout_count, 3,
      "expected 1 annotation + 2 focus labels placed cleanly inline"
    );

    // Focus label callout #1 (below focus group 0) must leave room for its 5px upward
    // pointer triangle below the focus band and clear breathing space before focus group 1.
    let fg0 = &pane.focus_groups[0];
    let fg1 = &pane.focus_groups[1];
    let fg0_label = pane
      .rows
      .iter()
      .find_map(|r| match r {
        PaneRow::InlineCallout(ic) if !ic.is_annotation && ic.badge.as_deref() == Some("1") => {
          Some(ic)
        }
        _ => None,
      })
      .expect("focus label 1 present");
    assert!(
      fg0_label.pill_rect.y - 5.0 >= fg0.rect.bottom() + 1.0,
      "focus label pointer must stay cleanly below focus group bottom (pill_y={}, fg0_bottom={})",
      fg0_label.pill_rect.y,
      fg0.rect.bottom()
    );
    assert!(
      fg1.rect.y >= fg0_label.pill_rect.bottom() + 8.0,
      "next focus group must have breathing room below preceding callout (fg1_y={}, pill_bottom={})",
      fg1.rect.y,
      fg0_label.pill_rect.bottom()
    );
    assert!(layout.terminal.is_some());
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn detects_annotation_collision_when_override_shifts_callout_onto_code() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse ppt fixture");
    doc.overrides.annotations.insert(
      "snapshot_copy".to_string(),
      AnnotationOverride {
        dx: 0.0,
        dy: -36.0,
        placement: Some(AnnotationPlacement::Below),
      },
    );
    let layout = layout_document(&doc, &mut engine, TextRenderMode::UsvgExact).expect("layout");
    assert!(
      !layout.metrics.annotation_collisions.is_empty(),
      "expected shifted annotation colliding with code line to be detected"
    );
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn sequence_step_two_inherits_code_and_uses_popout_focus() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse video fixture");

    let step1 =
      layout_document_step(&doc, 1, &mut engine, TextRenderMode::UsvgExact).expect("step 1");
    assert_eq!(step1.panes[0].focus_groups[0].mode, FocusMode::Popout);
    assert!(step1.panes[0].focus_groups[0].popout_scale > 1.0);
    // Popout overlay expands +4px below `fg.rect.bottom()`; its focus label pointer must clear it.
    let popout_fg = &step1.panes[0].focus_groups[0];
    let popout_label = step1.panes[0]
      .rows
      .iter()
      .find_map(|r| match r {
        PaneRow::InlineCallout(ic) if !ic.is_annotation => Some(ic),
        _ => None,
      })
      .expect("popout focus label present");
    assert!(
      popout_label.pill_rect.y - 5.0 >= popout_fg.rect.bottom() + 4.0 + 1.0,
      "popout focus label pointer must clear the elevated +4px popout frame"
    );

    let step2 =
      layout_document_step(&doc, 2, &mut engine, TextRenderMode::UsvgExact).expect("step 2");
    assert!(step2.metrics.anchor_errors.is_empty());
    assert_eq!(step2.panes[0].focus_groups.len(), 2);
    assert!(step2.terminal.is_some());
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn value_lenses_place_inline_on_short_lines_and_fold_below_long_lines_without_collision() {
    let yaml = r#"version: "0.1"
meta:
  slug: "value-lens-layout"
  title: "Value Lens Auto-Placement"
canvas:
  preset: "ppt-half"
card:
  kind: "single"
  filename: "src/trace.rs"
  language: "rust"
  code: |
    let x = 1;
    let total_accumulated_sum = compute_running_window(left, right);
  values:
    - target: { match: "let x = 1;" }
      text: "x = 1"
      tone: "info"
    - target: { match: "let total_accumulated_sum" }
      text: "left = 2, right = 5 · total_accumulated_sum = 42"
      tone: "success"
      changed: true
"#;
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::from_yaml(yaml).expect("parse value lens yaml");
    let layout = layout_document(&doc, &mut engine, TextRenderMode::UsvgExact).expect("layout");
    let pane = &layout.panes[0];

    assert_eq!(pane.value_lenses.len(), 2);
    assert!(
      pane.value_lenses[0].inline,
      "short line value lens should sit inline at line end"
    );
    assert!(
      !pane.value_lenses[1].inline,
      "long line value lens on narrow ppt-half canvas should fold cleanly below line"
    );
    assert!(
      layout.metrics.annotation_collisions.is_empty(),
      "expected 0 collisions, got: {:?}",
      layout.metrics.annotation_collisions
    );
  }
}
