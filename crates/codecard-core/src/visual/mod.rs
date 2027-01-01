//! Pure-Rust deterministic layout and zero-`<foreignObject>` SVG painter for
//! declarative algorithm data-structure panels (`VisualPanel`: `array`, `matrix`,
//! `stack`, `queue`, `map`, `list`, `tree`, `graph`).
//!
//! Designed for publication-grade clarity across SVG, high-DPI transparent PNG,
//! 0-raster vector PDF, PPTX, 1080p Alpha video, and `< 3 MiB` WASM.

mod animate;
mod linear;
mod tree_graph;

pub(crate) use animate::emit_animated_visual_panel;
use linear::{
  emit_array, emit_list, emit_map, emit_matrix, emit_queue, emit_stack, layout_array, layout_list,
  layout_map, layout_matrix, layout_queue, layout_stack,
};
use tree_graph::{emit_graph, emit_tree, layout_graph, layout_tree};

use std::fmt::Write as _;

use crate::highlight::{FontStyle, StyledSpan};
use crate::ir::{
  GraphLayoutMode, MapEntry, MatrixCoord, PointerPosition, Tone, VisualArray, VisualGraph,
  VisualList, VisualMap, VisualMatrix, VisualPanel, VisualPlacement, VisualPointer, VisualQueue,
  VisualStack, VisualTree, VisualWidget,
};
use crate::layout::{LayoutMetrics, LineMissingGlyph, Rect};
use crate::render::{emit_text_runs, escape_xml};
use crate::text::{FontRole, ShapedRun, TextEngine, TextRenderMode};
use crate::theme::{Color, ResolvedTheme};

/// Effective resolved side where the visual dock sits inside the card frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VisualDockSide {
  Bottom,
  Right,
}

/// Complete laid-out algorithm data-structure panel ready for pure-vector SVG rendering
/// and cross-step Magic Move interpolation.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualPanelLayout {
  pub side: VisualDockSide,
  pub rect: Rect,
  pub title: Option<String>,
  pub title_x: f32,
  pub title_y: f32,
  pub title_runs: Vec<ShapedRun>,
  pub widgets: Vec<VisualWidgetLayout>,
  pub note_rect: Option<Rect>,
  pub note_x: f32,
  pub note_lines: Vec<(f32, Vec<ShapedRun>)>,
  pub surface_bg: Color,
}

/// Laid-out widget label header shared across all 6 widget kinds.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetLabelLayout {
  pub text: String,
  pub x: f32,
  pub y: f32,
  pub runs: Vec<ShapedRun>,
}

/// One laid-out named pointer badge (`L`, `R`, `mid`, `curr`) with anti-collision tier.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualPointerLayout {
  pub name: String,
  pub index: usize,
  pub tone: Tone,
  pub position: PointerPosition,
  pub tier: usize,
  pub pill_rect: Rect,
  pub text_x: f32,
  pub text_y: f32,
  pub runs: Vec<ShapedRun>,
  /// Target cell center X and edge Y where the pointer arrowhead lands.
  pub target_x: f32,
  pub target_y: f32,
  /// Stem start Y on the pill edge facing the target cell.
  pub stem_y: f32,
}

/// One laid-out contiguous array window/range bracket (`[start..=end]`).
#[derive(Debug, Clone, PartialEq)]
pub struct VisualRangeLayout {
  pub start: usize,
  pub end: usize,
  pub label: Option<String>,
  pub tone: Tone,
  /// Subtle highlight band enclosing `[start..=end]` cells.
  pub band_rect: Rect,
  /// Bracket horizontal span `(x1, x2, y)`.
  pub bracket_x1: f32,
  pub bracket_x2: f32,
  pub bracket_y: f32,
  pub label_rect: Option<Rect>,
  pub label_x: f32,
  pub label_y: f32,
  pub label_runs: Vec<ShapedRun>,
}

/// One laid-out cell inside an array, stack, queue, or linked-list widget.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualCellLayout {
  pub index: usize,
  pub value: String,
  pub rect: Rect,
  pub text_x: f32,
  pub text_y: f32,
  pub runs: Vec<ShapedRun>,
  pub tone: Option<Tone>,
  pub changed: bool,
  pub dimmed: bool,
  pub index_x: Option<f32>,
  pub index_y: Option<f32>,
  pub index_runs: Vec<ShapedRun>,
}

/// One laid-out cell inside a 2D DP / grid matrix.
#[derive(Debug, Clone, PartialEq)]
pub struct MatrixCellLayout {
  pub row: usize,
  pub col: usize,
  pub value: String,
  pub rect: Rect,
  pub text_x: f32,
  pub text_y: f32,
  pub runs: Vec<ShapedRun>,
  pub tone: Option<Tone>,
  pub is_active: bool,
  pub is_source: bool,
  pub changed: bool,
  pub dimmed: bool,
}

/// Pure-vector dependency arrow connecting a DP source cell to the active cell.
#[derive(Debug, Clone, PartialEq)]
pub struct MatrixArrowLayout {
  pub from: MatrixCoord,
  pub to: MatrixCoord,
  pub start_x: f32,
  pub start_y: f32,
  pub ctrl_x: f32,
  pub ctrl_y: f32,
  pub end_x: f32,
  pub end_y: f32,
  pub tone: Tone,
}

/// One laid-out key-value capsule inside a [`VisualMapLayout`].
#[derive(Debug, Clone, PartialEq)]
pub struct MapEntryLayout {
  pub key: String,
  pub value: String,
  pub rect: Rect,
  pub split_x: f32,
  pub key_x: f32,
  pub key_y: f32,
  pub key_runs: Vec<ShapedRun>,
  pub val_x: f32,
  pub val_y: f32,
  pub val_runs: Vec<ShapedRun>,
  pub tone: Option<Tone>,
  pub changed: bool,
  pub dimmed: bool,
}

/// Laid-out 1D array widget.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualArrayLayout {
  pub label: Option<WidgetLabelLayout>,
  pub rect: Rect,
  pub cells: Vec<VisualCellLayout>,
  pub pointers: Vec<VisualPointerLayout>,
  pub ranges: Vec<VisualRangeLayout>,
  pub empty_runs: Vec<ShapedRun>,
  pub empty_x: f32,
  pub empty_y: f32,
}

/// Laid-out 2D DP / grid matrix widget.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualMatrixLayout {
  pub label: Option<WidgetLabelLayout>,
  pub rect: Rect,
  pub tone: Tone,
  pub col_headers: Vec<(f32, f32, Vec<ShapedRun>)>,
  pub row_headers: Vec<(f32, f32, Vec<ShapedRun>)>,
  pub cells: Vec<MatrixCellLayout>,
  pub arrows: Vec<MatrixArrowLayout>,
}

/// Laid-out LIFO stack strip widget.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualStackLayout {
  pub label: Option<WidgetLabelLayout>,
  pub rect: Rect,
  pub container_rect: Rect,
  pub tone: Tone,
  pub cells: Vec<VisualCellLayout>,
  pub top_badge_rect: Option<Rect>,
  pub top_badge_x: f32,
  pub top_badge_y: f32,
  pub top_badge_runs: Vec<ShapedRun>,
  pub empty_runs: Vec<ShapedRun>,
  pub empty_x: f32,
  pub empty_y: f32,
}

/// Laid-out FIFO queue / deque strip widget.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualQueueLayout {
  pub label: Option<WidgetLabelLayout>,
  pub rect: Rect,
  pub container_rect: Rect,
  pub tone: Tone,
  pub cells: Vec<VisualCellLayout>,
  pub front_badge_rect: Option<Rect>,
  pub front_badge_x: f32,
  pub front_badge_y: f32,
  pub front_badge_runs: Vec<ShapedRun>,
  pub back_badge_rect: Option<Rect>,
  pub back_badge_x: f32,
  pub back_badge_y: f32,
  pub back_badge_runs: Vec<ShapedRun>,
  pub empty_runs: Vec<ShapedRun>,
  pub empty_x: f32,
  pub empty_y: f32,
}

/// Laid-out hash map / frequency table capsule grid.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualMapLayout {
  pub label: Option<WidgetLabelLayout>,
  pub rect: Rect,
  pub entries: Vec<MapEntryLayout>,
  pub empty_runs: Vec<ShapedRun>,
  pub empty_x: f32,
  pub empty_y: f32,
}

/// Laid-out singly linked list chain widget.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualListLayout {
  pub label: Option<WidgetLabelLayout>,
  pub rect: Rect,
  pub nodes: Vec<VisualCellLayout>,
  /// Connector arrows `(x1, y, x2)` between consecutive nodes (and to `null`).
  pub links: Vec<(f32, f32, f32)>,
  pub null_rect: Option<Rect>,
  pub null_x: f32,
  pub null_y: f32,
  pub null_runs: Vec<ShapedRun>,
  pub pointers: Vec<VisualPointerLayout>,
}

/// One laid-out circular node inside [`VisualTreeLayout`].
#[derive(Debug, Clone, PartialEq)]
pub struct TreeNodeLayout {
  pub index: usize,
  pub value: String,
  pub cx: f32,
  pub cy: f32,
  pub r: f32,
  pub text_x: f32,
  pub text_y: f32,
  pub runs: Vec<ShapedRun>,
  pub tone: Option<Tone>,
  pub changed: bool,
  pub dimmed: bool,
  pub index_x: Option<f32>,
  pub index_y: Option<f32>,
  pub index_runs: Vec<ShapedRun>,
}

