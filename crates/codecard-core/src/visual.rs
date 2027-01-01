//! Pure-Rust deterministic layout and zero-`<foreignObject>` SVG painter for
//! declarative algorithm data-structure panels (`VisualPanel`: `array`, `matrix`,
//! `stack`, `queue`, `map`, `list`).
//!
//! Designed for publication-grade clarity across SVG, high-DPI transparent PNG,
//! 0-raster vector PDF, PPTX, 1080p Alpha video, and `< 4 MiB` WASM.

use std::fmt::Write as _;

use crate::animate::magic_move::{ease_in_out_cubic, ease_magic_move, lerp, lerp_rect};
use crate::highlight::{FontStyle, StyledSpan};
use crate::ir::{
  MapEntry, MatrixCoord, PointerPosition, Tone, VisualArray, VisualGraph, VisualList, VisualMap,
  VisualMatrix, VisualPanel, VisualPlacement, VisualPointer, VisualQueue, VisualStack, VisualTree,
  VisualWidget,
};
use crate::layout::{LayoutMetrics, LineMissingGlyph, Rect};
use crate::render::{emit_text_runs, escape_xml, lerp_color};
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

/// Laid-out binary tree / heap widget (placeholder box enriched in S14.2 with full vector geometry).
#[derive(Debug, Clone, PartialEq)]
pub struct VisualTreeLayout {
  pub label: Option<WidgetLabelLayout>,
  pub rect: Rect,
}