/// One laid-out parent -> child connector edge inside [`VisualTreeLayout`].
#[derive(Debug, Clone, PartialEq)]
pub struct TreeEdgeLayout {
  pub parent_index: usize,
  pub child_index: usize,
  pub x1: f32,
  pub y1: f32,
  pub x2: f32,
  pub y2: f32,
  pub active: bool,
  pub dimmed: bool,
  pub tone: Tone,
}

/// Laid-out binary tree / heap widget with deterministic level-order coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualTreeLayout {
  pub label: Option<WidgetLabelLayout>,
  pub rect: Rect,
  pub tone: Tone,
  pub nodes: Vec<TreeNodeLayout>,
  pub edges: Vec<TreeEdgeLayout>,
  pub pointers: Vec<VisualPointerLayout>,
}

/// One laid-out circular node inside [`VisualGraphLayout`].
#[derive(Debug, Clone, PartialEq)]
pub struct GraphNodeLayout {
  pub id: String,
  pub display: String,
  pub badge: Option<String>,
  pub cx: f32,
  pub cy: f32,
  pub r: f32,
  pub text_x: f32,
  pub text_y: f32,
  pub runs: Vec<ShapedRun>,
  pub badge_rect: Option<Rect>,
  pub badge_x: f32,
  pub badge_y: f32,
  pub badge_runs: Vec<ShapedRun>,
  pub tone: Option<Tone>,
  pub changed: bool,
  pub dimmed: bool,
}

/// One laid-out edge (straight, curved bidirectional, or self-loop) inside [`VisualGraphLayout`].
#[derive(Debug, Clone, PartialEq)]
pub struct GraphEdgeLayout {
  pub from: String,
  pub to: String,
  pub directed: bool,
  pub is_curved: bool,
  pub is_self_loop: bool,
  pub start_x: f32,
  pub start_y: f32,
  pub ctrl_x: f32,
  pub ctrl_y: f32,
  pub end_x: f32,
  pub end_y: f32,
  pub tip_x: f32,
  pub tip_y: f32,
  pub weight_rect: Option<Rect>,
  pub weight_x: f32,
  pub weight_y: f32,
  pub weight_runs: Vec<ShapedRun>,
  pub tone: Option<Tone>,
  pub active: bool,
  pub dimmed: bool,
}

/// One laid-out node-anchored pointer badge inside [`VisualGraphLayout`].
#[derive(Debug, Clone, PartialEq)]
pub struct GraphPointerLayout {
  pub name: String,
  pub node_id: String,
  pub tone: Tone,
  pub tier: usize,
  pub pill_rect: Rect,
  pub text_x: f32,
  pub text_y: f32,
  pub runs: Vec<ShapedRun>,
  pub stem_x: f32,
  pub stem_y: f32,
  pub target_x: f32,
  pub target_y: f32,
}

/// Laid-out small teaching graph widget (`circle` / `grid` / `coords`).
#[derive(Debug, Clone, PartialEq)]
pub struct VisualGraphLayout {
  pub label: Option<WidgetLabelLayout>,
  pub rect: Rect,
  pub nodes: Vec<GraphNodeLayout>,
  pub edges: Vec<GraphEdgeLayout>,
  pub pointers: Vec<GraphPointerLayout>,
}

/// One laid-out widget inside [`VisualPanelLayout`].
#[derive(Debug, Clone, PartialEq)]
pub enum VisualWidgetLayout {
  Array(VisualArrayLayout),
  Matrix(VisualMatrixLayout),
  Stack(VisualStackLayout),
  Queue(VisualQueueLayout),
  Map(VisualMapLayout),
  List(VisualListLayout),
  Tree(VisualTreeLayout),
  Graph(VisualGraphLayout),
}

impl VisualWidgetLayout {
  /// Returns the bounding rectangle of this widget.
  #[must_use]
  pub const fn rect(&self) -> Rect {
    match self {
      Self::Array(w) => w.rect,
      Self::Matrix(w) => w.rect,
      Self::Stack(w) => w.rect,
      Self::Queue(w) => w.rect,
      Self::Map(w) => w.rect,
      Self::List(w) => w.rect,
      Self::Tree(w) => w.rect,
      Self::Graph(w) => w.rect,
    }
  }
}

/// Returns the subtle visual dock surface background color harmonized with `theme`.
#[must_use]
pub fn visual_surface_bg(theme: &ResolvedTheme) -> Color {
  theme
    .chrome_bg
    .blend_over(theme.card_bg, if theme.is_light { 0.45 } else { 0.58 })
}

/// Returns an opaque blended highlight cell background guaranteed to preserve crisp text contrast.
#[must_use]
pub fn visual_cell_highlight_bg(theme: &ResolvedTheme, tone: Tone) -> Color {
  let pal = theme.tone(tone);
  pal
    .fill
    .blend_over(theme.card_bg, if theme.is_light { 0.12 } else { 0.20 })
}

/// Returns a WCAG-AA (`>= 4.5:1`) foreground text color for cells rendered on `bg`.
#[must_use]
pub fn visual_cell_text_fg(theme: &ResolvedTheme, bg: Color) -> Color {
  if theme.text_fg.contrast_ratio(bg) >= 4.5 {
    return theme.text_fg;
  }
  if theme.title_fg.contrast_ratio(bg) >= 4.5 {
    return theme.title_fg;
  }
  if theme.is_light {
    Color::rgb(0x11, 0x18, 0x27)
  } else {
    Color::rgb(0xf8, 0xfa, 0xfc)
  }
}

/// Returns a WCAG-AA (`>= 4.5:1`) muted index/header ink over `visual_surface_bg(theme)`.
#[must_use]
pub fn visual_muted_fg(theme: &ResolvedTheme) -> Color {
  let bg = visual_surface_bg(theme);
  if theme.subtitle_fg.contrast_ratio(bg) >= 4.5 {
    return theme.subtitle_fg;
  }
  let anchor = theme.title_fg;
  for step in 1..=8 {
    let cand = theme.subtitle_fg.lerp(anchor, (step as f32) / 8.0);
    if cand.contrast_ratio(bg) >= 4.5 {
      return cand;
    }
  }
  anchor
}

/// Returns a WCAG-AA (`>= 3.0:1` graphical contrast) color for the debugger `▶` cursor.
#[must_use]
pub fn cursor_accent_color(theme: &ResolvedTheme) -> Color {
  let base = theme.tone(Tone::Accent).stroke;
  if base.contrast_ratio(theme.card_bg) >= 3.0 {
    return base;
  }
  theme.tone(Tone::Accent).badge_bg
}

/// Deterministically chooses whether the visual dock sits at `Bottom` or `Right` of the code pane.
///
/// Respects explicit `Bottom` / `Right` (falling back to `Bottom` only on narrow canvases
/// `< 680px` where side-by-side would crush code readability). In `Auto` mode, docks `Right`
/// on wide landscape canvases when both code and compact widgets fit without extra wrapping,
/// and falls back cleanly to `Bottom` on portrait (`social-3x4`, `video-9x16`), `a4-print`,
/// `square`, or wide arrays/lists.
#[must_use]
pub fn choose_visual_placement(
  panel: &VisualPanel,
  card_w: f32,
  fixed_h: Option<f32>,
  max_code_width_needed: f32,
) -> VisualDockSide {
  match panel.placement {
    VisualPlacement::Bottom => VisualDockSide::Bottom,
    VisualPlacement::Right => {
      if card_w >= 680.0 {
        VisualDockSide::Right
      } else {
        VisualDockSide::Bottom
      }
    }
    VisualPlacement::Auto => {
      let is_landscape = card_w >= 960.0 && fixed_h.is_none_or(|h| card_w > h * 1.15);
      if !is_landscape {
        return VisualDockSide::Bottom;
      }
      let has_wide_widget = panel.items.iter().any(|w| match w {
        VisualWidget::Array(a) => a.values.len() > 8,
        VisualWidget::List(l) => l.nodes.len() > 5,
        VisualWidget::Matrix(m) => m.rows.first().is_some_and(|r| r.len() > 6),
        VisualWidget::Stack(s) => s.items.len() > 7,
        VisualWidget::Queue(q) => q.items.len() > 7,
        VisualWidget::Map(_) => false,
        VisualWidget::Tree(t) => t.nodes.len() > 7,
        VisualWidget::Graph(g) => g.nodes.len() > 6,
      });
      if has_wide_widget {
        return VisualDockSide::Bottom;
      }
      let right_w = right_dock_width(card_w);
      let left_w = card_w - right_w;
      if max_code_width_needed <= left_w - 16.0 {
        VisualDockSide::Right
      } else {
        VisualDockSide::Bottom
      }
    }
  }
}

/// Computes the deterministic right-dock width for side-by-side layout.
#[must_use]
pub fn right_dock_width(card_w: f32) -> f32 {
  let desired = (card_w * 0.42).round().clamp(320.0, 580.0);
  let max_allowed = (card_w - 380.0).max(260.0);
  desired.min(max_allowed)
}