/// Laid-out small teaching graph widget (enriched in S14.2 with full vector geometry).
#[derive(Debug, Clone, PartialEq)]
pub struct VisualGraphLayout {
  pub label: Option<WidgetLabelLayout>,
  pub rect: Rect,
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
      VisualWidget::Tree(tree) => VisualWidgetLayout::Tree(layout_tree_audit(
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
      VisualWidget::Graph(graph) => VisualWidgetLayout::Graph(layout_graph_audit(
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

#[allow(clippy::too_many_arguments)]
fn layout_array(
  arr: &VisualArray,
  path: &str,
  x: f32,
  y: f32,
  avail_w: f32,
  base_font_size: f32,
  custom_font: Option<&str>,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> VisualArrayLayout {
  let mut cy = y;
  let label = layout_widget_label(
    arr.label.as_deref(),
    &format!("{path}.label"),
    x,
    cy,
    base_font_size,
    custom_font,
    theme,
    text_engine,
    mode,
    metrics,
  )
  .map(|(lbl, next_y)| {
    cy = next_y;
    lbl
  });

  if arr.values.is_empty() {
    let (empty_runs, empty_x, empty_y, box_h) = layout_empty_placeholder(
      "(empty array)",
      x,
      cy,
      base_font_size,
      custom_font,
      theme,
      text_engine,
      mode,
    );
    return VisualArrayLayout {
      label,
      rect: Rect::new(x, y, avail_w, (cy + box_h - y).max(24.0)),
      cells: Vec::new(),
      pointers: Vec::new(),
      ranges: Vec::new(),
      empty_runs,
      empty_x,
      empty_y,
    };
  }

  let n = arr.values.len();
  let mut cell_font = (base_font_size * 0.86).clamp(12.0, 17.5);
  let gap = if n > 10 { 3.0f32 } else { 5.0f32 };

  // Compute ideal cell width and gracefully scale down if array is wide.
  let max_val_w = arr
    .values
    .iter()
    .map(|v| {
      text_engine.measure_text(
        v,
        FontRole::Code,
        cell_font,
        FontStyle {
          bold: true,
          italic: false,
          underline: false,
        },
        custom_font,
      )
    })
    .fold(14.0f32, f32::max);
  let max_cell_w = ((avail_w - gap * (n.saturating_sub(1) as f32)) / (n as f32)).max(24.0);
  let ideal_cell_w = if avail_w > 640.0 {
    (max_val_w + 28.0).clamp(52.0, 82.0)
  } else {
    (max_val_w + 22.0).clamp(42.0, 74.0)
  };
  let cell_w = ideal_cell_w.min(max_cell_w);
  if max_val_w + 10.0 > cell_w && max_val_w > 1.0 {
    let ratio = ((cell_w - 10.0).max(12.0) / max_val_w).clamp(0.65, 1.0);
    cell_font = (cell_font * ratio).max(10.5);
  }
  let cell_h = (cell_font + 18.0).clamp(32.0, 42.0);

  // Measure pointers first to determine vertical lanes above and below the array.
  let ptr_font = (base_font_size * 0.66).clamp(10.0, 12.5);
  let ptr_pill_h = (ptr_font + 9.0).clamp(19.0, 23.0);
  let ptr_stack_gap = 4.0f32;
  let ptr_arrow_h = 9.0f32;

  let cell_centers: Vec<f32> = (0..n)
    .map(|i| x + (i as f32) * (cell_w + gap) + cell_w * 0.5)
    .collect();

  let top_raw: Vec<&VisualPointer> = arr
    .pointers
    .iter()
    .filter(|p| p.position == PointerPosition::Top && p.index < n)
    .collect();
  let bot_raw: Vec<&VisualPointer> = arr
    .pointers
    .iter()
    .filter(|p| p.position == PointerPosition::Bottom && p.index < n)
    .collect();

  let top_packed = pack_pointer_tiers(
    &top_raw,
    &cell_centers,
    x,
    avail_w,
    ptr_font,
    ptr_pill_h,
    theme,
    text_engine,
    mode,
    path,
    metrics,
  );
  let bot_packed = pack_pointer_tiers(
    &bot_raw,
    &cell_centers,
    x,
    avail_w,
    ptr_font,
    ptr_pill_h,
    theme,
    text_engine,
    mode,
    path,
    metrics,
  );

  let top_tiers = top_packed.iter().map(|p| p.tier + 1).max().unwrap_or(0);
  let top_lane_h = if top_tiers > 0 {
    (top_tiers as f32) * ptr_pill_h
      + (top_tiers.saturating_sub(1) as f32) * ptr_stack_gap
      + ptr_arrow_h
      + 3.0
  } else if !arr.ranges.is_empty() {
    4.0
  } else {
    0.0
  };

  let cells_y = cy + top_lane_h;
  let mut pointers = Vec::with_capacity(top_packed.len() + bot_packed.len());
  for p in top_packed {
    let tier_f = p.tier as f32;
    let pill_y = cells_y - ptr_arrow_h - 2.0 - ptr_pill_h - tier_f * (ptr_pill_h + ptr_stack_gap);
    pointers.push(VisualPointerLayout {
      name: p.name,
      index: p.index,
      tone: p.tone,
      position: PointerPosition::Top,
      tier: p.tier,
      pill_rect: Rect::new(p.pill_x, pill_y, p.pill_w, ptr_pill_h),
      text_x: p.pill_x + (p.pill_w - p.text_w) * 0.5,
      text_y: pill_y + ptr_pill_h * 0.5 + ptr_font * 0.34,
      runs: p.runs,
      target_x: p.target_x,
      target_y: cells_y - 2.0,
      stem_y: pill_y + ptr_pill_h,
    });
  }

  // Lay out array cells and optional index row.
  let idx_font = (base_font_size * 0.62).clamp(9.5, 12.0);
  let muted_fg = visual_muted_fg(theme);
  let mut cells = Vec::with_capacity(n);
  for (i, val) in arr.values.iter().enumerate() {
    let cx = x + (i as f32) * (cell_w + gap);
    let hl = arr.highlights.iter().rev().find(|h| h.index == i);
    let tone = hl.map(|h| h.tone);
    let changed = hl.is_some_and(|h| h.changed);
    let dimmed = hl.is_some_and(|h| h.dimmed);

    let cell_bg = if let Some(t) = tone
      && !dimmed
    {
      visual_cell_highlight_bg(theme, t)
    } else if dimmed {
      theme.fold_bg
    } else {
      theme.card_bg
    };
    let fg = visual_cell_text_fg(theme, cell_bg);
    let span = StyledSpan {
      text: val.clone(),
      color: fg,
      bg: None,
      style: FontStyle {
        bold: changed || (tone.is_some() && !dimmed),
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: val.len(),
    };
    let shaped =
      text_engine.shape_spans(&[span], FontRole::Code, cell_font, custom_font, false, mode);
    record_missing_glyphs(
      &format!("{path}.values[{i}]"),
      &shaped.missing_glyphs,
      metrics,
    );
    let text_x = cx + ((cell_w - shaped.width) * 0.5).max(3.0);
    let text_y = cells_y + cell_h * 0.5 + cell_font * 0.35;

    let (index_x, index_y, index_runs) = if arr.show_indices {
      let idx_str = i.to_string();
      let idx_span = StyledSpan {
        text: idx_str.clone(),
        color: muted_fg,
        bg: None,
        style: FontStyle::default(),
        byte_start: 0,
        byte_end: idx_str.len(),
      };
      let idx_shaped = text_engine.shape_spans(
        &[idx_span],
        FontRole::Code,
        idx_font,
        custom_font,
        false,
        mode,
      );
      let ix = cx + ((cell_w - idx_shaped.width) * 0.5).max(1.0);
      let iy = cells_y + cell_h + idx_font + 4.0;
      (Some(ix), Some(iy), idx_shaped.runs)
    } else {
      (None, None, Vec::new())
    };

    cells.push(VisualCellLayout {
      index: i,
      value: val.clone(),
      rect: Rect::new(cx, cells_y, cell_w, cell_h),
      text_x,
      text_y,
      runs: shaped.runs,
      tone,
      changed,
      dimmed,
      index_x,
      index_y,
      index_runs,
    });
  }

  let mut bottom_y = if arr.show_indices {
    cells_y + cell_h + idx_font + 7.0
  } else {
    cells_y + cell_h + 4.0
  };

  // Optional bottom pointers (anchored directly below indices so pointers stay close to cells).
  let bot_tiers = bot_packed.iter().map(|p| p.tier + 1).max().unwrap_or(0);
  if bot_tiers > 0 {
    let arrow_anchor_y = bottom_y + 1.0;
    for p in bot_packed {
      let tier_f = p.tier as f32;
      let pill_y = arrow_anchor_y + ptr_arrow_h + tier_f * (ptr_pill_h + ptr_stack_gap);
      pointers.push(VisualPointerLayout {
        name: p.name,
        index: p.index,
        tone: p.tone,
        position: PointerPosition::Bottom,
        tier: p.tier,
        pill_rect: Rect::new(p.pill_x, pill_y, p.pill_w, ptr_pill_h),
        text_x: p.pill_x + (p.pill_w - p.text_w) * 0.5,
        text_y: pill_y + ptr_pill_h * 0.5 + ptr_font * 0.34,
        runs: p.runs,
        target_x: p.target_x,
        target_y: arrow_anchor_y,
        stem_y: pill_y,
      });
    }
    bottom_y = arrow_anchor_y
      + ptr_arrow_h
      + (bot_tiers as f32) * ptr_pill_h
      + (bot_tiers.saturating_sub(1) as f32) * ptr_stack_gap
      + 4.0;
  }

  // Optional contiguous range brackets (`[start..=end]`) stacked cleanly below.
  let range_font = (base_font_size * 0.66).clamp(10.0, 12.5);
  let mut ranges = Vec::new();
  for (ri, r) in arr.ranges.iter().enumerate() {
    if r.start > r.end || r.end >= n {
      continue;
    }
    let left_cell = &cells[r.start];
    let right_cell = &cells[r.end];
    let band_x = left_cell.rect.x - 3.0;
    let band_w = right_cell.rect.right() - left_cell.rect.x + 6.0;
    let band_rect = Rect::new(band_x, cells_y - 3.0, band_w, cell_h + 6.0);
    let bracket_x1 = left_cell.rect.x + 2.0;
    let bracket_x2 = right_cell.rect.right() - 2.0;
    let bracket_y = bottom_y + 6.0;

    let (label_rect, label_x, label_y, label_runs, lane_h) =
      if let Some(lbl) = r.label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let fg = theme.callout_label_fg(r.tone);
        let span = StyledSpan {
          text: lbl.to_string(),
          color: fg,
          bg: None,
          style: FontStyle {
            bold: true,
            italic: false,
            underline: false,
          },
          byte_start: 0,
          byte_end: lbl.len(),
        };
        let shaped = text_engine.shape_spans(&[span], FontRole::Ui, range_font, None, true, mode);
        record_missing_glyphs(
          &format!("{path}.ranges[{ri}].label"),
          &shaped.missing_glyphs,
          metrics,
        );
        let pill_w = shaped.width + 14.0;
        let pill_h = (range_font + 8.0).clamp(18.0, 22.0);
        let mid_x = (bracket_x1 + bracket_x2) * 0.5;
        let rx = (mid_x - pill_w * 0.5).clamp(x, (x + avail_w - pill_w).max(x));
        let ry = bracket_y + 4.0;
        (
          Some(Rect::new(rx, ry, pill_w, pill_h)),
          rx + 7.0,
          ry + pill_h * 0.5 + range_font * 0.34,
          shaped.runs,
          pill_h + 12.0,
        )
      } else {
        (None, 0.0, 0.0, Vec::new(), 12.0)
      };

    ranges.push(VisualRangeLayout {
      start: r.start,
      end: r.end,
      label: r.label.clone(),
      tone: r.tone,
      band_rect,
      bracket_x1,
      bracket_x2,
      bracket_y,
      label_rect,
      label_x,
      label_y,
      label_runs,
    });
    bottom_y += lane_h;
  }

  let total_w = ((n as f32) * cell_w + (n.saturating_sub(1) as f32) * gap).min(avail_w);
  VisualArrayLayout {
    label,
    rect: Rect::new(x, y, total_w.max(avail_w), (bottom_y - y).max(32.0)),
    cells,
    pointers,
    ranges,
    empty_runs: Vec::new(),
    empty_x: 0.0,
    empty_y: 0.0,
  }
}

#[allow(clippy::too_many_arguments)]
fn layout_matrix(
  mat: &VisualMatrix,
  path: &str,
  x: f32,
  y: f32,
  avail_w: f32,
  base_font_size: f32,
  custom_font: Option<&str>,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> VisualMatrixLayout {
  let mut cy = y;
  let label = layout_widget_label(
    mat.label.as_deref(),
    &format!("{path}.label"),
    x,
    cy,
    base_font_size,
    custom_font,
    theme,
    text_engine,
    mode,
    metrics,
  )
  .map(|(lbl, next_y)| {
    cy = next_y;
    lbl
  });

  let row_count = mat.rows.len();
  let col_count = mat.rows.first().map_or(0, Vec::len);
  if row_count == 0 || col_count == 0 {
    return VisualMatrixLayout {
      label,
      rect: Rect::new(x, y, avail_w, (cy - y + 24.0).max(24.0)),
      tone: mat.tone,
      col_headers: Vec::new(),
      row_headers: Vec::new(),
      cells: Vec::new(),
      arrows: Vec::new(),
    };
  }

  let mut cell_font = (base_font_size * 0.80).clamp(11.5, 16.0);
  let hdr_font = (base_font_size * 0.66).clamp(10.0, 12.5);
  let gap = if mat.sources.is_empty() {
    4.0f32
  } else {
    10.0f32
  };
  let muted_fg = visual_muted_fg(theme);

  let row_hdr_w = if mat.row_headers.is_empty() {
    0.0
  } else {
    mat
      .row_headers
      .iter()
      .map(|h| {
        text_engine.measure_text(
          h,
          FontRole::Code,
          hdr_font,
          FontStyle {
            bold: true,
            italic: false,
            underline: false,
          },
          custom_font,
        )
      })
      .fold(20.0f32, f32::max)
      + 14.0
  };

  let grid_x = x + row_hdr_w;
  let grid_avail_w = (avail_w - row_hdr_w).max(120.0);

  let mut max_content_w = 14.0f32;
  for row in &mat.rows {
    for v in row {
      let w = text_engine.measure_text(
        v,
        FontRole::Code,
        cell_font,
        FontStyle {
          bold: true,
          italic: false,
          underline: false,
        },
        custom_font,
      );
      max_content_w = max_content_w.max(w);
    }
  }
  for h in &mat.col_headers {
    let w = text_engine.measure_text(
      h,
      FontRole::Code,
      hdr_font,
      FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      custom_font,
    );
    max_content_w = max_content_w.max(w);
  }

  let max_cell_w =
    ((grid_avail_w - gap * (col_count.saturating_sub(1) as f32)) / (col_count as f32)).max(24.0);
  let cell_w = (max_content_w + 18.0).clamp(38.0, 68.0).min(max_cell_w);
  if max_content_w + 8.0 > cell_w && max_content_w > 1.0 {
    let ratio = ((cell_w - 8.0).max(12.0) / max_content_w).clamp(0.65, 1.0);
    cell_font = (cell_font * ratio).max(10.0);
  }
  let cell_h = (cell_font + 14.0).clamp(28.0, 36.0);

  // Optional column headers row.
  let mut col_headers = Vec::new();
  if !mat.col_headers.is_empty() {
    let hy = cy + hdr_font * 0.90;
    for (c, hdr) in mat.col_headers.iter().take(col_count).enumerate() {
      let span = StyledSpan {
        text: hdr.clone(),
        color: muted_fg,
        bg: None,
        style: FontStyle {
          bold: true,
          italic: false,
          underline: false,
        },
        byte_start: 0,
        byte_end: hdr.len(),
      };
      let shaped =
        text_engine.shape_spans(&[span], FontRole::Code, hdr_font, custom_font, false, mode);
      record_missing_glyphs(
        &format!("{path}.col_headers[{c}]"),
        &shaped.missing_glyphs,
        metrics,
      );
      let hx = grid_x + (c as f32) * (cell_w + gap) + ((cell_w - shaped.width) * 0.5).max(0.0);
      col_headers.push((hx, hy, shaped.runs));
    }
    cy += hdr_font + 8.0;
  }

  let grid_y = cy;

  // Optional row headers column.
  let mut row_headers = Vec::new();
  for (r, hdr) in mat.row_headers.iter().take(row_count).enumerate() {
    let span = StyledSpan {
      text: hdr.clone(),
      color: muted_fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: hdr.len(),
    };
    let shaped =
      text_engine.shape_spans(&[span], FontRole::Code, hdr_font, custom_font, false, mode);
    record_missing_glyphs(
      &format!("{path}.row_headers[{r}]"),
      &shaped.missing_glyphs,
      metrics,
    );
    let hx = (grid_x - 8.0 - shaped.width).max(x);
    let hy = grid_y + (r as f32) * (cell_h + gap) + cell_h * 0.5 + hdr_font * 0.34;
    row_headers.push((hx, hy, shaped.runs));
  }

  // Matrix cells.
  let mut cells = Vec::with_capacity(row_count * col_count);
  for (r, row) in mat.rows.iter().enumerate() {
    for (c, val) in row.iter().take(col_count).enumerate() {
      let cx = grid_x + (c as f32) * (cell_w + gap);
      let cell_y = grid_y + (r as f32) * (cell_h + gap);
      let is_active = mat.active == Some(MatrixCoord { row: r, col: c });
      let is_source = mat.sources.contains(&MatrixCoord { row: r, col: c });
      let hl = mat
        .highlights
        .iter()
        .rev()
        .find(|h| h.row == r && h.col == c);
      let changed = hl.is_some_and(|h| h.changed) || is_active;
      let dimmed = hl.is_some_and(|h| h.dimmed) && !is_active && !is_source;
      let tone = if is_active {
        Some(mat.tone)
      } else if let Some(h) = hl {
        Some(h.tone)
      } else if is_source {
        Some(Tone::Info)
      } else {
        None
      };

      let cell_bg = if let Some(t) = tone
        && !dimmed
      {
        visual_cell_highlight_bg(theme, t)
      } else if dimmed {
        theme.fold_bg
      } else {
        theme.card_bg
      };
      let fg = visual_cell_text_fg(theme, cell_bg);
      let span = StyledSpan {
        text: val.clone(),
        color: fg,
        bg: None,
        style: FontStyle {
          bold: is_active || is_source || changed,
          italic: false,
          underline: false,
        },
        byte_start: 0,
        byte_end: val.len(),
      };
      let shaped =
        text_engine.shape_spans(&[span], FontRole::Code, cell_font, custom_font, false, mode);
      record_missing_glyphs(
        &format!("{path}.rows[{r}][{c}]"),
        &shaped.missing_glyphs,
        metrics,
      );
      cells.push(MatrixCellLayout {
        row: r,
        col: c,
        value: val.clone(),
        rect: Rect::new(cx, cell_y, cell_w, cell_h),
        text_x: cx + ((cell_w - shaped.width) * 0.5).max(2.0),
        text_y: cell_y + cell_h * 0.5 + cell_font * 0.35,
        runs: shaped.runs,
        tone,
        is_active,
        is_source,
        changed,
        dimmed,
      });
    }
  }

  // Dependency arrows from each source cell to `active`.
  let mut arrows = Vec::new();
  if let Some(active) = mat.active
    && active.row < row_count
    && active.col < col_count
  {
    let active_rect = Rect::new(
      grid_x + (active.col as f32) * (cell_w + gap),
      grid_y + (active.row as f32) * (cell_h + gap),
      cell_w,
      cell_h,
    );
    let ax = active_rect.x + active_rect.w * 0.5;
    let ay = active_rect.y + active_rect.h * 0.5;

    for &src in &mat.sources {
      if src == active || src.row >= row_count || src.col >= col_count {
        continue;
      }
      let src_rect = Rect::new(
        grid_x + (src.col as f32) * (cell_w + gap),
        grid_y + (src.row as f32) * (cell_h + gap),
        cell_w,
        cell_h,
      );
      let sx = src_rect.x + src_rect.w * 0.5;
      let sy = src_rect.y + src_rect.h * 0.5;
      let dx = ax - sx;
      let dy = ay - sy;
      let dist = (dx * dx + dy * dy).sqrt().max(1.0);
      let ux = dx / dist;
      let uy = dy / dist;

      // Trim cleanly at each cell border so arrows never obscure cell values.
      let trim_x = (cell_w * 0.46).min(dist * 0.36);
      let trim_y = (cell_h * 0.46).min(dist * 0.36);
      let start_x = sx + ux * trim_x;
      let start_y = sy + uy * trim_y;
      let end_x = ax - ux * trim_x;
      let end_y = ay - uy * trim_y;

      // Slight curved bow for multi-step or diagonal transitions so overlapping arrows stay distinct.
      let is_adjacent_ortho = (src.row == active.row && src.col.abs_diff(active.col) == 1)
        || (src.col == active.col && src.row.abs_diff(active.row) == 1);
      let bow = if is_adjacent_ortho { 0.0 } else { 12.0 };
      let mid_x = (start_x + end_x) * 0.5 - uy * bow;
      let mid_y = (start_y + end_y) * 0.5 + ux * bow;

      arrows.push(MatrixArrowLayout {
        from: src,
        to: active,
        start_x,
        start_y,
        ctrl_x: mid_x,
        ctrl_y: mid_y,
        end_x,
        end_y,
        tone: mat.tone,
      });
    }
  }

  let bottom_y = grid_y + (row_count as f32) * cell_h + (row_count.saturating_sub(1) as f32) * gap;
  VisualMatrixLayout {
    label,
    rect: Rect::new(x, y, avail_w, (bottom_y - y + 2.0).max(36.0)),
    tone: mat.tone,
    col_headers,
    row_headers,
    cells,
    arrows,
  }
}

#[allow(clippy::too_many_arguments)]
fn layout_stack(
  st: &VisualStack,
  path: &str,
  x: f32,
  y: f32,
  avail_w: f32,
  base_font_size: f32,
  custom_font: Option<&str>,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> VisualStackLayout {
  let mut cy = y;
  let label = layout_widget_label(
    st.label.as_deref(),
    &format!("{path}.label"),
    x,
    cy,
    base_font_size,
    custom_font,
    theme,
    text_engine,
    mode,
    metrics,
  )
  .map(|(lbl, next_y)| {
    cy = next_y;
    lbl
  });

  if st.items.is_empty() {
    let (empty_runs, empty_x, empty_y, box_h) = layout_empty_placeholder(
      "(empty stack)",
      x,
      cy,
      base_font_size,
      custom_font,
      theme,
      text_engine,
      mode,
    );
    return VisualStackLayout {
      label,
      rect: Rect::new(x, y, avail_w, (cy + box_h - y).max(24.0)),
      container_rect: Rect::new(x, cy, 120.0, box_h),
      tone: st.tone,
      cells: Vec::new(),
      top_badge_rect: None,
      top_badge_x: 0.0,
      top_badge_y: 0.0,
      top_badge_runs: Vec::new(),
      empty_runs,
      empty_x,
      empty_y,
    };
  }

  let n = st.items.len();
  let mut cell_font = (base_font_size * 0.82).clamp(11.5, 16.0);
  let badge_font = (base_font_size * 0.62).clamp(9.5, 11.5);
  let top_pill_h = (badge_font + 8.0).clamp(18.0, 21.0);
  let pad = 6.0f32;
  let gap = 5.0f32;
  let inner_avail = (avail_w - pad * 2.0 - 12.0).max(120.0);

  let max_w = st
    .items
    .iter()
    .map(|v| {
      text_engine.measure_text(
        v,
        FontRole::Code,
        cell_font,
        FontStyle {
          bold: true,
          italic: false,
          underline: false,
        },
        custom_font,
      )
    })
    .fold(14.0f32, f32::max);
  let max_cell_w = ((inner_avail - gap * (n.saturating_sub(1) as f32)) / (n as f32)).max(28.0);
  let cell_w = (max_w + 20.0).clamp(44.0, 76.0).min(max_cell_w);
  if max_w + 8.0 > cell_w && max_w > 1.0 {
    cell_font = (cell_font * ((cell_w - 8.0).max(12.0) / max_w)).max(10.0);
  }
  let cell_h = (cell_font + 14.0).clamp(28.0, 36.0);

  // Reserve space above for `TOP` badge.
  let container_y = cy + top_pill_h + 6.0;
  let container_h = cell_h + pad * 2.0;
  let cells_y = container_y + pad;

  let mut cells = Vec::with_capacity(n);
  for (i, item) in st.items.iter().enumerate() {
    let is_top = i + 1 == n;
    let cx = x + pad + (i as f32) * (cell_w + gap);
    let tone = is_top.then_some(st.tone);
    let changed = is_top && st.changed_top;
    let cell_bg = if let Some(t) = tone {
      visual_cell_highlight_bg(theme, t)
    } else {
      theme.card_bg
    };
    let fg = visual_cell_text_fg(theme, cell_bg);
    let span = StyledSpan {
      text: item.clone(),
      color: fg,
      bg: None,
      style: FontStyle {
        bold: is_top,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: item.len(),
    };
    let shaped =
      text_engine.shape_spans(&[span], FontRole::Code, cell_font, custom_font, false, mode);
    record_missing_glyphs(
      &format!("{path}.items[{i}]"),
      &shaped.missing_glyphs,
      metrics,
    );
    cells.push(VisualCellLayout {
      index: i,
      value: item.clone(),
      rect: Rect::new(cx, cells_y, cell_w, cell_h),
      text_x: cx + ((cell_w - shaped.width) * 0.5).max(3.0),
      text_y: cells_y + cell_h * 0.5 + cell_font * 0.35,
      runs: shaped.runs,
      tone,
      changed,
      dimmed: false,
      index_x: None,
      index_y: None,
      index_runs: Vec::new(),
    });
  }

  let container_w =
    (pad * 2.0 + (n as f32) * cell_w + (n.saturating_sub(1) as f32) * gap + 6.0).min(avail_w);
  let container_rect = Rect::new(x, container_y, container_w, container_h);

  // `TOP` badge centered above the rightmost (top) item.
  let pal = theme.tone(st.tone);
  let top_span = StyledSpan {
    text: "TOP".to_string(),
    color: pal.badge_fg,
    bg: None,
    style: FontStyle {
      bold: true,
      italic: false,
      underline: false,
    },
    byte_start: 0,
    byte_end: 3,
  };
  let top_shaped = text_engine.shape_spans(&[top_span], FontRole::Ui, badge_font, None, true, mode);
  let pill_w = top_shaped.width + 12.0;
  let last_cx = cells.last().map_or(x + 24.0, |c| c.rect.x + c.rect.w * 0.5);
  let bx = (last_cx - pill_w * 0.5).clamp(x, (x + avail_w - pill_w).max(x));
  let by = cy;

  VisualStackLayout {
    label,
    rect: Rect::new(x, y, avail_w, (container_rect.bottom() - y + 2.0).max(40.0)),
    container_rect,
    tone: st.tone,
    cells,
    top_badge_rect: Some(Rect::new(bx, by, pill_w, top_pill_h)),
    top_badge_x: bx + 6.0,
    top_badge_y: by + top_pill_h * 0.5 + badge_font * 0.34,
    top_badge_runs: top_shaped.runs,
    empty_runs: Vec::new(),
    empty_x: 0.0,
    empty_y: 0.0,
  }
}

#[allow(clippy::too_many_arguments)]
fn layout_queue(
  q: &VisualQueue,
  path: &str,
  x: f32,
  y: f32,
  avail_w: f32,
  base_font_size: f32,
  custom_font: Option<&str>,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> VisualQueueLayout {
  let mut cy = y;
  let label = layout_widget_label(
    q.label.as_deref(),
    &format!("{path}.label"),
    x,
    cy,
    base_font_size,
    custom_font,
    theme,
    text_engine,
    mode,
    metrics,
  )
  .map(|(lbl, next_y)| {
    cy = next_y;
    lbl
  });

  if q.items.is_empty() {
    let (empty_runs, empty_x, empty_y, box_h) = layout_empty_placeholder(
      "(empty queue)",
      x,
      cy,
      base_font_size,
      custom_font,
      theme,
      text_engine,
      mode,
    );
    return VisualQueueLayout {
      label,
      rect: Rect::new(x, y, avail_w, (cy + box_h - y).max(24.0)),
      container_rect: Rect::new(x, cy, 120.0, box_h),
      tone: q.tone,
      cells: Vec::new(),
      front_badge_rect: None,
      front_badge_x: 0.0,
      front_badge_y: 0.0,
      front_badge_runs: Vec::new(),
      back_badge_rect: None,
      back_badge_x: 0.0,
      back_badge_y: 0.0,
      back_badge_runs: Vec::new(),
      empty_runs,
      empty_x,
      empty_y,
    };
  }

  let n = q.items.len();
  let mut cell_font = (base_font_size * 0.82).clamp(11.5, 16.0);
  let badge_font = (base_font_size * 0.60).clamp(9.5, 11.5);
  let pill_h = (badge_font + 8.0).clamp(18.0, 21.0);
  let pad = 6.0f32;
  let gap = 5.0f32;
  let inner_avail = (avail_w - pad * 2.0).max(120.0);

  let max_w = q
    .items
    .iter()
    .map(|v| {
      text_engine.measure_text(
        v,
        FontRole::Code,
        cell_font,
        FontStyle {
          bold: true,
          italic: false,
          underline: false,
        },
        custom_font,
      )
    })
    .fold(14.0f32, f32::max);
  let max_cell_w = ((inner_avail - gap * (n.saturating_sub(1) as f32)) / (n as f32)).max(28.0);
  let cell_w = (max_w + 20.0).clamp(44.0, 76.0).min(max_cell_w);
  if max_w + 8.0 > cell_w && max_w > 1.0 {
    cell_font = (cell_font * ((cell_w - 8.0).max(12.0) / max_w)).max(10.0);
  }
  let cell_h = (cell_font + 14.0).clamp(28.0, 36.0);

  let container_y = cy + pill_h + 6.0;
  let container_h = cell_h + pad * 2.0;
  let cells_y = container_y + pad;

  let mut cells = Vec::with_capacity(n);
  for (i, item) in q.items.iter().enumerate() {
    let is_front = i == 0;
    let is_back = i + 1 == n;
    let cx = x + pad + (i as f32) * (cell_w + gap);
    let tone = if is_front {
      Some(Tone::Info)
    } else if is_back {
      Some(q.tone)
    } else {
      None
    };
    let changed = (is_front && q.changed_front) || (is_back && q.changed_back);
    let cell_bg = if let Some(t) = tone {
      visual_cell_highlight_bg(theme, t)
    } else {
      theme.card_bg
    };
    let fg = visual_cell_text_fg(theme, cell_bg);
    let span = StyledSpan {
      text: item.clone(),
      color: fg,
      bg: None,
      style: FontStyle {
        bold: is_front || is_back,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: item.len(),
    };
    let shaped =
      text_engine.shape_spans(&[span], FontRole::Code, cell_font, custom_font, false, mode);
    record_missing_glyphs(
      &format!("{path}.items[{i}]"),
      &shaped.missing_glyphs,
      metrics,
    );
    cells.push(VisualCellLayout {
      index: i,
      value: item.clone(),
      rect: Rect::new(cx, cells_y, cell_w, cell_h),
      text_x: cx + ((cell_w - shaped.width) * 0.5).max(3.0),
      text_y: cells_y + cell_h * 0.5 + cell_font * 0.35,
      runs: shaped.runs,
      tone,
      changed,
      dimmed: false,
      index_x: None,
      index_y: None,
      index_runs: Vec::new(),
    });
  }

  let container_w =
    (pad * 2.0 + (n as f32) * cell_w + (n.saturating_sub(1) as f32) * gap).min(avail_w);
  let container_rect = Rect::new(x, container_y, container_w, container_h);

  // `FRONT` badge over index 0 and `BACK` badge over last index (avoid overlap when n == 1).
  let front_pal = theme.tone(Tone::Info);
  let front_span = StyledSpan {
    text: "FRONT".to_string(),
    color: front_pal.badge_fg,
    bg: None,
    style: FontStyle {
      bold: true,
      italic: false,
      underline: false,
    },
    byte_start: 0,
    byte_end: 5,
  };
  let front_shaped =
    text_engine.shape_spans(&[front_span], FontRole::Ui, badge_font, None, true, mode);
  let front_w = front_shaped.width + 12.0;
  let fx = x;

  let back_pal = theme.tone(q.tone);
  let back_span = StyledSpan {
    text: "BACK".to_string(),
    color: back_pal.badge_fg,
    bg: None,
    style: FontStyle {
      bold: true,
      italic: false,
      underline: false,
    },
    byte_start: 0,
    byte_end: 4,
  };
  let back_shaped =
    text_engine.shape_spans(&[back_span], FontRole::Ui, badge_font, None, true, mode);
  let back_w = back_shaped.width + 12.0;
  let bx = (container_rect.right() - back_w).max(fx + front_w + 6.0);

  VisualQueueLayout {
    label,
    rect: Rect::new(x, y, avail_w, (container_rect.bottom() - y + 2.0).max(40.0)),
    container_rect,
    tone: q.tone,
    cells,
    front_badge_rect: Some(Rect::new(fx, cy, front_w, pill_h)),
    front_badge_x: fx + 6.0,
    front_badge_y: cy + pill_h * 0.5 + badge_font * 0.34,
    front_badge_runs: front_shaped.runs,
    back_badge_rect: if n > 1 {
      Some(Rect::new(bx, cy, back_w, pill_h))
    } else {
      None
    },
    back_badge_x: bx + 6.0,
    back_badge_y: cy + pill_h * 0.5 + badge_font * 0.34,
    back_badge_runs: if n > 1 { back_shaped.runs } else { Vec::new() },
    empty_runs: Vec::new(),
    empty_x: 0.0,
    empty_y: 0.0,
  }
}

#[allow(clippy::too_many_arguments)]
fn layout_map(
  mp: &VisualMap,
  path: &str,
  x: f32,
  y: f32,
  avail_w: f32,
  base_font_size: f32,
  custom_font: Option<&str>,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> VisualMapLayout {
  let mut cy = y;
  let label = layout_widget_label(
    mp.label.as_deref(),
    &format!("{path}.label"),
    x,
    cy,
    base_font_size,
    custom_font,
    theme,
    text_engine,
    mode,
    metrics,
  )
  .map(|(lbl, next_y)| {
    cy = next_y;
    lbl
  });

  if mp.entries.is_empty() {
    let (empty_runs, empty_x, empty_y, box_h) = layout_empty_placeholder(
      "(empty map)",
      x,
      cy,
      base_font_size,
      custom_font,
      theme,
      text_engine,
      mode,
    );
    return VisualMapLayout {
      label,
      rect: Rect::new(x, y, avail_w, (cy + box_h - y).max(24.0)),
      entries: Vec::new(),
      empty_runs,
      empty_x,
      empty_y,
    };
  }

  let font_sz = (base_font_size * 0.78).clamp(11.0, 15.0);
  let pill_h = (font_sz + 13.0).clamp(26.0, 32.0);
  let gap_x = 8.0f32;
  let gap_y = 7.0f32;
  let seg_pad = 9.0f32;

  let mut cur_x = x;
  let mut cur_y = cy;
  let mut entries = Vec::with_capacity(mp.entries.len());

  for (idx, entry) in mp.entries.iter().enumerate() {
    let MapEntry {
      key,
      value,
      tone,
      changed,
      dimmed,
    } = entry;
    let key_bg = if let Some(t) = *tone
      && !*dimmed
    {
      theme.callout_pill_bg(t)
    } else {
      theme.chrome_bg
    };
    let key_fg = if let Some(t) = *tone
      && !*dimmed
    {
      theme.callout_label_fg(t)
    } else {
      visual_cell_text_fg(theme, key_bg)
    };
    let val_fg = visual_cell_text_fg(theme, theme.card_bg);

    let key_span = StyledSpan {
      text: key.clone(),
      color: key_fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: key.len(),
    };
    let key_shaped = text_engine.shape_spans(
      &[key_span],
      FontRole::Code,
      font_sz,
      custom_font,
      false,
      mode,
    );
    record_missing_glyphs(
      &format!("{path}.entries[{idx}].key"),
      &key_shaped.missing_glyphs,
      metrics,
    );

    let val_span = StyledSpan {
      text: value.clone(),
      color: val_fg,
      bg: None,
      style: FontStyle {
        bold: *changed,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: value.len(),
    };
    let val_shaped = text_engine.shape_spans(
      &[val_span],
      FontRole::Code,
      font_sz,
      custom_font,
      false,
      mode,
    );
    record_missing_glyphs(
      &format!("{path}.entries[{idx}].value"),
      &val_shaped.missing_glyphs,
      metrics,
    );

    let dot_extra = if *changed { 10.0 } else { 0.0 };
    let key_w = key_shaped.width + seg_pad * 2.0;
    let val_w = val_shaped.width + seg_pad * 2.0 + dot_extra;
    let pill_w = (key_w + val_w).min(avail_w);

    if cur_x > x + 0.5 && cur_x + pill_w > x + avail_w + 0.5 {
      cur_x = x;
      cur_y += pill_h + gap_y;
    }

    let split_x = cur_x + key_w.min(pill_w * 0.6);
    let baseline = cur_y + pill_h * 0.5 + font_sz * 0.35;
    entries.push(MapEntryLayout {
      key: key.clone(),
      value: value.clone(),
      rect: Rect::new(cur_x, cur_y, pill_w, pill_h),
      split_x,
      key_x: cur_x + seg_pad,
      key_y: baseline,
      key_runs: key_shaped.runs,
      val_x: split_x + seg_pad,
      val_y: baseline,
      val_runs: val_shaped.runs,
      tone: *tone,
      changed: *changed,
      dimmed: *dimmed,
    });
    cur_x += pill_w + gap_x;
  }

  let bottom_y = cur_y + pill_h;
  VisualMapLayout {
    label,
    rect: Rect::new(x, y, avail_w, (bottom_y - y + 2.0).max(30.0)),
    entries,
    empty_runs: Vec::new(),
    empty_x: 0.0,
    empty_y: 0.0,
  }
}

#[allow(clippy::too_many_arguments)]
fn layout_list(
  list: &VisualList,
  path: &str,
  x: f32,
  y: f32,
  avail_w: f32,
  base_font_size: f32,
  custom_font: Option<&str>,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> VisualListLayout {
  let mut cy = y;
  let label = layout_widget_label(
    list.label.as_deref(),
    &format!("{path}.label"),
    x,
    cy,
    base_font_size,
    custom_font,
    theme,
    text_engine,
    mode,
    metrics,
  )
  .map(|(lbl, next_y)| {
    cy = next_y;
    lbl
  });

  let n = list.nodes.len();
  let mut node_font = (base_font_size * 0.82).clamp(11.5, 16.5);
  let null_font = (base_font_size * 0.68).clamp(10.0, 12.5);
  let muted_fg = visual_muted_fg(theme);

  let null_span = StyledSpan {
    text: "null".to_string(),
    color: muted_fg,
    bg: None,
    style: FontStyle {
      bold: false,
      italic: true,
      underline: false,
    },
    byte_start: 0,
    byte_end: 4,
  };
  let null_shaped = text_engine.shape_spans(
    &[null_span],
    FontRole::Code,
    null_font,
    custom_font,
    false,
    mode,
  );
  let null_w = if list.show_null {
    null_shaped.width + 16.0
  } else {
    0.0
  };

  if n == 0 {
    let null_h = (null_font + 14.0).clamp(26.0, 32.0);
    let null_rect = Some(Rect::new(x, cy, null_w.max(46.0), null_h));
    return VisualListLayout {
      label,
      rect: Rect::new(x, y, avail_w, (cy + null_h - y + 2.0).max(30.0)),
      nodes: Vec::new(),
      links: Vec::new(),
      null_rect,
      null_x: x + 8.0,
      null_y: cy + null_h * 0.5 + null_font * 0.34,
      null_runs: null_shaped.runs,
      pointers: Vec::new(),
    };
  }

  let link_gap = if n > 6 { 18.0f32 } else { 24.0f32 };
  let link_count = if list.show_null {
    n
  } else {
    n.saturating_sub(1)
  };
  let fixed_overhead = (link_count as f32) * link_gap + null_w;
  let avail_nodes_w = (avail_w - fixed_overhead).max((n as f32) * 32.0);

  let max_val_w = list
    .nodes
    .iter()
    .map(|v| {
      text_engine.measure_text(
        v,
        FontRole::Code,
        node_font,
        FontStyle {
          bold: true,
          italic: false,
          underline: false,
        },
        custom_font,
      )
    })
    .fold(14.0f32, f32::max);
  let max_node_w = (avail_nodes_w / (n as f32)).max(32.0);
  let node_w = (max_val_w + 24.0).clamp(46.0, 78.0).min(max_node_w);
  if max_val_w + 10.0 > node_w && max_val_w > 1.0 {
    node_font = (node_font * ((node_w - 10.0).max(12.0) / max_val_w)).max(10.0);
  }
  let node_h = (node_font + 16.0).clamp(30.0, 40.0);

  // Pack Top / Bottom pointers above and below nodes using the same anti-collision packer.
  let ptr_font = (base_font_size * 0.66).clamp(10.0, 12.5);
  let ptr_pill_h = (ptr_font + 9.0).clamp(19.0, 23.0);
  let ptr_stack_gap = 4.0f32;
  let ptr_arrow_h = 9.0f32;

  let node_centers: Vec<f32> = (0..n)
    .map(|i| x + (i as f32) * (node_w + link_gap) + node_w * 0.5)
    .collect();
  let top_raw: Vec<&VisualPointer> = list
    .pointers
    .iter()
    .filter(|p| p.position == PointerPosition::Top && p.index < n)
    .collect();
  let bot_raw: Vec<&VisualPointer> = list
    .pointers
    .iter()
    .filter(|p| p.position == PointerPosition::Bottom && p.index < n)
    .collect();
  let top_packed = pack_pointer_tiers(
    &top_raw,
    &node_centers,
    x,
    avail_w,
    ptr_font,
    ptr_pill_h,
    theme,
    text_engine,
    mode,
    path,
    metrics,
  );
  let bot_packed = pack_pointer_tiers(
    &bot_raw,
    &node_centers,
    x,
    avail_w,
    ptr_font,
    ptr_pill_h,
    theme,
    text_engine,
    mode,
    path,
    metrics,
  );

  let top_tiers = top_packed.iter().map(|p| p.tier + 1).max().unwrap_or(0);
  let top_lane_h = if top_tiers > 0 {
    (top_tiers as f32) * ptr_pill_h
      + (top_tiers.saturating_sub(1) as f32) * ptr_stack_gap
      + ptr_arrow_h
      + 3.0
  } else {
    0.0
  };
  let nodes_y = cy + top_lane_h;

  let mut pointers = Vec::with_capacity(top_packed.len() + bot_packed.len());
  for p in top_packed {
    let tier_f = p.tier as f32;
    let pill_y = nodes_y - ptr_arrow_h - 2.0 - ptr_pill_h - tier_f * (ptr_pill_h + ptr_stack_gap);
    pointers.push(VisualPointerLayout {
      name: p.name,
      index: p.index,
      tone: p.tone,
      position: PointerPosition::Top,
      tier: p.tier,
      pill_rect: Rect::new(p.pill_x, pill_y, p.pill_w, ptr_pill_h),
      text_x: p.pill_x + (p.pill_w - p.text_w) * 0.5,
      text_y: pill_y + ptr_pill_h * 0.5 + ptr_font * 0.34,
      runs: p.runs,
      target_x: p.target_x,
      target_y: nodes_y - 2.0,
      stem_y: pill_y + ptr_pill_h,
    });
  }

  let mut nodes = Vec::with_capacity(n);
  let mut links = Vec::with_capacity(link_count);
  let mid_y = nodes_y + node_h * 0.5;
  for (i, val) in list.nodes.iter().enumerate() {
    let nx = x + (i as f32) * (node_w + link_gap);
    let hl = list.highlights.iter().rev().find(|h| h.index == i);
    let tone = hl.map(|h| h.tone);
    let changed = hl.is_some_and(|h| h.changed);
    let dimmed = hl.is_some_and(|h| h.dimmed);
    let cell_bg = if let Some(t) = tone
      && !dimmed
    {
      visual_cell_highlight_bg(theme, t)
    } else if dimmed {
      theme.fold_bg
    } else {
      theme.card_bg
    };
    let fg = visual_cell_text_fg(theme, cell_bg);
    let span = StyledSpan {
      text: val.clone(),
      color: fg,
      bg: None,
      style: FontStyle {
        bold: changed || (tone.is_some() && !dimmed),
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: val.len(),
    };
    let shaped =
      text_engine.shape_spans(&[span], FontRole::Code, node_font, custom_font, false, mode);
    record_missing_glyphs(
      &format!("{path}.nodes[{i}]"),
      &shaped.missing_glyphs,
      metrics,
    );
    nodes.push(VisualCellLayout {
      index: i,
      value: val.clone(),
      rect: Rect::new(nx, nodes_y, node_w, node_h),
      text_x: nx + ((node_w - shaped.width) * 0.5).max(3.0),
      text_y: nodes_y + node_h * 0.5 + node_font * 0.35,
      runs: shaped.runs,
      tone,
      changed,
      dimmed,
      index_x: None,
      index_y: None,
      index_runs: Vec::new(),
    });
    if i + 1 < n || list.show_null {
      links.push((nx + node_w + 2.0, mid_y, nx + node_w + link_gap - 2.0));
    }
  }

  let (null_rect, null_x, null_y, null_runs) = if list.show_null {
    let nx = x + (n as f32) * (node_w + link_gap);
    let nh = (node_h - 6.0).max(24.0);
    let ny = nodes_y + (node_h - nh) * 0.5;
    (
      Some(Rect::new(nx, ny, null_w, nh)),
      nx + 8.0,
      ny + nh * 0.5 + null_font * 0.34,
      null_shaped.runs,
    )
  } else {
    (None, 0.0, 0.0, Vec::new())
  };

  let mut bottom_y = nodes_y + node_h + 4.0;
  let bot_tiers = bot_packed.iter().map(|p| p.tier + 1).max().unwrap_or(0);
  if bot_tiers > 0 {
    let arrow_anchor_y = bottom_y;
    for p in bot_packed {
      let tier_f = p.tier as f32;
      let pill_y = arrow_anchor_y + ptr_arrow_h + tier_f * (ptr_pill_h + ptr_stack_gap);
      pointers.push(VisualPointerLayout {
        name: p.name,
        index: p.index,
        tone: p.tone,
        position: PointerPosition::Bottom,
        tier: p.tier,
        pill_rect: Rect::new(p.pill_x, pill_y, p.pill_w, ptr_pill_h),
        text_x: p.pill_x + (p.pill_w - p.text_w) * 0.5,
        text_y: pill_y + ptr_pill_h * 0.5 + ptr_font * 0.34,
        runs: p.runs,
        target_x: p.target_x,
        target_y: arrow_anchor_y,
        stem_y: pill_y,
      });
    }
    bottom_y = arrow_anchor_y
      + ptr_arrow_h
      + (bot_tiers as f32) * ptr_pill_h
      + (bot_tiers.saturating_sub(1) as f32) * ptr_stack_gap
      + 4.0;
  }

  VisualListLayout {
    label,
    rect: Rect::new(x, y, avail_w, (bottom_y - y).max(32.0)),
    nodes,
    links,
    null_rect,
    null_x,
    null_y,
    null_runs,
    pointers,
  }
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

#[allow(clippy::too_many_arguments)]
fn layout_tree_audit(
  tree: &VisualTree,
  path: &str,
  x: f32,
  y: f32,
  avail_w: f32,
  base_font_size: f32,
  custom_font: Option<&str>,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> VisualTreeLayout {
  let mut cy = y;
  let label = layout_widget_label(
    tree.label.as_deref(),
    &format!("{path}.label"),
    x,
    cy,
    base_font_size,
    custom_font,
    theme,
    text_engine,
    mode,
    metrics,
  )
  .map(|(lbl, next_y)| {
    cy = next_y;
    lbl
  });
  let sz = (base_font_size * 0.80).clamp(11.0, 15.5);
  for (ni, slot) in tree.nodes.iter().enumerate() {
    if let Some(val) = slot.as_deref() {
      let span = StyledSpan {
        text: val.to_string(),
        color: theme.text_fg,
        bg: None,
        style: FontStyle::default(),
        byte_start: 0,
        byte_end: val.len(),
      };
      let shaped = text_engine.shape_spans(&[span], FontRole::Code, sz, custom_font, false, mode);
      record_missing_glyphs(
        &format!("{path}.nodes[{ni}]"),
        &shaped.missing_glyphs,
        metrics,
      );
    }
  }
  for (pi, ptr) in tree.pointers.iter().enumerate() {
    let span = StyledSpan {
      text: ptr.name.clone(),
      color: theme.text_fg,
      bg: None,
      style: FontStyle::default(),
      byte_start: 0,
      byte_end: ptr.name.len(),
    };
    let shaped = text_engine.shape_spans(&[span], FontRole::Ui, sz, None, true, mode);
    record_missing_glyphs(
      &format!("{path}.pointers[{pi}].name"),
      &shaped.missing_glyphs,
      metrics,
    );
  }
  VisualTreeLayout {
    label,
    rect: Rect::new(x, y, avail_w, (cy - y + 48.0).max(48.0)),
  }
}

#[allow(clippy::too_many_arguments)]
fn layout_graph_audit(
  graph: &VisualGraph,
  path: &str,
  x: f32,
  y: f32,
  avail_w: f32,
  base_font_size: f32,
  custom_font: Option<&str>,
  theme: &ResolvedTheme,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
  metrics: &mut LayoutMetrics,
) -> VisualGraphLayout {
  let mut cy = y;
  let label = layout_widget_label(
    graph.label.as_deref(),
    &format!("{path}.label"),
    x,
    cy,
    base_font_size,
    custom_font,
    theme,
    text_engine,
    mode,
    metrics,
  )
  .map(|(lbl, next_y)| {
    cy = next_y;
    lbl
  });
  let sz = (base_font_size * 0.80).clamp(11.0, 15.5);
  for (ni, node) in graph.nodes.iter().enumerate() {
    let text = node.label.as_deref().unwrap_or(&node.id);
    let span = StyledSpan {
      text: text.to_string(),
      color: theme.text_fg,
      bg: None,
      style: FontStyle::default(),
      byte_start: 0,
      byte_end: text.len(),
    };
    let shaped = text_engine.shape_spans(&[span], FontRole::Code, sz, custom_font, false, mode);
    record_missing_glyphs(
      &format!("{path}.nodes[{ni}]"),
      &shaped.missing_glyphs,
      metrics,
    );
    if let Some(badge) = node.badge.as_deref() {
      let bspan = StyledSpan {
        text: badge.to_string(),
        color: theme.text_fg,
        bg: None,
        style: FontStyle::default(),
        byte_start: 0,
        byte_end: badge.len(),
      };
      let bshaped = text_engine.shape_spans(&[bspan], FontRole::Code, sz, custom_font, false, mode);
      record_missing_glyphs(
        &format!("{path}.nodes[{ni}].badge"),
        &bshaped.missing_glyphs,
        metrics,
      );
    }
  }
  for (ei, edge) in graph.edges.iter().enumerate() {
    if let Some(weight) = edge.weight.as_deref() {
      let wspan = StyledSpan {
        text: weight.to_string(),
        color: theme.text_fg,
        bg: None,
        style: FontStyle::default(),
        byte_start: 0,
        byte_end: weight.len(),
      };
      let wshaped = text_engine.shape_spans(&[wspan], FontRole::Code, sz, custom_font, false, mode);
      record_missing_glyphs(
        &format!("{path}.edges[{ei}].weight"),
        &wshaped.missing_glyphs,
        metrics,
      );
    }
  }
  for (pi, ptr) in graph.pointers.iter().enumerate() {
    let pspan = StyledSpan {
      text: ptr.name.clone(),
      color: theme.text_fg,
      bg: None,
      style: FontStyle::default(),
      byte_start: 0,
      byte_end: ptr.name.len(),
    };
    let pshaped = text_engine.shape_spans(&[pspan], FontRole::Ui, sz, None, true, mode);
    record_missing_glyphs(
      &format!("{path}.pointers[{pi}].name"),
      &pshaped.missing_glyphs,
      metrics,
    );
  }
  VisualGraphLayout {
    label,
    rect: Rect::new(x, y, avail_w, (cy - y + 48.0).max(48.0)),
  }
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
      }
      VisualWidgetLayout::Graph(g) => {
        if let Some(ref mut lbl) = g.label {
          lbl.y += dy;
        }
        g.rect.y += dy;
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
      VisualWidgetLayout::Tree(t) => emit_widget_label(svg, t.label.as_ref(), text_mode),
      VisualWidgetLayout::Graph(g) => emit_widget_label(svg, g.label.as_ref(), text_mode),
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

fn emit_array(
  svg: &mut String,
  arr: &VisualArrayLayout,
  theme: &ResolvedTheme,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-array\">\n");
  emit_widget_label(svg, arr.label.as_ref(), text_mode);

  if arr.cells.is_empty() {
    emit_empty_box(
      svg,
      arr.rect.x,
      arr.empty_y - 16.0,
      &arr.empty_runs,
      arr.empty_x,
      arr.empty_y,
      theme,
      text_mode,
    );
    svg.push_str("      </g>\n");
    return;
  }

  // Range highlight backdrop frames behind cells.
  for r in &arr.ranges {
    let pal = theme.tone(r.tone);
    let b = r.band_rect;
    let _ = writeln!(
      svg,
      r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="8" ry="8" fill="{}" fill-opacity="{:.3}" stroke="{}" stroke-opacity="0.55" stroke-width="1.2"/>"##,
      b.x,
      b.y,
      b.w,
      b.h,
      pal.fill.to_hex(),
      if theme.is_light { 0.08 } else { 0.13 },
      pal.stroke.to_hex()
    );
  }

  // Array cells + optional index numbers.
  for cell in &arr.cells {
    emit_visual_cell(svg, cell, theme, pulse_ring, text_mode);
    if let (Some(ix), Some(iy)) = (cell.index_x, cell.index_y) {
      let op = if cell.dimmed { 0.55 } else { 1.0 };
      emit_text_runs(
        svg,
        &cell.index_runs,
        ix,
        iy,
        op,
        false,
        text_mode,
        "        ",
      );
    }
  }

  // Range brackets & labels.
  for r in &arr.ranges {
    let pal = theme.tone(r.tone);
    let stroke = pal.stroke.to_hex();
    let y = r.bracket_y;
    let _ = writeln!(
      svg,
      r##"        <path d="M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}" fill="none" stroke="{stroke}" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"##,
      r.bracket_x1,
      y - 4.0,
      r.bracket_x1,
      y,
      r.bracket_x2,
      y,
      r.bracket_x2,
      y - 4.0
    );
    if let Some(lr) = r.label_rect {
      let bg = theme.callout_pill_bg(r.tone);
      let _ = writeln!(
        svg,
        r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="5" ry="5" fill="{}" stroke="{stroke}" stroke-opacity="0.5" stroke-width="1"/>"##,
        lr.x,
        lr.y,
        lr.w,
        lr.h,
        bg.to_hex()
      );
      emit_text_runs(
        svg,
        &r.label_runs,
        r.label_x,
        r.label_y,
        1.0,
        true,
        text_mode,
        "        ",
      );
    }
  }

  // Stacked named pointers (two-pass: all stems/arrowheads behind all pills so stems never cut across stacked badges).
  for ptr in &arr.pointers {
    let has_lower_same_idx = arr
      .pointers
      .iter()
      .any(|o| o.index == ptr.index && o.position == ptr.position && o.tier < ptr.tier);
    emit_visual_pointer_stem(svg, ptr, theme, 1.0, !has_lower_same_idx);
  }
  for ptr in &arr.pointers {
    emit_visual_pointer_pill(svg, ptr, theme, 1.0, text_mode);
  }
  svg.push_str("      </g>\n");
}

fn emit_matrix(
  svg: &mut String,
  mat: &VisualMatrixLayout,
  theme: &ResolvedTheme,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-matrix\">\n");
  emit_widget_label(svg, mat.label.as_ref(), text_mode);

  for (hx, hy, runs) in &mat.col_headers {
    emit_text_runs(svg, runs, *hx, *hy, 1.0, false, text_mode, "        ");
  }
  for (hx, hy, runs) in &mat.row_headers {
    emit_text_runs(svg, runs, *hx, *hy, 1.0, false, text_mode, "        ");
  }

  for cell in &mat.cells {
    let r = cell.rect;
    let (fill, stroke, stroke_w, stroke_op, text_op) = if cell.dimmed {
      (
        theme.fold_bg.to_hex(),
        theme.border.to_hex(),
        1.0,
        0.55,
        if theme.is_light { 0.60 } else { 0.48 },
      )
    } else if cell.is_active {
      let t = cell.tone.unwrap_or(mat.tone);
      let pal = theme.tone(t);
      (
        visual_cell_highlight_bg(theme, t).to_hex(),
        pal.stroke.to_hex(),
        2.0,
        1.0,
        1.0,
      )
    } else if let Some(t) = cell.tone {
      let pal = theme.tone(t);
      (
        visual_cell_highlight_bg(theme, t).to_hex(),
        pal.stroke.to_hex(),
        1.4,
        0.85,
        1.0,
      )
    } else {
      (
        theme.card_bg.to_hex(),
        theme.border.to_hex(),
        1.1,
        0.85,
        1.0,
      )
    };

    if let Some(u) = pulse_ring
      && (cell.is_active || cell.changed)
    {
      let t = cell.tone.unwrap_or(mat.tone);
      emit_cell_pulse_ring(svg, r, theme.tone(t).stroke, u);
    }

    let _ = writeln!(
      svg,
      r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="5" ry="5" fill="{fill}" stroke="{stroke}" stroke-opacity="{stroke_op:.2}" stroke-width="{stroke_w:.1}"/>"##,
      r.x, r.y, r.w, r.h
    );
    if cell.is_active || cell.changed {
      let dot_col = theme.tone(cell.tone.unwrap_or(mat.tone)).stroke.to_hex();
      let _ = writeln!(
        svg,
        r##"        <circle cx="{:.1}" cy="{:.1}" r="2.6" fill="{dot_col}"/>"##,
        r.right() - 5.5,
        r.y + 5.5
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

  // Dependency source -> active arrows drawn cleanly over cell margins.
  for arrow in &mat.arrows {
    let color = theme.tone(arrow.tone).stroke.to_hex();
    let _ = writeln!(
      svg,
      r##"        <path d="M {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1}" fill="none" stroke="{color}" stroke-width="1.6" stroke-opacity="0.90" stroke-linecap="round"/>"##,
      arrow.start_x, arrow.start_y, arrow.ctrl_x, arrow.ctrl_y, arrow.end_x, arrow.end_y
    );
    // Tangent at end of quadratic Bezier is `(end - ctrl)`.
    emit_arrowhead(
      svg,
      arrow.ctrl_x,
      arrow.ctrl_y,
      arrow.end_x,
      arrow.end_y,
      6.0,
      &color,
    );
  }

  svg.push_str("      </g>\n");
}

fn emit_stack(
  svg: &mut String,
  st: &VisualStackLayout,
  theme: &ResolvedTheme,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-stack\">\n");
  emit_widget_label(svg, st.label.as_ref(), text_mode);

  if st.cells.is_empty() {
    emit_empty_box(
      svg,
      st.container_rect.x,
      st.container_rect.y,
      &st.empty_runs,
      st.empty_x,
      st.empty_y,
      theme,
      text_mode,
    );
    svg.push_str("      </g>\n");
    return;
  }

  // Open-right U-frame container representing a LIFO stack.
  let c = st.container_rect;
  let border = theme.border.to_hex();
  let _ = writeln!(
    svg,
    r##"        <path d="M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}" fill="none" stroke="{border}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"##,
    c.right(),
    c.y,
    c.x,
    c.y,
    c.x,
    c.bottom(),
    c.right(),
    c.bottom()
  );

  for cell in &st.cells {
    emit_visual_cell(svg, cell, theme, pulse_ring, text_mode);
  }

  if let Some(br) = st.top_badge_rect {
    let pal = theme.tone(st.tone);
    let _ = writeln!(
      svg,
      r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{}"/>"##,
      br.x,
      br.y,
      br.w,
      br.h,
      br.h * 0.5,
      pal.badge_bg.to_hex()
    );
    emit_text_runs(
      svg,
      &st.top_badge_runs,
      st.top_badge_x,
      st.top_badge_y,
      1.0,
      true,
      text_mode,
      "        ",
    );
  }

  svg.push_str("      </g>\n");
}

fn emit_queue(
  svg: &mut String,
  q: &VisualQueueLayout,
  theme: &ResolvedTheme,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-queue\">\n");
  emit_widget_label(svg, q.label.as_ref(), text_mode);

  if q.cells.is_empty() {
    emit_empty_box(
      svg,
      q.container_rect.x,
      q.container_rect.y,
      &q.empty_runs,
      q.empty_x,
      q.empty_y,
      theme,
      text_mode,
    );
    svg.push_str("      </g>\n");
    return;
  }

  // Open-ended FIFO top and bottom channel rails.
  let c = q.container_rect;
  let border = theme.border.to_hex();
  let _ = writeln!(
    svg,
    r##"        <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{border}" stroke-width="1.6" stroke-linecap="round"/>"##,
    c.x,
    c.y,
    c.right(),
    c.y
  );
  let _ = writeln!(
    svg,
    r##"        <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{border}" stroke-width="1.6" stroke-linecap="round"/>"##,
    c.x,
    c.bottom(),
    c.right(),
    c.bottom()
  );

  for cell in &q.cells {
    emit_visual_cell(svg, cell, theme, pulse_ring, text_mode);
  }

  if let Some(fr) = q.front_badge_rect {
    let pal = theme.tone(Tone::Info);
    let _ = writeln!(
      svg,
      r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{}"/>"##,
      fr.x,
      fr.y,
      fr.w,
      fr.h,
      fr.h * 0.5,
      pal.badge_bg.to_hex()
    );
    emit_text_runs(
      svg,
      &q.front_badge_runs,
      q.front_badge_x,
      q.front_badge_y,
      1.0,
      true,
      text_mode,
      "        ",
    );
  }
  if let Some(br) = q.back_badge_rect {
    let pal = theme.tone(q.tone);
    let _ = writeln!(
      svg,
      r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{}"/>"##,
      br.x,
      br.y,
      br.w,
      br.h,
      br.h * 0.5,
      pal.badge_bg.to_hex()
    );
    emit_text_runs(
      svg,
      &q.back_badge_runs,
      q.back_badge_x,
      q.back_badge_y,
      1.0,
      true,
      text_mode,
      "        ",
    );
  }

  svg.push_str("      </g>\n");
}

fn emit_map(
  svg: &mut String,
  mp: &VisualMapLayout,
  theme: &ResolvedTheme,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-map\">\n");
  emit_widget_label(svg, mp.label.as_ref(), text_mode);

  if mp.entries.is_empty() {
    emit_empty_box(
      svg,
      mp.rect.x,
      mp.empty_y - 16.0,
      &mp.empty_runs,
      mp.empty_x,
      mp.empty_y,
      theme,
      text_mode,
    );
    svg.push_str("      </g>\n");
    return;
  }

  for entry in &mp.entries {
    let r = entry.rect;
    let op = if entry.dimmed {
      if theme.is_light { 0.60 } else { 0.48 }
    } else {
      1.0
    };
    let key_bg = if let Some(t) = entry.tone
      && !entry.dimmed
    {
      theme.callout_pill_bg(t)
    } else {
      theme.chrome_bg
    };
    let stroke = if let Some(t) = entry.tone
      && !entry.dimmed
    {
      theme.tone(t).stroke
    } else {
      theme.border
    };
    let stroke_w = if entry.changed { 1.7 } else { 1.1 };

    if let Some(u) = pulse_ring
      && entry.changed
    {
      let col = theme.tone(entry.tone.unwrap_or(Tone::Accent)).stroke;
      emit_cell_pulse_ring(svg, r, col, u);
    }

    let _ = writeln!(svg, r##"        <g opacity="{op:.2}">"##);
    let _ = writeln!(
      svg,
      r##"          <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" ry="6" fill="{}"/>"##,
      r.x,
      r.y,
      r.w,
      r.h,
      theme.card_bg.to_hex()
    );
    let key_w = (entry.split_x - r.x).max(8.0);
    let kr = 6.0f32.min(key_w * 0.5).min(r.h * 0.5);
    let _ = writeln!(
      svg,
      r##"          <path d="M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1} L {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1} Z" fill="{}"/>"##,
      r.x + kr,
      r.y,
      entry.split_x,
      r.y,
      entry.split_x,
      r.bottom(),
      r.x + kr,
      r.bottom(),
      r.x,
      r.bottom(),
      r.x,
      r.bottom() - kr,
      r.x,
      r.y + kr,
      r.x,
      r.y,
      r.x + kr,
      r.y,
      key_bg.to_hex()
    );
    let _ = writeln!(
      svg,
      r##"          <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{}" stroke-width="1"/>"##,
      entry.split_x,
      r.y,
      entry.split_x,
      r.bottom(),
      theme.border.to_hex()
    );
    let _ = writeln!(
      svg,
      r##"          <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" ry="6" fill="none" stroke="{}" stroke-width="{stroke_w:.1}"/>"##,
      r.x,
      r.y,
      r.w,
      r.h,
      stroke.to_hex()
    );
    if entry.changed {
      let dot_col = theme
        .tone(entry.tone.unwrap_or(Tone::Accent))
        .stroke
        .to_hex();
      let _ = writeln!(
        svg,
        r##"          <circle cx="{:.1}" cy="{:.1}" r="2.8" fill="{dot_col}"/>"##,
        r.right() - 7.0,
        r.y + r.h * 0.5
      );
    }
    emit_text_runs(
      svg,
      &entry.key_runs,
      entry.key_x,
      entry.key_y,
      1.0,
      false,
      text_mode,
      "          ",
    );
    emit_text_runs(
      svg,
      &entry.val_runs,
      entry.val_x,
      entry.val_y,
      1.0,
      false,
      text_mode,
      "          ",
    );
    svg.push_str("        </g>\n");
  }

  svg.push_str("      </g>\n");
}

fn emit_list(
  svg: &mut String,
  list: &VisualListLayout,
  theme: &ResolvedTheme,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-list\">\n");
  emit_widget_label(svg, list.label.as_ref(), text_mode);

  for node in &list.nodes {
    emit_visual_cell(svg, node, theme, pulse_ring, text_mode);
  }

  let arrow_col = visual_muted_fg(theme).to_hex();
  for &(x1, y, x2) in &list.links {
    let _ = writeln!(
      svg,
      r##"        <line x1="{x1:.1}" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="{arrow_col}" stroke-width="1.5" stroke-linecap="round"/>"##,
      (x2 - 4.0).max(x1)
    );
    emit_arrowhead(svg, x1, y, x2, y, 5.5, &arrow_col);
  }

  if let Some(nr) = list.null_rect {
    let _ = writeln!(
      svg,
      r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" ry="6" fill="{}" stroke="{}" stroke-dasharray="3,2" stroke-width="1"/>"##,
      nr.x,
      nr.y,
      nr.w,
      nr.h,
      theme.fold_bg.to_hex(),
      theme.border.to_hex()
    );
    emit_text_runs(
      svg,
      &list.null_runs,
      list.null_x,
      list.null_y,
      1.0,
      false,
      text_mode,
      "        ",
    );
  }

  for ptr in &list.pointers {
    let has_lower_same_idx = list
      .pointers
      .iter()
      .any(|o| o.index == ptr.index && o.position == ptr.position && o.tier < ptr.tier);
    emit_visual_pointer_stem(svg, ptr, theme, 1.0, !has_lower_same_idx);
  }
  for ptr in &list.pointers {
    emit_visual_pointer_pill(svg, ptr, theme, 1.0, text_mode);
  }

  svg.push_str("      </g>\n");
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

/// Emits a smoothly interpolated pure-vector [`VisualPanelLayout`] between two consecutive
/// `sequence` steps at normalized transition progress `p ∈ [0.0, 1.0]`:
/// - Glides named `array`/`list` pointers across indices with zero pill-stem collision;
/// - Smoothly stretches/shifts `array` window ranges & brackets;
/// - Emits expanding vector pulse rings around `changed: true` / `matrix.active` cells;
/// - Smoothly resizes `stack`/`queue` containers, glides `TOP`/`FRONT`/`BACK` badges,
///   glides matching `map` entries by key, and crossfades changed invariant notes cleanly.
pub(crate) fn emit_animated_visual_panel(
  svg: &mut String,
  from: Option<&VisualPanelLayout>,
  to: Option<&VisualPanelLayout>,
  theme: &ResolvedTheme,
  p: f32,
  text_mode: TextRenderMode,
) {
  let clamped = p.clamp(0.0, 1.0);
  let move_t = ease_magic_move(clamped);
  let fade_t = ease_in_out_cubic(clamped);
  let pulse_ring = if clamped >= 0.28 {
    Some(((clamped - 0.28) / 0.72).clamp(0.0, 1.0))
  } else {
    None
  };

  match (from, to) {
    (None, None) => {}
    (None, Some(target)) => {
      let slide_y = (1.0 - move_t) * target.rect.h.min(28.0);
      let _ = writeln!(svg, r##"    <g transform="translate(0 {slide_y:.2})">"##);
      emit_visual_panel(svg, target, theme, fade_t, pulse_ring, text_mode);
      svg.push_str("    </g>\n");
    }
    (Some(src), None) => {
      let op = 1.0 - fade_t;
      if op > 0.01 {
        let slide_y = move_t * src.rect.h.min(28.0);
        let _ = writeln!(svg, r##"    <g transform="translate(0 {slide_y:.2})">"##);
        emit_visual_panel(svg, src, theme, op, None, text_mode);
        svg.push_str("    </g>\n");
      }
    }
    (Some(src), Some(dst)) => {
      let r = lerp_rect(src.rect, dst.rect, move_t);
      svg.push_str("    <g id=\"visual-panel\">\n");
      let _ = writeln!(
        svg,
        r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}"/>"##,
        r.x,
        r.y,
        r.w,
        r.h,
        dst.surface_bg.to_hex()
      );
      match dst.side {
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

      if !dst.title_runs.is_empty() {
        emit_text_runs(
          svg,
          &dst.title_runs,
          dst.title_x,
          dst.title_y,
          1.0,
          true,
          text_mode,
          "      ",
        );
      }

      let max_widgets = src.widgets.len().max(dst.widgets.len());
      for idx in 0..max_widgets {
        match (src.widgets.get(idx), dst.widgets.get(idx)) {
          (Some(VisualWidgetLayout::Array(a)), Some(VisualWidgetLayout::Array(b))) => {
            emit_animated_array(svg, a, b, theme, move_t, fade_t, pulse_ring, text_mode);
          }
          (Some(VisualWidgetLayout::Matrix(a)), Some(VisualWidgetLayout::Matrix(b))) => {
            emit_animated_matrix(svg, a, b, theme, clamped, pulse_ring, text_mode);
          }
          (Some(VisualWidgetLayout::Stack(a)), Some(VisualWidgetLayout::Stack(b))) => {
            emit_animated_stack(svg, a, b, theme, move_t, fade_t, pulse_ring, text_mode);
          }
          (Some(VisualWidgetLayout::Queue(a)), Some(VisualWidgetLayout::Queue(b))) => {
            emit_animated_queue(svg, a, b, theme, move_t, fade_t, pulse_ring, text_mode);
          }
          (Some(VisualWidgetLayout::Map(a)), Some(VisualWidgetLayout::Map(b))) => {
            emit_animated_map(svg, a, b, theme, move_t, fade_t, pulse_ring, text_mode);
          }
          (Some(VisualWidgetLayout::List(a)), Some(VisualWidgetLayout::List(b))) => {
            emit_animated_list(svg, a, b, theme, move_t, fade_t, pulse_ring, text_mode);
          }
          (Some(old_w), Some(new_w)) => {
            if clamped < 0.45 {
              let op = 1.0 - ease_in_out_cubic((clamped / 0.45).clamp(0.0, 1.0));
              if op > 0.01 {
                let _ = writeln!(svg, r##"      <g opacity="{op:.3}">"##);
                emit_single_widget(svg, old_w, theme, None, text_mode);
                svg.push_str("      </g>\n");
              }
            }
            if clamped > 0.45 {
              let op = ease_in_out_cubic(((clamped - 0.45) / 0.55).clamp(0.0, 1.0));
              if op > 0.01 {
                let _ = writeln!(svg, r##"      <g opacity="{op:.3}">"##);
                emit_single_widget(svg, new_w, theme, pulse_ring, text_mode);
                svg.push_str("      </g>\n");
              }
            }
          }
          (Some(old_w), None) => {
            let op = 1.0 - fade_t;
            if op > 0.01 {
              let _ = writeln!(svg, r##"      <g opacity="{op:.3}">"##);
              emit_single_widget(svg, old_w, theme, None, text_mode);
              svg.push_str("      </g>\n");
            }
          }
          (None, Some(new_w)) => {
            if fade_t > 0.01 {
              let _ = writeln!(svg, r##"      <g opacity="{fade_t:.3}">"##);
              emit_single_widget(svg, new_w, theme, pulse_ring, text_mode);
              svg.push_str("      </g>\n");
            }
          }
          (None, None) => {}
        }
      }

      emit_animated_note(svg, src, dst, theme, clamped, text_mode);
      svg.push_str("    </g>\n");
    }
  }
}

fn emit_single_widget(
  svg: &mut String,
  widget: &VisualWidgetLayout,
  theme: &ResolvedTheme,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  match widget {
    VisualWidgetLayout::Array(a) => emit_array(svg, a, theme, pulse_ring, text_mode),
    VisualWidgetLayout::Matrix(m) => emit_matrix(svg, m, theme, pulse_ring, text_mode),
    VisualWidgetLayout::Stack(s) => emit_stack(svg, s, theme, pulse_ring, text_mode),
    VisualWidgetLayout::Queue(q) => emit_queue(svg, q, theme, pulse_ring, text_mode),
    VisualWidgetLayout::Map(mp) => emit_map(svg, mp, theme, pulse_ring, text_mode),
    VisualWidgetLayout::List(l) => emit_list(svg, l, theme, pulse_ring, text_mode),
    VisualWidgetLayout::Tree(t) => emit_widget_label(svg, t.label.as_ref(), text_mode),
    VisualWidgetLayout::Graph(g) => emit_widget_label(svg, g.label.as_ref(), text_mode),
  }
}

#[allow(clippy::too_many_arguments)]
fn emit_animated_array(
  svg: &mut String,
  from: &VisualArrayLayout,
  to: &VisualArrayLayout,
  theme: &ResolvedTheme,
  move_t: f32,
  fade_t: f32,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-array\">\n");
  emit_widget_label(svg, to.label.as_ref().or(from.label.as_ref()), text_mode);

  if to.cells.is_empty() && from.cells.is_empty() {
    emit_empty_box(
      svg,
      to.rect.x,
      to.empty_y - 16.0,
      &to.empty_runs,
      to.empty_x,
      to.empty_y,
      theme,
      text_mode,
    );
    svg.push_str("      </g>\n");
    return;
  }

  let range_pairs = pair_ranges(&from.ranges, &to.ranges);
  for pair in &range_pairs {
    match pair {
      RangePair::Matched(a, b) => {
        let band = lerp_rect(a.band_rect, b.band_rect, move_t);
        let fill = lerp_color(theme.tone(a.tone).fill, theme.tone(b.tone).fill, move_t);
        let stroke = lerp_color(theme.tone(a.tone).stroke, theme.tone(b.tone).stroke, move_t);
        let _ = writeln!(
          svg,
          r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="8" ry="8" fill="{}" fill-opacity="{:.3}" stroke="{}" stroke-opacity="0.55" stroke-width="1.2"/>"##,
          band.x,
          band.y,
          band.w,
          band.h,
          fill.to_hex(),
          if theme.is_light { 0.08 } else { 0.13 },
          stroke.to_hex()
        );
      }
      RangePair::Removed(a) => {
        let op = 1.0 - fade_t;
        if op > 0.01 {
          let pal = theme.tone(a.tone);
          let b = a.band_rect;
          let _ = writeln!(
            svg,
            r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="8" ry="8" fill="{}" fill-opacity="{:.3}" stroke="{}" stroke-opacity="{:.3}" stroke-width="1.2"/>"##,
            b.x,
            b.y,
            b.w,
            b.h,
            pal.fill.to_hex(),
            (if theme.is_light { 0.08 } else { 0.13 }) * op,
            pal.stroke.to_hex(),
            0.55 * op
          );
        }
      }
      RangePair::Inserted(b) => {
        if fade_t > 0.01 {
          let pal = theme.tone(b.tone);
          let r = b.band_rect;
          let _ = writeln!(
            svg,
            r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="8" ry="8" fill="{}" fill-opacity="{:.3}" stroke="{}" stroke-opacity="{:.3}" stroke-width="1.2"/>"##,
            r.x,
            r.y,
            r.w,
            r.h,
            pal.fill.to_hex(),
            (if theme.is_light { 0.08 } else { 0.13 }) * fade_t,
            pal.stroke.to_hex(),
            0.55 * fade_t
          );
        }
      }
    }
  }

  let max_cells = from.cells.len().max(to.cells.len());
  for idx in 0..max_cells {
    match (from.cells.get(idx), to.cells.get(idx)) {
      (Some(_), Some(dst)) => {
        emit_visual_cell(svg, dst, theme, pulse_ring, text_mode);
        if let (Some(ix), Some(iy)) = (dst.index_x, dst.index_y) {
          let op = if dst.dimmed { 0.55 } else { 1.0 };
          emit_text_runs(
            svg,
            &dst.index_runs,
            ix,
            iy,
            op,
            false,
            text_mode,
            "        ",
          );
        }
      }
      (None, Some(dst)) => {
        if fade_t > 0.01 {
          let _ = writeln!(svg, r##"        <g opacity="{fade_t:.3}">"##);
          emit_visual_cell(svg, dst, theme, pulse_ring, text_mode);
          if let (Some(ix), Some(iy)) = (dst.index_x, dst.index_y) {
            emit_text_runs(
              svg,
              &dst.index_runs,
              ix,
              iy,
              1.0,
              false,
              text_mode,
              "          ",
            );
          }
          svg.push_str("        </g>\n");
        }
      }
      (Some(src), None) => {
        let op = 1.0 - fade_t;
        if op > 0.01 {
          let _ = writeln!(svg, r##"        <g opacity="{op:.3}">"##);
          emit_visual_cell(svg, src, theme, None, text_mode);
          svg.push_str("        </g>\n");
        }
      }
      (None, None) => {}
    }
  }

  for pair in &range_pairs {
    match pair {
      RangePair::Matched(a, b) => {
        let x1 = lerp(a.bracket_x1, b.bracket_x1, move_t);
        let x2 = lerp(a.bracket_x2, b.bracket_x2, move_t);
        let y = lerp(a.bracket_y, b.bracket_y, move_t);
        let stroke =
          lerp_color(theme.tone(a.tone).stroke, theme.tone(b.tone).stroke, move_t).to_hex();
        let _ = writeln!(
          svg,
          r##"        <path d="M {x1:.1} {:.1} L {x1:.1} {y:.1} L {x2:.1} {y:.1} L {x2:.1} {:.1}" fill="none" stroke="{stroke}" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"##,
          y - 4.0,
          y - 4.0
        );
        match (a.label_rect, b.label_rect) {
          (Some(la), Some(lb)) => {
            let lr = lerp_rect(la, lb, move_t);
            let bg = lerp_color(
              theme.callout_pill_bg(a.tone),
              theme.callout_pill_bg(b.tone),
              move_t,
            );
            let _ = writeln!(
              svg,
              r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="5" ry="5" fill="{}" stroke="{stroke}" stroke-opacity="0.5" stroke-width="1"/>"##,
              lr.x,
              lr.y,
              lr.w,
              lr.h,
              bg.to_hex()
            );
            if a.label == b.label {
              let lx = lerp(a.label_x, b.label_x, move_t);
              let ly = lerp(a.label_y, b.label_y, move_t);
              emit_text_runs(svg, &b.label_runs, lx, ly, 1.0, true, text_mode, "        ");
            } else if fade_t < 0.45 {
              let op = 1.0 - (fade_t / 0.45).clamp(0.0, 1.0);
              let lx = lr.x + 7.0;
              let ly = lerp(a.label_y, b.label_y, move_t);
              emit_text_runs(svg, &a.label_runs, lx, ly, op, true, text_mode, "        ");
            } else {
              let op = ((fade_t - 0.45) / 0.55).clamp(0.0, 1.0);
              let lx = lr.x + 7.0;
              let ly = lerp(a.label_y, b.label_y, move_t);
              emit_text_runs(svg, &b.label_runs, lx, ly, op, true, text_mode, "        ");
            }
          }
          (None, Some(lb)) if fade_t > 0.01 => {
            let bg = theme.callout_pill_bg(b.tone);
            let _ = writeln!(svg, r##"        <g opacity="{fade_t:.3}">"##);
            let _ = writeln!(
              svg,
              r##"          <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="5" ry="5" fill="{}" stroke="{stroke}" stroke-opacity="0.5" stroke-width="1"/>"##,
              lb.x,
              lb.y,
              lb.w,
              lb.h,
              bg.to_hex()
            );
            emit_text_runs(
              svg,
              &b.label_runs,
              b.label_x,
              b.label_y,
              1.0,
              true,
              text_mode,
              "          ",
            );
            svg.push_str("        </g>\n");
          }
          _ => {}
        }
      }
      RangePair::Removed(a) => {
        let op = 1.0 - fade_t;
        if op > 0.01 {
          let stroke = theme.tone(a.tone).stroke.to_hex();
          let _ = writeln!(svg, r##"        <g opacity="{op:.3}">"##);
          let _ = writeln!(
            svg,
            r##"          <path d="M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}" fill="none" stroke="{stroke}" stroke-width="1.4" stroke-linecap="round"/>"##,
            a.bracket_x1,
            a.bracket_y - 4.0,
            a.bracket_x1,
            a.bracket_y,
            a.bracket_x2,
            a.bracket_y,
            a.bracket_x2,
            a.bracket_y - 4.0
          );
          if let Some(lr) = a.label_rect {
            let _ = writeln!(
              svg,
              r##"          <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="5" ry="5" fill="{}" stroke="{stroke}" stroke-opacity="0.5" stroke-width="1"/>"##,
              lr.x,
              lr.y,
              lr.w,
              lr.h,
              theme.callout_pill_bg(a.tone).to_hex()
            );
            emit_text_runs(
              svg,
              &a.label_runs,
              a.label_x,
              a.label_y,
              1.0,
              true,
              text_mode,
              "          ",
            );
          }
          svg.push_str("        </g>\n");
        }
      }
      RangePair::Inserted(b) => {
        if fade_t > 0.01 {
          let stroke = theme.tone(b.tone).stroke.to_hex();
          let _ = writeln!(svg, r##"        <g opacity="{fade_t:.3}">"##);
          let _ = writeln!(
            svg,
            r##"          <path d="M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}" fill="none" stroke="{stroke}" stroke-width="1.4" stroke-linecap="round"/>"##,
            b.bracket_x1,
            b.bracket_y - 4.0,
            b.bracket_x1,
            b.bracket_y,
            b.bracket_x2,
            b.bracket_y,
            b.bracket_x2,
            b.bracket_y - 4.0
          );
          if let Some(lr) = b.label_rect {
            let _ = writeln!(
              svg,
              r##"          <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="5" ry="5" fill="{}" stroke="{stroke}" stroke-opacity="0.5" stroke-width="1"/>"##,
              lr.x,
              lr.y,
              lr.w,
              lr.h,
              theme.callout_pill_bg(b.tone).to_hex()
            );
            emit_text_runs(
              svg,
              &b.label_runs,
              b.label_x,
              b.label_y,
              1.0,
              true,
              text_mode,
              "          ",
            );
          }
          svg.push_str("        </g>\n");
        }
      }
    }
  }

  emit_animated_pointers(
    svg,
    &from.pointers,
    &to.pointers,
    theme,
    move_t,
    fade_t,
    text_mode,
  );
  svg.push_str("      </g>\n");
}

#[allow(clippy::too_many_arguments)]
fn emit_animated_list(
  svg: &mut String,
  from: &VisualListLayout,
  to: &VisualListLayout,
  theme: &ResolvedTheme,
  move_t: f32,
  fade_t: f32,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-list\">\n");
  emit_widget_label(svg, to.label.as_ref().or(from.label.as_ref()), text_mode);

  let max_nodes = from.nodes.len().max(to.nodes.len());
  for idx in 0..max_nodes {
    match (from.nodes.get(idx), to.nodes.get(idx)) {
      (Some(_), Some(dst)) => emit_visual_cell(svg, dst, theme, pulse_ring, text_mode),
      (None, Some(dst)) if fade_t > 0.01 => {
        let _ = writeln!(svg, r##"        <g opacity="{fade_t:.3}">"##);
        emit_visual_cell(svg, dst, theme, pulse_ring, text_mode);
        svg.push_str("        </g>\n");
      }
      (Some(src), None) => {
        let op = 1.0 - fade_t;
        if op > 0.01 {
          let _ = writeln!(svg, r##"        <g opacity="{op:.3}">"##);
          emit_visual_cell(svg, src, theme, None, text_mode);
          svg.push_str("        </g>\n");
        }
      }
      _ => {}
    }
  }

  let arrow_col = visual_muted_fg(theme).to_hex();
  for &(x1, y, x2) in &to.links {
    let _ = writeln!(
      svg,
      r##"        <line x1="{x1:.1}" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="{arrow_col}" stroke-width="1.5" stroke-linecap="round"/>"##,
      (x2 - 4.0).max(x1)
    );
    emit_arrowhead(svg, x1, y, x2, y, 5.5, &arrow_col);
  }

  if let Some(nr) = to.null_rect {
    let _ = writeln!(
      svg,
      r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" ry="6" fill="{}" stroke="{}" stroke-dasharray="3,2" stroke-width="1"/>"##,
      nr.x,
      nr.y,
      nr.w,
      nr.h,
      theme.fold_bg.to_hex(),
      theme.border.to_hex()
    );
    emit_text_runs(
      svg,
      &to.null_runs,
      to.null_x,
      to.null_y,
      1.0,
      false,
      text_mode,
      "        ",
    );
  }

  emit_animated_pointers(
    svg,
    &from.pointers,
    &to.pointers,
    theme,
    move_t,
    fade_t,
    text_mode,
  );
  svg.push_str("      </g>\n");
}

#[allow(clippy::too_many_arguments)]
fn emit_animated_matrix(
  svg: &mut String,
  from: &VisualMatrixLayout,
  to: &VisualMatrixLayout,
  theme: &ResolvedTheme,
  p: f32,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-matrix\">\n");
  emit_widget_label(svg, to.label.as_ref().or(from.label.as_ref()), text_mode);

  for (hx, hy, runs) in &to.col_headers {
    emit_text_runs(svg, runs, *hx, *hy, 1.0, false, text_mode, "        ");
  }
  for (hx, hy, runs) in &to.row_headers {
    emit_text_runs(svg, runs, *hx, *hy, 1.0, false, text_mode, "        ");
  }

  for cell in &to.cells {
    let r = cell.rect;
    let (fill, stroke, stroke_w, stroke_op, text_op) = if cell.dimmed {
      (
        theme.fold_bg.to_hex(),
        theme.border.to_hex(),
        1.0,
        0.55,
        if theme.is_light { 0.60 } else { 0.48 },
      )
    } else if cell.is_active {
      let t = cell.tone.unwrap_or(to.tone);
      let pal = theme.tone(t);
      (
        visual_cell_highlight_bg(theme, t).to_hex(),
        pal.stroke.to_hex(),
        2.0,
        1.0,
        1.0,
      )
    } else if let Some(t) = cell.tone {
      let pal = theme.tone(t);
      (
        visual_cell_highlight_bg(theme, t).to_hex(),
        pal.stroke.to_hex(),
        1.4,
        0.85,
        1.0,
      )
    } else {
      (
        theme.card_bg.to_hex(),
        theme.border.to_hex(),
        1.1,
        0.85,
        1.0,
      )
    };

    if let Some(u) = pulse_ring
      && (cell.is_active || cell.changed)
    {
      let t = cell.tone.unwrap_or(to.tone);
      emit_cell_pulse_ring(svg, r, theme.tone(t).stroke, u);
    }

    let _ = writeln!(
      svg,
      r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="5" ry="5" fill="{fill}" stroke="{stroke}" stroke-opacity="{stroke_op:.2}" stroke-width="{stroke_w:.1}"/>"##,
      r.x, r.y, r.w, r.h
    );
    if cell.is_active || cell.changed {
      let dot_col = theme.tone(cell.tone.unwrap_or(to.tone)).stroke.to_hex();
      let _ = writeln!(
        svg,
        r##"        <circle cx="{:.1}" cy="{:.1}" r="2.6" fill="{dot_col}"/>"##,
        r.right() - 5.5,
        r.y + 5.5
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

  let old_arrow_op = (1.0 - (p / 0.42).clamp(0.0, 1.0)).max(0.0);
  if old_arrow_op > 0.01 && from.arrows != to.arrows {
    let _ = writeln!(svg, r##"        <g opacity="{old_arrow_op:.3}">"##);
    for arrow in &from.arrows {
      let color = theme.tone(arrow.tone).stroke.to_hex();
      let _ = writeln!(
        svg,
        r##"          <path d="M {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1}" fill="none" stroke="{color}" stroke-width="1.6" stroke-opacity="0.90" stroke-linecap="round"/>"##,
        arrow.start_x, arrow.start_y, arrow.ctrl_x, arrow.ctrl_y, arrow.end_x, arrow.end_y
      );
      emit_arrowhead(
        svg,
        arrow.ctrl_x,
        arrow.ctrl_y,
        arrow.end_x,
        arrow.end_y,
        6.0,
        &color,
      );
    }
    svg.push_str("        </g>\n");
  }

  let new_arrow_op = if from.arrows == to.arrows {
    1.0
  } else {
    ease_in_out_cubic(((p - 0.18) / 0.62).clamp(0.0, 1.0))
  };
  if new_arrow_op > 0.01 {
    let _ = writeln!(svg, r##"        <g opacity="{new_arrow_op:.3}">"##);
    for arrow in &to.arrows {
      let color = theme.tone(arrow.tone).stroke.to_hex();
      let _ = writeln!(
        svg,
        r##"          <path d="M {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1}" fill="none" stroke="{color}" stroke-width="1.6" stroke-opacity="0.90" stroke-linecap="round"/>"##,
        arrow.start_x, arrow.start_y, arrow.ctrl_x, arrow.ctrl_y, arrow.end_x, arrow.end_y
      );
      emit_arrowhead(
        svg,
        arrow.ctrl_x,
        arrow.ctrl_y,
        arrow.end_x,
        arrow.end_y,
        6.0,
        &color,
      );
    }
    svg.push_str("        </g>\n");
  }

  svg.push_str("      </g>\n");
}

#[allow(clippy::too_many_arguments)]
fn emit_animated_stack(
  svg: &mut String,
  from: &VisualStackLayout,
  to: &VisualStackLayout,
  theme: &ResolvedTheme,
  move_t: f32,
  fade_t: f32,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-stack\">\n");
  emit_widget_label(svg, to.label.as_ref().or(from.label.as_ref()), text_mode);

  let c = lerp_rect(from.container_rect, to.container_rect, move_t);
  let border = theme.border.to_hex();
  if !to.cells.is_empty() || !from.cells.is_empty() {
    let _ = writeln!(
      svg,
      r##"        <path d="M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}" fill="none" stroke="{border}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"##,
      c.right(),
      c.y,
      c.x,
      c.y,
      c.x,
      c.bottom(),
      c.right(),
      c.bottom()
    );
  }

  let max_items = from.cells.len().max(to.cells.len());
  for idx in 0..max_items {
    match (from.cells.get(idx), to.cells.get(idx)) {
      (Some(_), Some(dst)) => emit_visual_cell(svg, dst, theme, pulse_ring, text_mode),
      (None, Some(dst)) if fade_t > 0.01 => {
        let slide_x = (1.0 - move_t) * 18.0;
        let _ = writeln!(
          svg,
          r##"        <g opacity="{fade_t:.3}" transform="translate({slide_x:.1} 0)">"##
        );
        emit_visual_cell(svg, dst, theme, pulse_ring, text_mode);
        svg.push_str("        </g>\n");
      }
      (Some(src), None) => {
        let op = 1.0 - fade_t;
        if op > 0.01 {
          let slide_x = move_t * 18.0;
          let _ = writeln!(
            svg,
            r##"        <g opacity="{op:.3}" transform="translate({slide_x:.1} 0)">"##
          );
          emit_visual_cell(svg, src, theme, None, text_mode);
          svg.push_str("        </g>\n");
        }
      }
      _ => {}
    }
  }

  match (from.top_badge_rect, to.top_badge_rect) {
    (Some(fr), Some(tr)) => {
      let br = lerp_rect(fr, tr, move_t);
      let pal = theme.tone(to.tone);
      let _ = writeln!(
        svg,
        r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{}"/>"##,
        br.x,
        br.y,
        br.w,
        br.h,
        br.h * 0.5,
        pal.badge_bg.to_hex()
      );
      emit_text_runs(
        svg,
        &to.top_badge_runs,
        lerp(from.top_badge_x, to.top_badge_x, move_t),
        lerp(from.top_badge_y, to.top_badge_y, move_t),
        1.0,
        true,
        text_mode,
        "        ",
      );
    }
    (None, Some(tr)) if fade_t > 0.01 => {
      let pal = theme.tone(to.tone);
      let _ = writeln!(svg, r##"        <g opacity="{fade_t:.3}">"##);
      let _ = writeln!(
        svg,
        r##"          <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{}"/>"##,
        tr.x,
        tr.y,
        tr.w,
        tr.h,
        tr.h * 0.5,
        pal.badge_bg.to_hex()
      );
      emit_text_runs(
        svg,
        &to.top_badge_runs,
        to.top_badge_x,
        to.top_badge_y,
        1.0,
        true,
        text_mode,
        "          ",
      );
      svg.push_str("        </g>\n");
    }
    _ => {}
  }

  if to.cells.is_empty() && fade_t > 0.01 {
    let _ = writeln!(svg, r##"        <g opacity="{fade_t:.3}">"##);
    emit_empty_box(
      svg,
      to.container_rect.x,
      to.container_rect.y,
      &to.empty_runs,
      to.empty_x,
      to.empty_y,
      theme,
      text_mode,
    );
    svg.push_str("        </g>\n");
  }

  svg.push_str("      </g>\n");
}

#[allow(clippy::too_many_arguments)]
fn emit_animated_queue(
  svg: &mut String,
  from: &VisualQueueLayout,
  to: &VisualQueueLayout,
  theme: &ResolvedTheme,
  move_t: f32,
  fade_t: f32,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-queue\">\n");
  emit_widget_label(svg, to.label.as_ref().or(from.label.as_ref()), text_mode);

  let c = lerp_rect(from.container_rect, to.container_rect, move_t);
  let border = theme.border.to_hex();
  if !to.cells.is_empty() || !from.cells.is_empty() {
    let _ = writeln!(
      svg,
      r##"        <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{border}" stroke-width="1.6" stroke-linecap="round"/>"##,
      c.x,
      c.y,
      c.right(),
      c.y
    );
    let _ = writeln!(
      svg,
      r##"        <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{border}" stroke-width="1.6" stroke-linecap="round"/>"##,
      c.x,
      c.bottom(),
      c.right(),
      c.bottom()
    );
  }

  let max_items = from.cells.len().max(to.cells.len());
  for idx in 0..max_items {
    match (from.cells.get(idx), to.cells.get(idx)) {
      (Some(_), Some(dst)) => emit_visual_cell(svg, dst, theme, pulse_ring, text_mode),
      (None, Some(dst)) if fade_t > 0.01 => {
        let slide_x = (1.0 - move_t) * 16.0;
        let _ = writeln!(
          svg,
          r##"        <g opacity="{fade_t:.3}" transform="translate({slide_x:.1} 0)">"##
        );
        emit_visual_cell(svg, dst, theme, pulse_ring, text_mode);
        svg.push_str("        </g>\n");
      }
      (Some(src), None) => {
        let op = 1.0 - fade_t;
        if op > 0.01 {
          let slide_x = -move_t * 16.0;
          let _ = writeln!(
            svg,
            r##"        <g opacity="{op:.3}" transform="translate({slide_x:.1} 0)">"##
          );
          emit_visual_cell(svg, src, theme, None, text_mode);
          svg.push_str("        </g>\n");
        }
      }
      _ => {}
    }
  }

  if let Some(fr) = to.front_badge_rect {
    let pal = theme.tone(Tone::Info);
    let _ = writeln!(
      svg,
      r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{}"/>"##,
      fr.x,
      fr.y,
      fr.w,
      fr.h,
      fr.h * 0.5,
      pal.badge_bg.to_hex()
    );
    emit_text_runs(
      svg,
      &to.front_badge_runs,
      to.front_badge_x,
      to.front_badge_y,
      1.0,
      true,
      text_mode,
      "        ",
    );
  }
  match (from.back_badge_rect, to.back_badge_rect) {
    (Some(fr), Some(tr)) => {
      let br = lerp_rect(fr, tr, move_t);
      let pal = theme.tone(to.tone);
      let _ = writeln!(
        svg,
        r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{}"/>"##,
        br.x,
        br.y,
        br.w,
        br.h,
        br.h * 0.5,
        pal.badge_bg.to_hex()
      );
      emit_text_runs(
        svg,
        &to.back_badge_runs,
        lerp(from.back_badge_x, to.back_badge_x, move_t),
        lerp(from.back_badge_y, to.back_badge_y, move_t),
        1.0,
        true,
        text_mode,
        "        ",
      );
    }
    (None, Some(tr)) if fade_t > 0.01 => {
      let pal = theme.tone(to.tone);
      let _ = writeln!(svg, r##"        <g opacity="{fade_t:.3}">"##);
      let _ = writeln!(
        svg,
        r##"          <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{}"/>"##,
        tr.x,
        tr.y,
        tr.w,
        tr.h,
        tr.h * 0.5,
        pal.badge_bg.to_hex()
      );
      emit_text_runs(
        svg,
        &to.back_badge_runs,
        to.back_badge_x,
        to.back_badge_y,
        1.0,
        true,
        text_mode,
        "          ",
      );
      svg.push_str("        </g>\n");
    }
    _ => {}
  }

  svg.push_str("      </g>\n");
}

#[allow(clippy::too_many_arguments)]
fn emit_animated_map(
  svg: &mut String,
  from: &VisualMapLayout,
  to: &VisualMapLayout,
  theme: &ResolvedTheme,
  move_t: f32,
  fade_t: f32,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-map\">\n");
  emit_widget_label(svg, to.label.as_ref().or(from.label.as_ref()), text_mode);

  for old_e in &from.entries {
    if !to.entries.iter().any(|e| e.key == old_e.key) {
      let op = 1.0 - fade_t;
      if op > 0.01 {
        let _ = writeln!(svg, r##"        <g opacity="{op:.3}">"##);
        emit_single_map_entry(svg, old_e, theme, None, text_mode);
        svg.push_str("        </g>\n");
      }
    }
  }

  for new_e in &to.entries {
    if let Some(old_e) = from.entries.iter().find(|e| e.key == new_e.key) {
      let dx = (old_e.rect.x - new_e.rect.x) * (1.0 - move_t);
      let dy = (old_e.rect.y - new_e.rect.y) * (1.0 - move_t);
      let _ = writeln!(
        svg,
        r##"        <g transform="translate({dx:.2} {dy:.2})">"##
      );
      emit_single_map_entry(svg, new_e, theme, pulse_ring, text_mode);
      svg.push_str("        </g>\n");
    } else if fade_t > 0.01 {
      let _ = writeln!(svg, r##"        <g opacity="{fade_t:.3}">"##);
      emit_single_map_entry(svg, new_e, theme, pulse_ring, text_mode);
      svg.push_str("        </g>\n");
    }
  }

  svg.push_str("      </g>\n");
}

fn emit_single_map_entry(
  svg: &mut String,
  entry: &MapEntryLayout,
  theme: &ResolvedTheme,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  let r = entry.rect;
  let op = if entry.dimmed {
    if theme.is_light { 0.60 } else { 0.48 }
  } else {
    1.0
  };
  let key_bg = if let Some(t) = entry.tone
    && !entry.dimmed
  {
    theme.callout_pill_bg(t)
  } else {
    theme.chrome_bg
  };
  let stroke = if let Some(t) = entry.tone
    && !entry.dimmed
  {
    theme.tone(t).stroke
  } else {
    theme.border
  };
  let stroke_w = if entry.changed { 1.7 } else { 1.1 };

  if let Some(u) = pulse_ring
    && entry.changed
  {
    let col = theme.tone(entry.tone.unwrap_or(Tone::Accent)).stroke;
    emit_cell_pulse_ring(svg, r, col, u);
  }

  let _ = writeln!(svg, r##"          <g opacity="{op:.2}">"##);
  let _ = writeln!(
    svg,
    r##"            <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" ry="6" fill="{}"/>"##,
    r.x,
    r.y,
    r.w,
    r.h,
    theme.card_bg.to_hex()
  );
  let key_w = (entry.split_x - r.x).max(8.0);
  let kr = 6.0f32.min(key_w * 0.5).min(r.h * 0.5);
  let _ = writeln!(
    svg,
    r##"            <path d="M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1} L {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1} Z" fill="{}"/>"##,
    r.x + kr,
    r.y,
    entry.split_x,
    r.y,
    entry.split_x,
    r.bottom(),
    r.x + kr,
    r.bottom(),
    r.x,
    r.bottom(),
    r.x,
    r.bottom() - kr,
    r.x,
    r.y + kr,
    r.x,
    r.y,
    r.x + kr,
    r.y,
    key_bg.to_hex()
  );
  let _ = writeln!(
    svg,
    r##"            <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{}" stroke-width="1"/>"##,
    entry.split_x,
    r.y,
    entry.split_x,
    r.bottom(),
    theme.border.to_hex()
  );
  let _ = writeln!(
    svg,
    r##"            <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" ry="6" fill="none" stroke="{}" stroke-width="{stroke_w:.1}"/>"##,
    r.x,
    r.y,
    r.w,
    r.h,
    stroke.to_hex()
  );
  if entry.changed {
    let dot_col = theme
      .tone(entry.tone.unwrap_or(Tone::Accent))
      .stroke
      .to_hex();
    let _ = writeln!(
      svg,
      r##"            <circle cx="{:.1}" cy="{:.1}" r="2.8" fill="{dot_col}"/>"##,
      r.right() - 7.0,
      r.y + r.h * 0.5
    );
  }
  emit_text_runs(
    svg,
    &entry.key_runs,
    entry.key_x,
    entry.key_y,
    1.0,
    false,
    text_mode,
    "            ",
  );
  emit_text_runs(
    svg,
    &entry.val_runs,
    entry.val_x,
    entry.val_y,
    1.0,
    false,
    text_mode,
    "            ",
  );
  svg.push_str("          </g>\n");
}

struct AnimatedPointerState<'a> {
  ptr: VisualPointerLayout,
  color: Color,
  opacity: f32,
  runs: &'a [ShapedRun],
  draw_arrowhead: bool,
}

#[allow(clippy::too_many_arguments)]
fn emit_animated_pointers(
  svg: &mut String,
  from_ptrs: &[VisualPointerLayout],
  to_ptrs: &[VisualPointerLayout],
  theme: &ResolvedTheme,
  move_t: f32,
  fade_t: f32,
  text_mode: TextRenderMode,
) {
  let mut states: Vec<AnimatedPointerState<'_>> =
    Vec::with_capacity(from_ptrs.len() + to_ptrs.len());

  for fp in from_ptrs {
    if !to_ptrs.iter().any(|tp| tp.name == fp.name) {
      let op = 1.0 - fade_t;
      if op > 0.01 {
        let has_lower = from_ptrs
          .iter()
          .any(|o| o.index == fp.index && o.position == fp.position && o.tier < fp.tier);
        states.push(AnimatedPointerState {
          ptr: fp.clone(),
          color: theme.tone(fp.tone).badge_bg,
          opacity: op,
          runs: &fp.runs,
          draw_arrowhead: !has_lower,
        });
      }
    }
  }

  for tp in to_ptrs {
    let has_lower_dst = to_ptrs
      .iter()
      .any(|o| o.index == tp.index && o.position == tp.position && o.tier < tp.tier);
    if let Some(fp) = from_ptrs.iter().find(|p| p.name == tp.name) {
      let interp = VisualPointerLayout {
        name: tp.name.clone(),
        index: tp.index,
        tone: tp.tone,
        position: tp.position,
        tier: tp.tier,
        pill_rect: lerp_rect(fp.pill_rect, tp.pill_rect, move_t),
        text_x: lerp(fp.text_x, tp.text_x, move_t),
        text_y: lerp(fp.text_y, tp.text_y, move_t),
        runs: Vec::new(),
        target_x: lerp(fp.target_x, tp.target_x, move_t),
        target_y: lerp(fp.target_y, tp.target_y, move_t),
        stem_y: lerp(fp.stem_y, tp.stem_y, move_t),
      };
      let col = lerp_color(
        theme.tone(fp.tone).badge_bg,
        theme.tone(tp.tone).badge_bg,
        move_t,
      );
      states.push(AnimatedPointerState {
        ptr: interp,
        color: col,
        opacity: 1.0,
        runs: &tp.runs,
        draw_arrowhead: !has_lower_dst || fp.index != tp.index,
      });
    } else if fade_t > 0.01 {
      states.push(AnimatedPointerState {
        ptr: tp.clone(),
        color: theme.tone(tp.tone).badge_bg,
        opacity: fade_t,
        runs: &tp.runs,
        draw_arrowhead: !has_lower_dst,
      });
    }
  }

  for st in &states {
    let pr = st.ptr.pill_rect;
    let color = st.color.to_hex();
    let stem_x = st.ptr.target_x.clamp(pr.x + 5.0, pr.right() - 5.0);
    let (arrow_base_y, tip_y) = match st.ptr.position {
      PointerPosition::Top => ((st.ptr.target_y - 4.5).max(st.ptr.stem_y), st.ptr.target_y),
      PointerPosition::Bottom => ((st.ptr.target_y + 4.5).min(st.ptr.stem_y), st.ptr.target_y),
    };
    let _ = writeln!(
      svg,
      r##"        <g class="visual-pointer-stem" opacity="{:.3}">"##,
      st.opacity
    );
    let _ = writeln!(
      svg,
      r##"          <line x1="{stem_x:.1}" y1="{:.1}" x2="{:.1}" y2="{arrow_base_y:.1}" stroke="{color}" stroke-width="1.5" stroke-linecap="round"/>"##,
      st.ptr.stem_y, st.ptr.target_x
    );
    if st.draw_arrowhead {
      let _ = writeln!(
        svg,
        r##"          <polygon points="{:.1},{tip_y:.1} {:.1},{arrow_base_y:.1} {:.1},{arrow_base_y:.1}" fill="{color}"/>"##,
        st.ptr.target_x,
        st.ptr.target_x - 4.0,
        st.ptr.target_x + 4.0
      );
    }
    svg.push_str("        </g>\n");
  }

  for st in &states {
    let pr = st.ptr.pill_rect;
    let rx = (pr.h * 0.5).min(10.0);
    let _ = writeln!(
      svg,
      r##"        <g class="visual-pointer" data-pointer="{}" opacity="{:.3}">"##,
      escape_xml(&st.ptr.name),
      st.opacity
    );
    let _ = writeln!(
      svg,
      r##"          <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{rx:.1}" ry="{rx:.1}" fill="{}"/>"##,
      pr.x,
      pr.y,
      pr.w,
      pr.h,
      st.color.to_hex()
    );
    emit_text_runs(
      svg,
      st.runs,
      st.ptr.text_x,
      st.ptr.text_y,
      1.0,
      true,
      text_mode,
      "          ",
    );
    svg.push_str("        </g>\n");
  }
}

fn emit_animated_note(
  svg: &mut String,
  src: &VisualPanelLayout,
  dst: &VisualPanelLayout,
  theme: &ResolvedTheme,
  p: f32,
  text_mode: TextRenderMode,
) {
  let same_note = src.note_lines.len() == dst.note_lines.len()
    && src
      .note_lines
      .iter()
      .zip(&dst.note_lines)
      .all(|((_, a), (_, b))| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.text == y.text));

  let draw_note = |svg: &mut String, panel: &VisualPanelLayout, op: f32| {
    if op <= 0.01 {
      return;
    }
    let Some(nr) = panel.note_rect else {
      return;
    };
    let pal = theme.tone(Tone::Info);
    let note_bg = theme.callout_pill_bg(Tone::Info);
    let _ = writeln!(svg, r##"      <g opacity="{op:.3}">"##);
    let _ = writeln!(
      svg,
      r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" ry="6" fill="{}" stroke="{}" stroke-opacity="0.38" stroke-width="1"/>"##,
      nr.x,
      nr.y,
      nr.w,
      nr.h,
      note_bg.to_hex(),
      pal.stroke.to_hex()
    );
    let _ = writeln!(
      svg,
      r##"        <rect x="{:.1}" y="{:.1}" width="3.5" height="{:.1}" rx="1.8" fill="{}"/>"##,
      nr.x + 1.0,
      nr.y + 1.0,
      (nr.h - 2.0).max(8.0),
      pal.stroke.to_hex()
    );
    for (ny, runs) in &panel.note_lines {
      emit_text_runs(
        svg,
        runs,
        panel.note_x,
        *ny,
        1.0,
        true,
        text_mode,
        "        ",
      );
    }
    svg.push_str("      </g>\n");
  };

  if same_note {
    draw_note(svg, dst, 1.0);
  } else {
    if p < 0.44 {
      draw_note(
        svg,
        src,
        1.0 - ease_in_out_cubic((p / 0.44).clamp(0.0, 1.0)),
      );
    }
    if p > 0.48 {
      draw_note(
        svg,
        dst,
        ease_in_out_cubic(((p - 0.48) / 0.52).clamp(0.0, 1.0)),
      );
    }
  }
}

enum RangePair<'a> {
  Matched(&'a VisualRangeLayout, &'a VisualRangeLayout),
  Removed(&'a VisualRangeLayout),
  Inserted(&'a VisualRangeLayout),
}

fn pair_ranges<'a>(
  from: &'a [VisualRangeLayout],
  to: &'a [VisualRangeLayout],
) -> Vec<RangePair<'a>> {
  let mut out = Vec::with_capacity(from.len().max(to.len()));
  let common = from.len().min(to.len());
  for i in 0..common {
    out.push(RangePair::Matched(&from[i], &to[i]));
  }
  for r in from.iter().skip(common) {
    out.push(RangePair::Removed(r));
  }
  for r in to.iter().skip(common) {
    out.push(RangePair::Inserted(r));
  }
  out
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
}