/// Computes the deterministic pure-vector layout for [`VisualPanel`].
#[allow(clippy::too_many_arguments)]
pub fn layout_visual_panel(
  panel: &VisualPanel,
  path_prefix: &str,
  side: VisualDockSide,
  x: f32,
  y: f32,
  w: f32,
  base_font_size: f32,
  custom_font: Option<&str>,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> VisualPanelLayout {
  let pad_x = 18.0f32;
  let pad_top = 13.0f32;
  let pad_bot = 14.0f32;
  let widget_gap = 14.0f32;
  let avail_w = (w - pad_x * 2.0).max(160.0);
  let content_x = x + pad_x;
  let surface_bg = visual_surface_bg(theme);
  let muted_fg = visual_muted_fg(theme);
  let mut cursor_y = y + pad_top;

  // Optional dock header title.
  let mut title_runs = Vec::new();
  let mut title_y = cursor_y;
  let title = panel
    .title
    .as_deref()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(ToOwned::to_owned);
  if let Some(ref title_text) = title {
    let t_sz = (base_font_size * 0.72).clamp(11.0, 14.0);
    let span = StyledSpan {
      text: title_text.clone(),
      color: muted_fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: title_text.len(),
    };
    let shaped = text_engine.shape_spans(&[span], FontRole::Ui, t_sz, None, true, mode);
    record_missing_glyphs(
      &format!("{path_prefix}.title"),
      &shaped.missing_glyphs,
      metrics,
    );
    title_y = cursor_y + t_sz * 0.90;
    title_runs = shaped.runs;
    cursor_y += t_sz + 10.0;
  }

  // Lay out every widget stacked cleanly top-to-bottom.
  let mut widgets = Vec::with_capacity(panel.items.len());
  for (idx, widget) in panel.items.iter().enumerate() {
    if idx > 0 {
      cursor_y += widget_gap;
    }
    let wpath = format!("{path_prefix}.items[{idx}]");
    let laid = match widget {
      VisualWidget::Array(arr) => VisualWidgetLayout::Array(layout_array(
        arr,
        &wpath,
        content_x,
        cursor_y,
        avail_w,
        base_font_size,
        custom_font,
        theme,
        text_engine,
        mode,
        metrics,
      )),
      VisualWidget::Matrix(mat) => VisualWidgetLayout::Matrix(layout_matrix(
        mat,
        &wpath,
        content_x,
        cursor_y,
        avail_w,
        base_font_size,
        custom_font,
        theme,
        text_engine,
        mode,
        metrics,
      )),
      VisualWidget::Stack(st) => VisualWidgetLayout::Stack(layout_stack(
        st,
        &wpath,
        content_x,
        cursor_y,
        avail_w,
        base_font_size,
        custom_font,
        theme,
        text_engine,
        mode,
        metrics,
      )),
      VisualWidget::Queue(q) => VisualWidgetLayout::Queue(layout_queue(
        q,
        &wpath,
        content_x,
        cursor_y,
        avail_w,
        base_font_size,
        custom_font,
        theme,
        text_engine,
        mode,
        metrics,
      )),
      VisualWidget::Map(mp) => VisualWidgetLayout::Map(layout_map(
        mp,
        &wpath,
        content_x,
        cursor_y,
        avail_w,
        base_font_size,
        custom_font,
        theme,
        text_engine,
        mode,
        metrics,
      )),
      VisualWidget::List(list) => VisualWidgetLayout::List(layout_list(
        list,
        &wpath,
        content_x,
        cursor_y,
        avail_w,
        base_font_size,
        custom_font,
        theme,
        text_engine,
        mode,
        metrics,
      )),
      VisualWidget::Tree(tree) => VisualWidgetLayout::Tree(layout_tree(
        tree,
        &wpath,
        content_x,
        cursor_y,
        avail_w,
        base_font_size,
        custom_font,
        theme,
        text_engine,
        mode,
        metrics,
      )),
      VisualWidget::Graph(graph) => VisualWidgetLayout::Graph(layout_graph(
        graph,
        &wpath,
        content_x,
        cursor_y,
        avail_w,
        base_font_size,
        custom_font,
        theme,
        text_engine,
        mode,
        metrics,
      )),
    };
    cursor_y = laid.rect().bottom();
    widgets.push(laid);
  }

  // Optional invariant / step explanation banner at the bottom of the dock.
  let mut note_rect = None;
  let mut note_x = content_x + 12.0;
  let mut note_lines = Vec::new();
  if let Some(note_text) = panel
    .note
    .as_deref()
    .map(str::trim)
    .filter(|s| !s.is_empty())
  {
    cursor_y += 12.0;
    let note_sz = (base_font_size * 0.74).clamp(11.5, 14.5);
    let note_lh = (note_sz * 1.40).round().max(note_sz + 4.0);
    let inner_pad_x = 12.0;
    let inner_pad_y = 8.0;
    let max_note_w = (avail_w - inner_pad_x * 2.0 - 4.0).max(120.0);
    let note_bg = theme.callout_pill_bg(Tone::Info);
    let note_fg = theme.callout_label_fg(Tone::Info);
    let span = StyledSpan {
      text: note_text.to_string(),
      color: note_fg,
      bg: None,
      style: FontStyle::default(),
      byte_start: 0,
      byte_end: note_text.len(),
    };
    let wrapped = text_engine.wrap_spans(&[span], FontRole::Ui, note_sz, None, max_note_w, false);
    let mut ny = cursor_y + inner_pad_y;
    for chunk in &wrapped {
      let shaped = text_engine.shape_spans(chunk, FontRole::Ui, note_sz, None, true, mode);
      record_missing_glyphs(
        &format!("{path_prefix}.note"),
        &shaped.missing_glyphs,
        metrics,
      );
      note_lines.push((ny + note_sz * 0.88, shaped.runs));
      ny += note_lh;
    }
    let box_h = (ny - cursor_y + inner_pad_y - (note_lh - note_sz) * 0.35).max(28.0);
    let _ = note_bg;
    note_x = content_x + inner_pad_x + 2.0;
    note_rect = Some(Rect::new(content_x, cursor_y, avail_w, box_h));
    cursor_y += box_h;
  }

  let total_h = (cursor_y - y + pad_bot).max(52.0);
  VisualPanelLayout {
    side,
    rect: Rect::new(x, y, w, total_h),
    title,
    title_x: content_x,
    title_y,
    title_runs,
    widgets,
    note_rect,
    note_x,
    note_lines,
    surface_bg,
  }
}

#[allow(clippy::too_many_arguments)]
fn layout_widget_label(
  label: Option<&str>,
  path: &str,
  x: f32,
  y: f32,
  base_font_size: f32,
  custom_font: Option<&str>,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> Option<(WidgetLabelLayout, f32)> {
  let text = label.map(str::trim).filter(|s| !s.is_empty())?;
  let sz = (base_font_size * 0.76).clamp(11.5, 14.5);
  let span = StyledSpan {
    text: text.to_string(),
    color: theme.title_fg,
    bg: None,
    style: FontStyle {
      bold: true,
      italic: false,
      underline: false,
    },
    byte_start: 0,
    byte_end: text.len(),
  };
  let shaped = text_engine.shape_spans(&[span], FontRole::Code, sz, custom_font, false, mode);
  record_missing_glyphs(path, &shaped.missing_glyphs, metrics);
  let baseline = y + sz * 0.90;
  let next_y = y + sz + 8.0;
  Some((
    WidgetLabelLayout {
      text: text.to_string(),
      x,
      y: baseline,
      runs: shaped.runs,
    },
    next_y,
  ))
}

struct PackedPointer {
  name: String,
  index: usize,
  tone: Tone,
  tier: usize,
  pill_x: f32,
  pill_w: f32,
  text_w: f32,
  target_x: f32,
  runs: Vec<ShapedRun>,
}

/// Packs pointer pills into horizontal tiers so pointers targeting the same index OR
/// wide adjacent labels never collide.
#[allow(clippy::too_many_arguments)]
fn pack_pointer_tiers(
  pointers: &[&VisualPointer],
  cell_centers: &[f32],
  min_x: f32,
  avail_w: f32,
  ptr_font: f32,
  _ptr_pill_h: f32,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  path: &str,
  metrics: &mut LayoutMetrics,
) -> Vec<PackedPointer> {
  let mut occupied: Vec<Vec<(f32, f32)>> = Vec::new();
  let mut out = Vec::with_capacity(pointers.len());
  let max_right = min_x + avail_w;

  for (pi, ptr) in pointers.iter().enumerate() {
    let Some(&target_x) = cell_centers.get(ptr.index) else {
      continue;
    };
    let pal = theme.tone(ptr.tone);
    let span = StyledSpan {
      text: ptr.name.clone(),
      color: pal.badge_fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: ptr.name.len(),
    };
    let shaped = text_engine.shape_spans(&[span], FontRole::Ui, ptr_font, None, true, mode);
    record_missing_glyphs(
      &format!("{path}.pointers[{pi}].name"),
      &shaped.missing_glyphs,
      metrics,
    );
    let pill_w = (shaped.width + 14.0).max(24.0);
    let pill_x = (target_x - pill_w * 0.5).clamp(min_x, (max_right - pill_w).max(min_x));
    let span_l = pill_x - 3.0;
    let span_r = pill_x + pill_w + 3.0;

    // Assign lowest tier without horizontal overlap.
    let mut tier = 0usize;
    loop {
      if tier >= occupied.len() {
        occupied.push(Vec::new());
      }
      let collides = occupied[tier]
        .iter()
        .any(|&(l, r)| span_l < r && span_r > l);
      if !collides {
        occupied[tier].push((span_l, span_r));
        break;
      }
      tier += 1;
    }

    out.push(PackedPointer {
      name: ptr.name.clone(),
      index: ptr.index,
      tone: ptr.tone,
      tier,
      pill_x,
      pill_w,
      text_w: shaped.width,
      target_x,
      runs: shaped.runs,
    });
  }
  out
}

#[allow(clippy::too_many_arguments)]
fn layout_empty_placeholder(
  text: &str,
  x: f32,
  y: f32,
  base_font_size: f32,
  custom_font: Option<&str>,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
) -> (Vec<ShapedRun>, f32, f32, f32) {
  let sz = (base_font_size * 0.72).clamp(10.5, 13.5);
  let h = (sz + 12.0).clamp(24.0, 30.0);
  let span = StyledSpan {
    text: text.to_string(),
    color: visual_muted_fg(theme),
    bg: None,
    style: FontStyle {
      bold: false,
      italic: true,
      underline: false,
    },
    byte_start: 0,
    byte_end: text.len(),
  };
  let shaped = text_engine.shape_spans(&[span], FontRole::Code, sz, custom_font, false, mode);
  (shaped.runs, x + 10.0, y + h * 0.5 + sz * 0.34, h)
}

fn record_missing_glyphs(
  path: &str,
  hits: &[crate::text::MissingGlyphHit],
  metrics: &mut LayoutMetrics,
) {
  for hit in hits {
    metrics.missing_glyphs.push(LineMissingGlyph {
      path: path.to_string(),
      display_line: None,
      hit: hit.clone(),
    });
  }
}

/// Shifts all vertical coordinates inside a [`VisualPanelLayout`] by `dy`.
pub fn shift_visual_layout_y(panel: &mut VisualPanelLayout, dy: f32) {
  panel.rect.y += dy;
  panel.title_y += dy;
  if let Some(ref mut nr) = panel.note_rect {
    nr.y += dy;
  }
  for (ny, _) in &mut panel.note_lines {
    *ny += dy;
  }
  for widget in &mut panel.widgets {
    match widget {
      VisualWidgetLayout::Array(a) => {
        if let Some(ref mut lbl) = a.label {
          lbl.y += dy;
        }
        a.rect.y += dy;
        a.empty_y += dy;
        for c in &mut a.cells {
          shift_cell_y(c, dy);
        }
        for p in &mut a.pointers {
          shift_pointer_y(p, dy);
        }
        for r in &mut a.ranges {
          r.band_rect.y += dy;
          r.bracket_y += dy;
          if let Some(ref mut lr) = r.label_rect {
            lr.y += dy;
          }
          r.label_y += dy;
        }
      }
      VisualWidgetLayout::Matrix(m) => {
        if let Some(ref mut lbl) = m.label {
          lbl.y += dy;
        }
        m.rect.y += dy;
        for (_, hy, _) in &mut m.col_headers {
          *hy += dy;
        }
        for (_, hy, _) in &mut m.row_headers {
          *hy += dy;
        }
        for c in &mut m.cells {
          c.rect.y += dy;
          c.text_y += dy;
        }
        for arr in &mut m.arrows {
          arr.start_y += dy;
          arr.ctrl_y += dy;
          arr.end_y += dy;
        }
      }
      VisualWidgetLayout::Stack(s) => {
        if let Some(ref mut lbl) = s.label {
          lbl.y += dy;
        }
        s.rect.y += dy;
        s.container_rect.y += dy;
        s.empty_y += dy;
        for c in &mut s.cells {
          shift_cell_y(c, dy);
        }
        if let Some(ref mut r) = s.top_badge_rect {
          r.y += dy;
        }
        s.top_badge_y += dy;
      }
      VisualWidgetLayout::Queue(q) => {
        if let Some(ref mut lbl) = q.label {
          lbl.y += dy;
        }
        q.rect.y += dy;
        q.container_rect.y += dy;
        q.empty_y += dy;
        for c in &mut q.cells {
          shift_cell_y(c, dy);
        }
        if let Some(ref mut r) = q.front_badge_rect {
          r.y += dy;
        }
        q.front_badge_y += dy;
        if let Some(ref mut r) = q.back_badge_rect {
          r.y += dy;
        }
        q.back_badge_y += dy;
      }
      VisualWidgetLayout::Map(mp) => {
        if let Some(ref mut lbl) = mp.label {
          lbl.y += dy;
        }
        mp.rect.y += dy;
        mp.empty_y += dy;
        for e in &mut mp.entries {
          e.rect.y += dy;
          e.key_y += dy;
          e.val_y += dy;
        }
      }
      VisualWidgetLayout::List(l) => {
        if let Some(ref mut lbl) = l.label {
          lbl.y += dy;
        }
        l.rect.y += dy;
        for c in &mut l.nodes {
          shift_cell_y(c, dy);
        }
        for (_, ly, _) in &mut l.links {
          *ly += dy;
        }
        if let Some(ref mut nr) = l.null_rect {
          nr.y += dy;
        }
        l.null_y += dy;
        for p in &mut l.pointers {
          shift_pointer_y(p, dy);
        }
      }
      VisualWidgetLayout::Tree(t) => {
        if let Some(ref mut lbl) = t.label {
          lbl.y += dy;
        }
        t.rect.y += dy;
        for nd in &mut t.nodes {
          nd.cy += dy;
          nd.text_y += dy;
          if let Some(ref mut iy) = nd.index_y {
            *iy += dy;
          }
        }
        for e in &mut t.edges {
          e.y1 += dy;
          e.y2 += dy;
        }
        for p in &mut t.pointers {
          shift_pointer_y(p, dy);
        }
      }
      VisualWidgetLayout::Graph(g) => {
        if let Some(ref mut lbl) = g.label {
          lbl.y += dy;
        }
        g.rect.y += dy;
        for nd in &mut g.nodes {
          nd.cy += dy;
          nd.text_y += dy;
          if let Some(ref mut br) = nd.badge_rect {
            br.y += dy;
          }
          nd.badge_y += dy;
        }
        for e in &mut g.edges {
          e.start_y += dy;
          e.ctrl_y += dy;
          e.end_y += dy;
          e.tip_y += dy;
          if let Some(ref mut wr) = e.weight_rect {
            wr.y += dy;
          }
          e.weight_y += dy;
        }
        for p in &mut g.pointers {
          p.pill_rect.y += dy;
          p.text_y += dy;
          p.stem_y += dy;
          p.target_y += dy;
        }
      }
    }
  }
}

fn shift_cell_y(c: &mut VisualCellLayout, dy: f32) {
  c.rect.y += dy;
  c.text_y += dy;
  if let Some(ref mut iy) = c.index_y {
    *iy += dy;
  }
}

fn shift_pointer_y(p: &mut VisualPointerLayout, dy: f32) {
  p.pill_rect.y += dy;
  p.text_y += dy;
  p.target_y += dy;
  p.stem_y += dy;
}

/// Emits pure-vector, zero-`<foreignObject>` SVG markup for a laid-out [`VisualPanelLayout`].
///
/// `pulse_ring`: optional `0.0..=1.0` animation phase for changed-cell halo pulses (used in S12.3).
pub(crate) fn emit_visual_panel(
  svg: &mut String,
  panel: &VisualPanelLayout,
  theme: &ResolvedTheme,
  opacity: f32,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  if opacity <= 0.01 {
    return;
  }
  let r = panel.rect;
  let _ = writeln!(svg, r##"    <g id="visual-panel" opacity="{opacity:.3}">"##);
  let _ = writeln!(
    svg,
    r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}"/>"##,
    r.x,
    r.y,
    r.w,
    r.h,
    panel.surface_bg.to_hex()
  );

  // Crisp 1px separator line along the docked edge.
  match panel.side {
    VisualDockSide::Bottom => {
      let _ = writeln!(
        svg,
        r##"      <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{}" stroke-width="1"/>"##,
        r.x,
        r.y,
        r.right(),
        r.y,
        theme.border.to_hex()
      );
    }
    VisualDockSide::Right => {
      let _ = writeln!(
        svg,
        r##"      <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{}" stroke-width="1"/>"##,
        r.x,
        r.y,
        r.x,
        r.bottom(),
        theme.border.to_hex()
      );
    }
  }

  if !panel.title_runs.is_empty() {
    emit_text_runs(
      svg,
      &panel.title_runs,
      panel.title_x,
      panel.title_y,
      1.0,
      true,
      text_mode,
      "      ",
    );
  }

  for widget in &panel.widgets {
    match widget {
      VisualWidgetLayout::Array(a) => emit_array(svg, a, theme, pulse_ring, text_mode),
      VisualWidgetLayout::Matrix(m) => emit_matrix(svg, m, theme, pulse_ring, text_mode),
      VisualWidgetLayout::Stack(s) => emit_stack(svg, s, theme, pulse_ring, text_mode),
      VisualWidgetLayout::Queue(q) => emit_queue(svg, q, theme, pulse_ring, text_mode),
      VisualWidgetLayout::Map(mp) => emit_map(svg, mp, theme, pulse_ring, text_mode),
      VisualWidgetLayout::List(l) => emit_list(svg, l, theme, pulse_ring, text_mode),
      VisualWidgetLayout::Tree(t) => emit_tree(svg, t, theme, pulse_ring, text_mode),
      VisualWidgetLayout::Graph(g) => emit_graph(svg, g, theme, pulse_ring, text_mode),
    }
  }

  // Optional invariant / step explanation banner.
  if let Some(nr) = panel.note_rect {
    let pal = theme.tone(Tone::Info);
    let note_bg = theme.callout_pill_bg(Tone::Info);
    let _ = writeln!(
      svg,
      r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" ry="6" fill="{}" stroke="{}" stroke-opacity="0.38" stroke-width="1"/>"##,
      nr.x,
      nr.y,
      nr.w,
      nr.h,
      note_bg.to_hex(),
      pal.stroke.to_hex()
    );
    let _ = writeln!(
      svg,
      r##"      <rect x="{:.1}" y="{:.1}" width="3.5" height="{:.1}" rx="1.8" fill="{}"/>"##,
      nr.x + 1.0,
      nr.y + 1.0,
      (nr.h - 2.0).max(8.0),
      pal.stroke.to_hex()
    );
    for (ny, runs) in &panel.note_lines {
      emit_text_runs(svg, runs, panel.note_x, *ny, 1.0, true, text_mode, "      ");
    }
  }

  svg.push_str("    </g>\n");
}

fn emit_widget_label(
  svg: &mut String,
  label: Option<&WidgetLabelLayout>,
  text_mode: TextRenderMode,
) {
  if let Some(lbl) = label {
    emit_text_runs(
      svg, &lbl.runs, lbl.x, lbl.y, 1.0, false, text_mode, "      ",
    );
  }
}

pub(crate) fn emit_visual_cell(
  svg: &mut String,
  cell: &VisualCellLayout,
  theme: &ResolvedTheme,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  let r = cell.rect;
  let (fill, stroke, stroke_w, stroke_op, text_op) = if cell.dimmed {
    (
      theme.fold_bg.to_hex(),
      theme.border.to_hex(),
      1.0,
      0.55,
      if theme.is_light { 0.60 } else { 0.48 },
    )
  } else if let Some(t) = cell.tone {
    let pal = theme.tone(t);
    (
      visual_cell_highlight_bg(theme, t).to_hex(),
      pal.stroke.to_hex(),
      if cell.changed { 1.9 } else { 1.5 },
      0.95,
      1.0,
    )
  } else {
    (
      theme.card_bg.to_hex(),
      theme.border.to_hex(),
      1.2,
      0.90,
      1.0,
    )
  };

  if let Some(u) = pulse_ring
    && cell.changed
  {
    let col = theme.tone(cell.tone.unwrap_or(Tone::Accent)).stroke;
    emit_cell_pulse_ring(svg, r, col, u);
  }

  let _ = writeln!(
    svg,
    r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" ry="6" fill="{fill}" stroke="{stroke}" stroke-opacity="{stroke_op:.2}" stroke-width="{stroke_w:.1}"/>"##,
    r.x, r.y, r.w, r.h
  );
  if cell.changed && !cell.dimmed {
    let dot_col = theme
      .tone(cell.tone.unwrap_or(Tone::Accent))
      .stroke
      .to_hex();
    let _ = writeln!(
      svg,
      r##"        <circle cx="{:.1}" cy="{:.1}" r="2.8" fill="{dot_col}"/>"##,
      r.right() - 6.0,
      r.y + 6.0
    );
  }
  emit_text_runs(
    svg,
    &cell.runs,
    cell.text_x,
    cell.text_y,
    text_op,
    false,
    text_mode,
    "        ",
  );
}

pub(crate) fn emit_visual_pointer_stem(
  svg: &mut String,
  ptr: &VisualPointerLayout,
  theme: &ResolvedTheme,
  opacity: f32,
  draw_arrowhead: bool,
) {
  if opacity <= 0.01 {
    return;
  }
  let pal = theme.tone(ptr.tone);
  let color = pal.badge_bg.to_hex();
  let pr = ptr.pill_rect;
  let stem_x = ptr.target_x.clamp(pr.x + 5.0, pr.right() - 5.0);
  let (arrow_base_y, tip_y) = match ptr.position {
    PointerPosition::Top => ((ptr.target_y - 4.5).max(ptr.stem_y), ptr.target_y),
    PointerPosition::Bottom => ((ptr.target_y + 4.5).min(ptr.stem_y), ptr.target_y),
  };
  let _ = writeln!(
    svg,
    r##"        <g class="visual-pointer-stem" opacity="{opacity:.3}">"##
  );
  let _ = writeln!(
    svg,
    r##"          <line x1="{stem_x:.1}" y1="{:.1}" x2="{:.1}" y2="{arrow_base_y:.1}" stroke="{color}" stroke-width="1.5" stroke-linecap="round"/>"##,
    ptr.stem_y, ptr.target_x
  );
  if draw_arrowhead {
    let _ = writeln!(
      svg,
      r##"          <polygon points="{:.1},{tip_y:.1} {:.1},{arrow_base_y:.1} {:.1},{arrow_base_y:.1}" fill="{color}"/>"##,
      ptr.target_x,
      ptr.target_x - 4.0,
      ptr.target_x + 4.0
    );
  }
  svg.push_str("        </g>\n");
}

pub(crate) fn emit_visual_pointer_pill(
  svg: &mut String,
  ptr: &VisualPointerLayout,
  theme: &ResolvedTheme,
  opacity: f32,
  text_mode: TextRenderMode,
) {
  if opacity <= 0.01 {
    return;
  }
  let pal = theme.tone(ptr.tone);
  let color = pal.badge_bg.to_hex();
  let pr = ptr.pill_rect;
  let rx = (pr.h * 0.5).min(10.0);

  let _ = writeln!(
    svg,
    r##"        <g class="visual-pointer" data-pointer="{}" opacity="{opacity:.3}">"##,
    escape_xml(&ptr.name)
  );
  let _ = writeln!(
    svg,
    r##"          <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{rx:.1}" ry="{rx:.1}" fill="{color}"/>"##,
    pr.x, pr.y, pr.w, pr.h
  );
  emit_text_runs(
    svg,
    &ptr.runs,
    ptr.text_x,
    ptr.text_y,
    1.0,
    true,
    text_mode,
    "          ",
  );
  svg.push_str("        </g>\n");
}

#[allow(dead_code)]
pub(crate) fn emit_visual_pointer(
  svg: &mut String,
  ptr: &VisualPointerLayout,
  theme: &ResolvedTheme,
  opacity: f32,
  text_mode: TextRenderMode,
) {
  emit_visual_pointer_stem(svg, ptr, theme, opacity, true);
  emit_visual_pointer_pill(svg, ptr, theme, opacity, text_mode);
}

fn emit_cell_pulse_ring(svg: &mut String, r: Rect, color: Color, phase: f32) {
  let u = phase.clamp(0.0, 1.0);
  let expand = 1.5 + u * 6.0;
  let op = ((1.0 - u) * 0.85).max(0.0);
  if op > 0.01 {
    let _ = writeln!(
      svg,
      r##"        <rect class="visual-pulse" x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" ry="{:.1}" fill="none" stroke="{}" stroke-opacity="{op:.3}" stroke-width="1.8"/>"##,
      r.x - expand,
      r.y - expand,
      r.w + expand * 2.0,
      r.h + expand * 2.0,
      6.0 + expand * 0.5,
      6.0 + expand * 0.5,
      color.to_hex()
    );
  }
}

fn emit_arrowhead(
  svg: &mut String,
  from_x: f32,
  from_y: f32,
  tip_x: f32,
  tip_y: f32,
  size: f32,
  color: &str,
) {
  let dx = tip_x - from_x;
  let dy = tip_y - from_y;
  let len = (dx * dx + dy * dy).sqrt();
  if len < 0.01 {
    return;
  }
  let ux = dx / len;
  let uy = dy / len;
  let bx = tip_x - ux * size;
  let by = tip_y - uy * size;
  let wing = size * 0.56;
  let p1x = bx - uy * wing;
  let p1y = by + ux * wing;
  let p2x = bx + uy * wing;
  let p2y = by - ux * wing;
  let _ = writeln!(
    svg,
    r##"        <polygon points="{tip_x:.1},{tip_y:.1} {p1x:.1},{p1y:.1} {p2x:.1},{p2y:.1}" fill="{color}"/>"##
  );
}

#[allow(clippy::too_many_arguments)]
fn emit_empty_box(
  svg: &mut String,
  x: f32,
  y: f32,
  runs: &[ShapedRun],
  text_x: f32,
  text_y: f32,
  theme: &ResolvedTheme,
  text_mode: TextRenderMode,
) {
  let text_w: f32 = runs.iter().map(|r| r.width).sum();
  let box_w = (text_w + 20.0).max(96.0);
  let _ = writeln!(
    svg,
    r##"        <rect x="{x:.1}" y="{y:.1}" width="{box_w:.1}" height="28.0" rx="6" ry="6" fill="{}" stroke="{}" stroke-dasharray="3,2" stroke-width="1"/>"##,
    theme.fold_bg.to_hex(),
    theme.border.to_hex()
  );
  emit_text_runs(svg, runs, text_x, text_y, 1.0, false, text_mode, "        ");
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ir::ThemePreset;

  #[test]
  fn all_twenty_themes_meet_wcag_aa_contrast_for_visual_panel_and_cursor() {
    for &preset in ThemePreset::ALL {
      let theme = ResolvedTheme::from_preset(preset);
      let surface = visual_surface_bg(&theme);
      let muted = visual_muted_fg(&theme);
      let muted_ratio = muted.contrast_ratio(surface);
      assert!(
        muted_ratio >= 4.5,
        "theme {:?} muted index/header contrast {muted_ratio:.2}:1 < 4.5:1",
        preset
      );

      let cursor_col = cursor_accent_color(&theme);
      let cursor_ratio = cursor_col.contrast_ratio(theme.card_bg);
      assert!(
        cursor_ratio >= 3.0,
        "theme {:?} cursor ▶ graphical contrast {cursor_ratio:.2}:1 < 3.0:1",
        preset
      );

      let plain_fg = visual_cell_text_fg(&theme, theme.card_bg);
      let plain_ratio = plain_fg.contrast_ratio(theme.card_bg);
      assert!(
        plain_ratio >= 4.5,
        "theme {:?} plain cell text contrast {plain_ratio:.2}:1 < 4.5:1",
        preset
      );

      for tone in [
        Tone::Accent,
        Tone::Info,
        Tone::Warning,
        Tone::Danger,
        Tone::Success,
      ] {
        let hl_bg = visual_cell_highlight_bg(&theme, tone);
        let hl_fg = visual_cell_text_fg(&theme, hl_bg);
        let hl_ratio = hl_fg.contrast_ratio(hl_bg);
        assert!(
          hl_ratio >= 4.5,
          "theme {:?} tone {:?} highlighted cell text contrast {hl_ratio:.2}:1 < 4.5:1",
          preset,
          tone
        );

        let pal = theme.tone(tone);
        let ptr_ratio = pal.badge_fg.contrast_ratio(pal.badge_bg);
        assert!(
          ptr_ratio >= 4.5,
          "theme {:?} tone {:?} pointer badge contrast {ptr_ratio:.2}:1 < 4.5:1",
          preset,
          tone
        );

        let pill_bg = theme.callout_pill_bg(tone);
        let pill_fg = theme.callout_label_fg(tone);
        let pill_ratio = pill_fg.contrast_ratio(pill_bg);
        assert!(
          pill_ratio >= 4.5,
          "theme {:?} tone {:?} tree/graph badge & weight pill contrast {pill_ratio:.2}:1 < 4.5:1",
          preset,
          tone
        );
      }
    }
  }

  #[cfg(all(
    feature = "bundled-fonts",
    feature = "export-pdf",
    feature = "export-pptx"
  ))]
  #[test]
  fn four_algorithm_archetypes_render_pure_svg_png_zero_raster_pdf_and_pptx() {
    use crate::export::pptx::export_document_pptx;
    use crate::ir::Document;
    use crate::layout::layout_document;
    use crate::lint::validate_document;
    use crate::render::{SvgTarget, render_document_pdf, render_document_png, render_document_svg};

    let sliding_window = r#"version: "0.1"
meta:
  slug: "algo-sliding-window"
  title: "滑动窗口最小子数组：实时指针与区间状态"
  subtitle: "nums = [2, 3, 1, 2, 4, 3], target = 7"
  badges:
    - { text: "Time O(n)", tone: "success" }
    - { text: "Space O(1)", tone: "info" }
    - { text: "Two Pointers", tone: "accent" }
canvas:
  preset: "ppt-16x9"
theme:
  preset: "tokyo-night"
card:
  kind: "single"
  filename: "src/sliding_window.rs"
  language: "rust"
  code: |
    pub fn min_subarray(nums: &[i32], target: i32) -> usize {
      let (mut left, mut sum, mut best) = (0, 0, usize::MAX);
      for right in 0..nums.len() {
        sum += nums[right];
        while sum >= target {
          best = best.min(right - left + 1);
          sum -= nums[left];
          left += 1;
        }
      }
      best
    }
  cursor:
    match: "sum -= nums[left];"
  focus:
    mode: "spotlight"
    items:
      - target:
          range: { start_match: "while sum >= target {", end_match: "left += 1;" }
        tone: "accent"
        badge: "1"
        label: "窗口和达标后持续收缩左边界"
  visual:
    placement: "auto"
    title: "SLIDING WINDOW STATE"
    note: "不变量：每次退出 while 后，窗口 [L..R] 元素和严格 < 7"
    items:
      - kind: "array"
        label: "nums"
        values: ["2", "3", "1", "2", "4", "3"]
        show_indices: true
        pointers:
          - { name: "L", index: 1, tone: "info", position: "top" }
          - { name: "R", index: 4, tone: "accent", position: "top" }
        ranges:
          - { start: 1, end: 4, label: "window · sum=10 (>= 7)", tone: "accent" }
        highlights:
          - { index: 4, tone: "success", changed: true }
          - { index: 0, dimmed: true }
"#;

    let binary_search = r#"version: "0.1"
meta:
  slug: "algo-binary-search"
  title: "Binary Search · Stacked Multi-Pointer Convergence"
  subtitle: "Finding target = 7 with lo / mid / hi pointers converging on the same cell"
  badges:
    - { text: "Time O(log n)", tone: "success" }
    - { text: "Space O(1)", tone: "info" }
canvas:
  preset: "social-3x4"
  backdrop: "midnight"
theme:
  preset: "catppuccin-mocha"
card:
  kind: "single"
  filename: "src/bsearch.rs"
  language: "rust"
  code: |
    let (mut lo, mut hi) = (0usize, nums.len() - 1);
    while lo <= hi {
      let mid = lo + (hi - lo) / 2;
      if nums[mid] == target { return Some(mid); }
      if nums[mid] < target { lo = mid + 1; } else { hi = mid - 1; }
    }
  cursor:
    match: "if nums[mid] == target { return Some(mid); }"
  visual:
    placement: "auto"
    title: "SEARCH SPACE CONVERGENCE"
    note: "Invariant: lo, mid, and hi all meet cleanly at index 3 (auto-stacked without collision)."
    items:
      - kind: "array"
        label: "nums"
        values: ["1", "3", "5", "7", "9", "11"]
        pointers:
          - { name: "lo", index: 3, tone: "info", position: "top" }
          - { name: "mid", index: 3, tone: "accent", position: "top" }
          - { name: "hi", index: 3, tone: "warning", position: "top" }
        ranges:
          - { start: 3, end: 3, label: "found target = 7", tone: "success" }
        highlights:
          - { index: 0, dimmed: true }
          - { index: 1, dimmed: true }
          - { index: 2, dimmed: true }
          - { index: 3, tone: "success", changed: true }
          - { index: 4, dimmed: true }
          - { index: 5, dimmed: true }
"#;

    let dp_knapsack = r#"version: "0.1"
meta:
  slug: "algo-dp-knapsack"
  title: "0/1 Knapsack · 2D DP State Transition"
  subtitle: "dp[i][w] = max(dp[i-1][w], dp[i-1][w-wt] + val)"
  badges:
    - { text: "Time O(n*W)", tone: "warning" }
    - { text: "Space O(n*W)", tone: "info" }
    - { text: "Dynamic Programming", tone: "accent" }
canvas:
  preset: "ppt-16x9"
theme:
  preset: "github-light"
card:
  kind: "single"
  filename: "src/knapsack.rs"
  language: "rust"
  code: |
    for i in 1..=n {
      for w in 0..=cap {
        dp[i][w] = dp[i - 1][w];
        if w >= wt[i - 1] {
          let take = dp[i - 1][w - wt[i - 1]] + val[i - 1];
          dp[i][w] = dp[i][w].max(take);
        }
      }
    }
  cursor:
    match: "dp[i][w] = dp[i][w].max(take);"
  visual:
    placement: "right"
    title: "DP TRANSITION TABLE"
    note: "Item 2 (wt=2, val=4): max(skip=3, take=0+4) -> 4"
    items:
      - kind: "matrix"
        label: "dp[i][w]"
        row_headers: ["i=0", "i=1", "i=2"]
        col_headers: ["w=0", "w=1", "w=2", "w=3"]
        rows:
          - ["0", "0", "0", "0"]
          - ["0", "2", "3", "3"]
          - ["0", "2", "4", "6"]
        active: { row: 2, col: 3 }
        sources:
          - { row: 1, col: 3 }
          - { row: 1, col: 1 }
        tone: "accent"
"#;

    let stack_map_list = r#"version: "0.1"
meta:
  slug: "algo-stack-map-list"
  title: "Monotonic Stack, Frequency Map & Linked List"
  subtitle: "Deterministic pure-vector dock for stack, queue, map, and linked list primitives"
  badges:
    - { text: "Time O(n)", tone: "success" }
    - { text: "Space O(n)", tone: "info" }
canvas:
  preset: "ppt-16x9"
theme:
  preset: "dracula"
card:
  kind: "single"
  filename: "src/mono_stack.rs"
  language: "rust"
  code: |
    while let Some(&top) = stack.last() {
      if temps[top] < temps[i] {
        ans[top] = i - top;
        stack.pop();
      } else { break; }
    }
    stack.push(i);
  cursor:
    match: "stack.push(i);"
  visual:
    placement: "right"
    title: "AUXILIARY STRUCTURES"
    items:
      - kind: "stack"
        label: "mono_stack"
        items: ["75", "71", "69"]
        tone: "warning"
        changed_top: true
      - kind: "queue"
        label: "bfs_q"
        items: ["n1", "n2", "n3"]
        tone: "info"
        changed_back: true
      - kind: "map"
        label: "seen"
        entries:
          - { key: "73", value: "0", tone: "info" }
          - { key: "74", value: "1", tone: "success", changed: true }
      - kind: "list"
        label: "lru"
        nodes: ["k1", "k2", "k3"]
        show_null: true
        pointers:
          - { name: "head", index: 0, tone: "info" }
          - { name: "curr", index: 1, tone: "accent" }
        highlights:
          - { index: 1, tone: "accent", changed: true }
"#;

    let mut engine = TextEngine::with_default_fonts();
    for (name, yaml, expected_side) in [
      ("sliding_window", sliding_window, VisualDockSide::Right),
      ("binary_search", binary_search, VisualDockSide::Bottom),
      ("dp_knapsack", dp_knapsack, VisualDockSide::Right),
      ("stack_map_list", stack_map_list, VisualDockSide::Right),
    ] {
      let doc = Document::from_yaml(yaml).unwrap_or_else(|e| panic!("parse {name}: {e}"));
      let report = validate_document(&doc, &mut engine);
      assert!(
        report.is_strict_ok(),
        "{name} must pass strict lint: {:?}",
        report.diagnostics
      );

      let layout = layout_document(&doc, &mut engine, TextRenderMode::UsvgExact)
        .unwrap_or_else(|e| panic!("layout {name}: {e}"));
      let vis = layout
        .visual
        .as_ref()
        .unwrap_or_else(|| panic!("{name} missing visual layout"));
      assert_eq!(vis.side, expected_side, "{name} unexpected dock side");

      // Verify stacked multi-pointers on binary_search got 3 distinct non-overlapping tiers.
      if name == "binary_search" {
        let VisualWidgetLayout::Array(ref arr) = vis.widgets[0] else {
          panic!("expected array");
        };
        let tiers: Vec<usize> = arr.pointers.iter().map(|p| p.tier).collect();
        assert_eq!(
          tiers,
          vec![0, 1, 2],
          "same-index pointers must stack cleanly"
        );
      }

      let svg = render_document_svg(&doc, &mut engine, SvgTarget::Web)
        .unwrap_or_else(|e| panic!("svg {name}: {e}"));
      assert!(
        !svg.contains("<foreignObject"),
        "{name} must not emit foreignObject"
      );
      assert!(
        svg.contains("id=\"visual-panel\""),
        "{name} missing visual-panel"
      );
      assert!(
        svg.contains("id=\"header-badges\""),
        "{name} missing header-badges"
      );
      assert!(
        svg.contains("class=\"execution-cursor\""),
        "{name} missing cursor"
      );

      let png =
        render_document_png(&doc, &mut engine, 2.0).unwrap_or_else(|e| panic!("png {name}: {e}"));
      assert!(png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));

      let pdf =
        render_document_pdf(&doc, &mut engine).unwrap_or_else(|e| panic!("pdf {name}: {e}"));
      let pdf_text = String::from_utf8_lossy(&pdf);
      assert!(pdf.starts_with(b"%PDF-"), "{name} invalid PDF header");
      assert!(
        !pdf_text.contains("/Subtype /Image"),
        "{name} PDF must contain ZERO raster images"
      );

      let pptx =
        export_document_pptx(&doc, &mut engine, 2.0).unwrap_or_else(|e| panic!("pptx {name}: {e}"));
      assert!(pptx.starts_with(b"PK\x03\x04"), "{name} invalid PPTX ZIP");
    }
  }

  #[cfg(all(feature = "bundled-fonts", feature = "animate"))]
  #[test]
  fn sequence_locks_visual_geometry_glides_pointers_and_cursor_and_exports_svg_anim_and_apng() {
    use crate::animate::{CompiledStoryboard, build_storyboard, export_animated_svg, export_apng};
    use crate::ir::Document;
    use crate::lint::validate_document;

    let raw = r#"version: "0.1"
meta:
  slug: "algo-anim-sliding"
  title: "Sliding Window · Animated Execution Trace"
  subtitle: "nums = [2, 3, 1, 2, 4, 3], target = 7"
  badges:
    - { text: "Time O(n)", tone: "success" }
    - { text: "Space O(1)", tone: "info" }
canvas:
  preset: "video-16x9"
theme:
  preset: "tokyo-night"
card:
  kind: "sequence"
  filename: "src/window.rs"
  language: "rust"
  fps: 30
  progress_badge: true
  steps:
    - id: "expand"
      title: "Step 1 · Expand R to index 3 (sum = 8)"
      duration_ms: 1400
      transition: "cut"
      transition_ms: 0
      code: |
        pub fn min_subarray(nums: &[i32], target: i32) -> usize {
          let (mut left, mut sum, mut best) = (0, 0, usize::MAX);
          for right in 0..nums.len() {
            sum += nums[right];
            while sum >= target {
              best = best.min(right - left + 1);
              sum -= nums[left];
              left += 1;
            }
          }
          best
        }
      cursor: { match: "sum += nums[right];" }
      visual:
        placement: "auto"
        title: "SLIDING WINDOW"
        note: "Expand right boundary until sum >= 7"
        items:
          - kind: "array"
            label: "nums"
            values: ["2", "3", "1", "2", "4", "3"]
            pointers:
              - { name: "L", index: 0, tone: "info" }
              - { name: "R", index: 3, tone: "accent" }
            ranges:
              - { start: 0, end: 3, label: "sum = 8", tone: "warning" }
            highlights:
              - { index: 3, tone: "warning", changed: true }
          - kind: "stack"
            label: "history"
            items: ["4"]
            tone: "info"
            changed_top: true
    - id: "shrink"
      title: "Step 2 · Shrink L to index 1 (sum = 6)"
      duration_ms: 1500
      transition: "magic-move"
      transition_ms: 600
      cursor: { match: "left += 1;" }
      visual:
        placement: "auto"
        title: "SLIDING WINDOW"
        note: "Evict nums[0] = 2 -> sum drops to 6 (< 7)"
        items:
          - kind: "array"
            label: "nums"
            values: ["2", "3", "1", "2", "4", "3"]
            pointers:
              - { name: "L", index: 1, tone: "info" }
              - { name: "R", index: 3, tone: "accent" }
            ranges:
              - { start: 1, end: 3, label: "sum = 6", tone: "success" }
            highlights:
              - { index: 0, dimmed: true }
              - { index: 1, tone: "success", changed: true }
          - kind: "stack"
            label: "history"
            items: ["4", "3"]
            tone: "success"
            changed_top: true
"#;

    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::from_yaml(raw).expect("parse animated algorithm sequence");
    let report = validate_document(&doc, &mut engine);
    assert!(
      report.is_strict_ok(),
      "algorithm sequence must pass strict lint: {:?}",
      report.diagnostics
    );

    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    assert_eq!(sb.steps.len(), 2);

    // Cross-step geometry locking: 0px jitter on code_x, visual side, visual rect height, card top.
    let s0 = &sb.steps[0].layout;
    let s1 = &sb.steps[1].layout;
    assert!((s0.card_rect.y - s1.card_rect.y).abs() < 0.01);
    assert!((s0.panes[0].code_x - s1.panes[0].code_x).abs() < 0.01);
    let v0 = s0.visual.as_ref().expect("step 0 visual");
    let v1 = s1.visual.as_ref().expect("step 1 visual");
    assert_eq!(v0.side, v1.side);
    assert!(
      (v0.rect.h - v1.rect.h).abs() < 0.5,
      "visual height must lock across steps: {} vs {}",
      v0.rect.h,
      v1.rect.h
    );

    // Mid-transition frame (t = 1400 + 300 = 1700ms, p = 0.5):
    // contains gliding execution cursor, gliding pointer `L`, header badges, and visual pulse ring.
    let compiled = CompiledStoryboard::compile(sb);
    let mid_svg = compiled.render_svg_at(
      1700,
      TextRenderMode::UsvgExact,
      crate::render::SvgTarget::Raster,
    );
    assert!(!mid_svg.contains("<foreignObject"));
    assert!(mid_svg.contains("id=\"header-badges\""));
    assert!(mid_svg.contains("class=\"execution-cursor\""));
    assert!(mid_svg.contains("id=\"visual-panel\""));
    assert!(mid_svg.contains("data-pointer=\"L\""));
    assert!(mid_svg.contains("class=\"visual-pulse\""));

    // Verify zero-JS Animated SVG export.
    let anim_svg = export_animated_svg(&compiled.storyboard);
    assert!(!anim_svg.contains("<script"));
    assert!(!anim_svg.contains("<foreignObject"));
    assert!(anim_svg.contains("id=\"visual-panel\""));

    // Verify pure-Rust transparent APNG export (valid PNG signature + acTL/fcTL/fdAT).
    let apng =
      export_apng(&compiled, engine.usvg_fontdb(), Some(15), 0.5, 8, 0).expect("export apng");
    assert!(apng.bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
    assert!(apng.bytes.windows(4).any(|w| w == b"acTL"));
    assert!(apng.bytes.windows(4).any(|w| w == b"fcTL"));
    assert!(apng.bytes.windows(4).any(|w| w == b"fdAT"));
  }

  #[cfg(all(
    feature = "bundled-fonts",
    feature = "export-pdf",
    feature = "export-pptx",
    feature = "animate"
  ))]
  #[test]
  fn tree_heap_swap_and_dijkstra_graph_render_zero_raster_pdf_pptx_and_magic_move() {
    use crate::animate::{CompiledStoryboard, build_storyboard, export_animated_svg, export_apng};
    use crate::export::pptx::export_document_pptx;
    use crate::ir::Document;
    use crate::lint::validate_document;
    use crate::render::{SvgTarget, render_document_pdf, render_document_png, render_document_svg};

    let heap_seq = r#"version: "0.1"
meta:
  slug: "heap-sift-up"
  title: "Min-Heap Sift-Up · Parent/Child Value Swap"
  subtitle: "Insert 1 into [2, 5, 4, 9, 7]"
  badges:
    - { text: "Push O(log n)", tone: "success" }
    - { text: "Binary Heap", tone: "accent" }
canvas:
  preset: "ppt-16x9"
theme:
  preset: "tokyo-night"
card:
  kind: "sequence"
  filename: "src/heap.rs"
  language: "rust"
  fps: 30
  steps:
    - id: "before_swap"
      title: "Step 1 · Compare child i=3 (val=1) with parent p=1 (val=5)"
      duration_ms: 1400
      transition: "cut"
      transition_ms: 0
      code: |
        pub fn sift_up(heap: &mut [i32], mut i: usize) {
          while i > 0 {
            let p = (i - 1) / 2;
            if heap[i] >= heap[p] { break; }
            heap.swap(i, p);
            i = p;
          }
        }
      cursor: { match: "if heap[i] >= heap[p] { break; }" }
      visual:
        placement: "auto"
        title: "MIN HEAP"
        note: "heap[3] = 1 < heap[1] = 5 -> swap with parent"
        items:
          - kind: "tree"
            label: "heap"
            nodes: ["2", "5", "4", "1", "7", "8"]
            show_indices: true
            pointers:
              - { name: "p", index: 1, tone: "info" }
              - { name: "i", index: 3, tone: "accent" }
            highlights:
              - { index: 1, tone: "info" }
              - { index: 3, tone: "accent", changed: true }
            active_edges: [3]
    - id: "after_swap"
      title: "Step 2 · Swap heap[3] <-> heap[1], advance i = 1"
      duration_ms: 1500
      transition: "magic-move"
      transition_ms: 600
      cursor: { match: "heap.swap(i, p);" }
      visual:
        placement: "auto"
        title: "MIN HEAP"
        note: "Value 1 rises to slot 1 -> next compare with root 2"
        items:
          - kind: "tree"
            label: "heap"
            nodes: ["2", "1", "4", "5", "7", "8"]
            show_indices: true
            pointers:
              - { name: "p", index: 0, tone: "info" }
              - { name: "i", index: 1, tone: "accent" }
            highlights:
              - { index: 1, tone: "success", changed: true }
              - { index: 3, tone: "info", changed: true }
            active_edges: [1]
"#;

    let dijkstra_seq = r#"version: "0.1"
meta:
  slug: "dijkstra-relax"
  title: "Dijkstra Shortest Path · Edge Relaxation"
  subtitle: "Directed weighted graph with bidirectional edge & distance badges"
  badges:
    - { text: "O((V+E) log V)", tone: "success" }
    - { text: "Graph", tone: "info" }
canvas:
  preset: "ppt-16x9"
theme:
  preset: "catppuccin-mocha"
card:
  kind: "sequence"
  filename: "src/dijkstra.py"
  language: "python"
  fps: 30
  steps:
    - id: "pop_a"
      title: "Step 1 · Pop A (d=0), relax A -> B (w=2)"
      duration_ms: 1400
      transition: "cut"
      transition_ms: 0
      code: |
        while pq:
          d, u = heapq.heappop(pq)
          for v, w in graph[u]:
            if d + w < dist[v]:
              dist[v] = d + w
              heapq.heappush(pq, (dist[v], v))
      cursor: { match: "if d + w < dist[v]:" }
      visual:
        placement: "auto"
        title: "SHORTEST PATH"
        note: "Relaxing A -> B improves dist[B] from ∞ to 2"
        items:
          - kind: "graph"
            label: "G"
            layout: "coords"
            directed: true
            nodes:
              - { id: "A", badge: "d=0", x: 0.12, y: 0.50, tone: "success" }
              - { id: "B", badge: "d=∞", x: 0.48, y: 0.18, tone: "warning" }
              - { id: "C", badge: "d=5", x: 0.48, y: 0.82 }
              - { id: "D", badge: "d=∞", x: 0.88, y: 0.50, dimmed: true }
            edges:
              - { from: "A", to: "B", weight: "2", active: true, tone: "accent" }
              - { from: "B", to: "A", weight: "6" }
              - { from: "A", to: "C", weight: "5" }
              - { from: "B", to: "D", weight: "3" }
              - { from: "C", to: "D", weight: "1" }
            pointers:
              - { name: "u", node: "A", tone: "accent" }
    - id: "relax_b"
      title: "Step 2 · dist[B] updated to 2, settle B -> relax B -> D"
      duration_ms: 1500
      transition: "magic-move"
      transition_ms: 600
      cursor: { match: "dist[v] = d + w" }
      visual:
        placement: "auto"
        title: "SHORTEST PATH"
        note: "dist[B] = 2 settled; B -> D improves dist[D] to 5"
        items:
          - kind: "graph"
            label: "G"
            layout: "coords"
            directed: true
            nodes:
              - { id: "A", badge: "d=0", x: 0.12, y: 0.50, tone: "success" }
              - { id: "B", badge: "d=2", x: 0.48, y: 0.18, tone: "success", changed: true }
              - { id: "C", badge: "d=5", x: 0.48, y: 0.82 }
              - { id: "D", badge: "d=5", x: 0.88, y: 0.50, tone: "accent", changed: true }
            edges:
              - { from: "A", to: "B", weight: "2", tone: "success" }
              - { from: "B", to: "A", weight: "6" }
              - { from: "A", to: "C", weight: "5" }
              - { from: "B", to: "D", weight: "3", active: true, tone: "accent" }
              - { from: "C", to: "D", weight: "1" }
            pointers:
              - { name: "u", node: "B", tone: "accent" }
"#;

    let mut engine = TextEngine::with_default_fonts();
    for (name, yaml, expected_class, expect_swap_flight) in [
      ("heap_sift_up", heap_seq, "class=\"visual-tree\"", true),
      (
        "dijkstra_relax",
        dijkstra_seq,
        "class=\"visual-graph\"",
        false,
      ),
    ] {
      let doc = Document::from_yaml(yaml).unwrap_or_else(|e| panic!("parse {name}: {e}"));
      let report = validate_document(&doc, &mut engine);
      assert!(
        report.is_strict_ok(),
        "{name} must pass strict lint: {:?}",
        report.diagnostics
      );

      let svg = render_document_svg(&doc, &mut engine, SvgTarget::Web).expect("svg");
      assert!(!svg.contains("<foreignObject"));
      assert!(
        svg.contains(expected_class),
        "{name} missing {expected_class}"
      );

      let png = render_document_png(&doc, &mut engine, 2.0).expect("png");
      assert!(png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));

      let pdf = render_document_pdf(&doc, &mut engine).expect("pdf");
      assert!(pdf.starts_with(b"%PDF-"));
      assert!(
        !String::from_utf8_lossy(&pdf).contains("/Subtype /Image"),
        "{name} PDF must contain ZERO raster images"
      );

      let pptx = export_document_pptx(&doc, &mut engine, 2.0).expect("pptx");
      assert!(pptx.starts_with(b"PK\x03\x04"));

      let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
      let v0 = sb.steps[0].layout.visual.as_ref().expect("v0");
      let v1 = sb.steps[1].layout.visual.as_ref().expect("v1");
      assert_eq!(v0.side, v1.side);
      assert!((v0.rect.h - v1.rect.h).abs() < 0.5);

      let compiled = CompiledStoryboard::compile(sb);
      let mid_svg = compiled.render_svg_at(1700, TextRenderMode::UsvgExact, SvgTarget::Raster);
      assert!(mid_svg.contains(expected_class));
      assert!(mid_svg.contains("class=\"visual-pulse\""));
      if expect_swap_flight {
        assert!(
          mid_svg.contains("class=\"tree-swap-flight\""),
          "heap swap transition must emit Bezier swap flight labels"
        );
      }

      let anim_svg = export_animated_svg(&compiled.storyboard);
      assert!(!anim_svg.contains("<script"));
      assert!(!anim_svg.contains("<foreignObject"));
      assert!(anim_svg.contains(expected_class));

      let apng = export_apng(&compiled, engine.usvg_fontdb(), Some(12), 0.5, 8, 0).expect("apng");
      assert!(apng.bytes.windows(4).any(|w| w == b"acTL"));
    }
  }
}
