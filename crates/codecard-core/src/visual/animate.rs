//! Cross-step Magic Move interpolation for `VisualPanelLayout` across all 8 widgets
//! (`array`, `matrix`, `stack`, `queue`, `map`, `list`, `tree`, `graph`).

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::animate::magic_move::{ease_in_out_cubic, ease_magic_move, lerp, lerp_rect};
use crate::render::lerp_color;

use super::linear::{emit_array, emit_list, emit_map, emit_matrix, emit_queue, emit_stack};
use super::tree_graph::{
  emit_circle_pulse_ring, emit_graph, emit_graph_edge, emit_graph_edge_styled, emit_graph_node,
  emit_tree, graph_edge_style, tree_node_colors,
};
use super::*;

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
          (Some(VisualWidgetLayout::Tree(a)), Some(VisualWidgetLayout::Tree(b))) => {
            emit_animated_tree(svg, a, b, theme, move_t, fade_t, pulse_ring, text_mode);
          }
          (Some(VisualWidgetLayout::Graph(a)), Some(VisualWidgetLayout::Graph(b))) => {
            emit_animated_graph(svg, a, b, theme, move_t, fade_t, pulse_ring, text_mode);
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
    VisualWidgetLayout::Tree(t) => emit_tree(svg, t, theme, pulse_ring, text_mode),
    VisualWidgetLayout::Graph(g) => emit_graph(svg, g, theme, pulse_ring, text_mode),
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

#[allow(clippy::too_many_arguments)]
fn emit_animated_tree(
  svg: &mut String,
  from: &VisualTreeLayout,
  to: &VisualTreeLayout,
  theme: &ResolvedTheme,
  move_t: f32,
  fade_t: f32,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-tree\">\n");
  emit_widget_label(svg, to.label.as_ref().or(from.label.as_ref()), text_mode);

  for fe in &from.edges {
    if !to.edges.iter().any(|te| te.child_index == fe.child_index) {
      let op = (1.0 - fade_t) * if fe.active { 0.96 } else { 0.65 };
      if op > 0.01 {
        let col = if fe.active {
          theme.tone(fe.tone).stroke.to_hex()
        } else {
          visual_muted_fg(theme).to_hex()
        };
        let sw = if fe.active { 2.4 } else { 1.5 };
        let _ = writeln!(
          svg,
          r##"        <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{col}" stroke-opacity="{op:.3}" stroke-width="{sw:.1}" stroke-linecap="round"/>"##,
          fe.x1, fe.y1, fe.x2, fe.y2
        );
      }
    }
  }
  for te in &to.edges {
    let dst_col = if te.active {
      theme.tone(te.tone).stroke
    } else if te.dimmed {
      theme.border
    } else {
      visual_muted_fg(theme)
    };
    let dst_sw = if te.active { 2.4 } else { 1.5 };
    let dst_op = if te.active {
      0.96
    } else if te.dimmed {
      0.42
    } else {
      0.65
    };
    if let Some(fe) = from.edges.iter().find(|e| e.child_index == te.child_index) {
      let src_col = if fe.active {
        theme.tone(fe.tone).stroke
      } else if fe.dimmed {
        theme.border
      } else {
        visual_muted_fg(theme)
      };
      let src_sw = if fe.active { 2.4 } else { 1.5 };
      let src_op = if fe.active {
        0.96
      } else if fe.dimmed {
        0.42
      } else {
        0.65
      };
      let col = lerp_color(src_col, dst_col, move_t).to_hex();
      let _ = writeln!(
        svg,
        r##"        <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{col}" stroke-opacity="{:.3}" stroke-width="{:.1}" stroke-linecap="round"/>"##,
        lerp(fe.x1, te.x1, move_t),
        lerp(fe.y1, te.y1, move_t),
        lerp(fe.x2, te.x2, move_t),
        lerp(fe.y2, te.y2, move_t),
        lerp(src_op, dst_op, move_t),
        lerp(src_sw, dst_sw, move_t)
      );
    } else if fade_t > 0.01 {
      let _ = writeln!(
        svg,
        r##"        <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{}" stroke-opacity="{:.3}" stroke-width="{dst_sw:.1}" stroke-linecap="round"/>"##,
        te.x1,
        te.y1,
        te.x2,
        te.y2,
        dst_col.to_hex(),
        dst_op * fade_t
      );
    }
  }

  // Detect swapped parent/child node values for curved Bezier flight.
  let mut swapped_slots: BTreeSet<usize> = BTreeSet::new();
  let mut swap_flights: Vec<(&TreeNodeLayout, &TreeNodeLayout, f32)> = Vec::new();
  for fn_a in &from.nodes {
    let i = fn_a.index;
    if swapped_slots.contains(&i) {
      continue;
    }
    let Some(tn_i) = to.nodes.iter().find(|n| n.index == i) else {
      continue;
    };
    if fn_a.value == tn_i.value {
      continue;
    }
    if let Some(fn_b) = from.nodes.iter().find(|nb| {
      nb.index > i
        && !swapped_slots.contains(&nb.index)
        && nb.value == tn_i.value
        && to
          .nodes
          .iter()
          .any(|tb| tb.index == nb.index && tb.value == fn_a.value)
    }) && let Some(tn_j) = to.nodes.iter().find(|n| n.index == fn_b.index)
    {
      swapped_slots.insert(i);
      swapped_slots.insert(fn_b.index);
      // Same signed left-hand normal (+20px) on opposite travel directions (i->j vs j->i)
      // bows the two flying values symmetrically onto opposite sides of the connecting edge!
      swap_flights.push((fn_a, tn_j, 20.0));
      swap_flights.push((fn_b, tn_i, 20.0));
    }
  }

  for fnd in &from.nodes {
    if !to.nodes.iter().any(|tnd| tnd.index == fnd.index) {
      let op = 1.0 - fade_t;
      if op > 0.01 {
        let (fill, stroke, sw, sop, top) =
          tree_node_colors(theme, fnd.tone, fnd.changed, fnd.dimmed);
        let _ = writeln!(svg, r##"        <g opacity="{op:.3}">"##);
        let _ = writeln!(
          svg,
          r##"          <circle cx="{:.1}" cy="{:.1}" r="{:.1}" fill="{}" stroke="{}" stroke-opacity="{sop:.2}" stroke-width="{sw:.1}"/>"##,
          fnd.cx,
          fnd.cy,
          fnd.r,
          fill.to_hex(),
          stroke.to_hex()
        );
        emit_text_runs(
          svg,
          &fnd.runs,
          fnd.text_x,
          fnd.text_y,
          top,
          false,
          text_mode,
          "          ",
        );
        svg.push_str("        </g>\n");
      }
    }
  }

  for tnd in &to.nodes {
    let (dfill, dstroke, dsw, dsop, dtop) =
      tree_node_colors(theme, tnd.tone, tnd.changed, tnd.dimmed);
    if let Some(fnd) = from.nodes.iter().find(|n| n.index == tnd.index) {
      let (sfill, sstroke, ssw, ssop, stop) =
        tree_node_colors(theme, fnd.tone, fnd.changed, fnd.dimmed);
      let cx = lerp(fnd.cx, tnd.cx, move_t);
      let cy = lerp(fnd.cy, tnd.cy, move_t);
      let r = lerp(fnd.r, tnd.r, move_t);
      if let Some(u) = pulse_ring
        && tnd.changed
      {
        let col = theme.tone(tnd.tone.unwrap_or(to.tone)).stroke;
        emit_circle_pulse_ring(svg, cx, cy, r, col, u);
      }
      let _ = writeln!(
        svg,
        r##"        <circle cx="{cx:.1}" cy="{cy:.1}" r="{r:.1}" fill="{}" stroke="{}" stroke-opacity="{:.2}" stroke-width="{:.1}"/>"##,
        lerp_color(sfill, dfill, move_t).to_hex(),
        lerp_color(sstroke, dstroke, move_t).to_hex(),
        lerp(ssop, dsop, move_t),
        lerp(ssw, dsw, move_t)
      );
      if tnd.changed && !tnd.dimmed && fade_t > 0.25 {
        let dot_col = theme.tone(tnd.tone.unwrap_or(to.tone)).stroke.to_hex();
        let _ = writeln!(
          svg,
          r##"        <circle cx="{:.1}" cy="{:.1}" r="2.8" fill="{dot_col}" opacity="{fade_t:.2}"/>"##,
          cx + r * 0.68,
          cy - r * 0.68
        );
      }
      if !swapped_slots.contains(&tnd.index) {
        if fnd.value == tnd.value {
          emit_text_runs(
            svg,
            &tnd.runs,
            lerp(fnd.text_x, tnd.text_x, move_t),
            lerp(fnd.text_y, tnd.text_y, move_t),
            lerp(stop, dtop, move_t),
            false,
            text_mode,
            "        ",
          );
        } else {
          // Staggered crossfade avoids double-glyph ghosting during value mutation.
          if fade_t < 0.44 {
            let out_op = (1.0 - ease_in_out_cubic((fade_t / 0.44).clamp(0.0, 1.0))) * stop;
            if out_op > 0.01 {
              emit_text_runs(
                svg,
                &fnd.runs,
                lerp(fnd.text_x, tnd.text_x, move_t),
                lerp(fnd.text_y, tnd.text_y, move_t),
                out_op,
                false,
                text_mode,
                "        ",
              );
            }
          }
          if fade_t > 0.48 {
            let in_op = ease_in_out_cubic(((fade_t - 0.48) / 0.52).clamp(0.0, 1.0)) * dtop;
            if in_op > 0.01 {
              emit_text_runs(
                svg,
                &tnd.runs,
                lerp(fnd.text_x, tnd.text_x, move_t),
                lerp(fnd.text_y, tnd.text_y, move_t),
                in_op,
                false,
                text_mode,
                "        ",
              );
            }
          }
        }
      }
      if let (Some(ix), Some(iy)) = (tnd.index_x, tnd.index_y) {
        let fix = fnd.index_x.unwrap_or(ix);
        let fiy = fnd.index_y.unwrap_or(iy);
        emit_text_runs(
          svg,
          &tnd.index_runs,
          lerp(fix, ix, move_t),
          lerp(fiy, iy, move_t),
          if tnd.dimmed { 0.45 } else { 0.85 },
          false,
          text_mode,
          "        ",
        );
      }
    } else if fade_t > 0.01 {
      let _ = writeln!(svg, r##"        <g opacity="{fade_t:.3}">"##);
      if let Some(u) = pulse_ring
        && tnd.changed
      {
        let col = theme.tone(tnd.tone.unwrap_or(to.tone)).stroke;
        emit_circle_pulse_ring(svg, tnd.cx, tnd.cy, tnd.r, col, u);
      }
      let _ = writeln!(
        svg,
        r##"          <circle cx="{:.1}" cy="{:.1}" r="{:.1}" fill="{}" stroke="{}" stroke-opacity="{dsop:.2}" stroke-width="{dsw:.1}"/>"##,
        tnd.cx,
        tnd.cy,
        tnd.r,
        dfill.to_hex(),
        dstroke.to_hex()
      );
      emit_text_runs(
        svg,
        &tnd.runs,
        tnd.text_x,
        tnd.text_y,
        dtop,
        false,
        text_mode,
        "          ",
      );
      if let (Some(ix), Some(iy)) = (tnd.index_x, tnd.index_y) {
        emit_text_runs(
          svg,
          &tnd.index_runs,
          ix,
          iy,
          0.85,
          false,
          text_mode,
          "          ",
        );
      }
      svg.push_str("        </g>\n");
    }
  }

  for (src_nd, dst_nd, bow) in &swap_flights {
    let dx = dst_nd.cx - src_nd.cx;
    let dy = dst_nd.cy - src_nd.cy;
    let dist = (dx * dx + dy * dy).sqrt().max(1.0);
    let nx = -dy / dist;
    let ny = dx / dist;
    let cpx = (src_nd.cx + dst_nd.cx) * 0.5 + nx * bow;
    let cpy = (src_nd.cy + dst_nd.cy) * 0.5 + ny * bow;
    let omt = 1.0 - move_t;
    let cur_cx = omt * omt * src_nd.cx + 2.0 * omt * move_t * cpx + move_t * move_t * dst_nd.cx;
    let cur_cy = omt * omt * src_nd.cy + 2.0 * omt * move_t * cpy + move_t * move_t * dst_nd.cy;
    let tx_off = dst_nd.text_x - dst_nd.cx;
    let ty_off = dst_nd.text_y - dst_nd.cy;
    svg.push_str("        <g class=\"tree-swap-flight\">\n");
    emit_text_runs(
      svg,
      &dst_nd.runs,
      cur_cx + tx_off,
      cur_cy + ty_off,
      1.0,
      false,
      text_mode,
      "          ",
    );
    svg.push_str("        </g>\n");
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
fn emit_animated_graph(
  svg: &mut String,
  from: &VisualGraphLayout,
  to: &VisualGraphLayout,
  theme: &ResolvedTheme,
  move_t: f32,
  fade_t: f32,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-graph\">\n");
  emit_widget_label(svg, to.label.as_ref().or(from.label.as_ref()), text_mode);

  for fe in &from.edges {
    if !to
      .edges
      .iter()
      .any(|te| te.from == fe.from && te.to == fe.to)
    {
      let op = 1.0 - fade_t;
      if op > 0.01 {
        emit_graph_edge(svg, fe, theme, op, text_mode);
      }
    }
  }

  let emit_edge_step = |svg: &mut String, te: &GraphEdgeLayout| {
    if let Some(fe) = from
      .edges
      .iter()
      .find(|e| e.from == te.from && e.to == te.to)
    {
      let (src_col, src_sw, src_op) = graph_edge_style(fe, theme);
      let (dst_col, dst_sw, dst_op) = graph_edge_style(te, theme);
      let mut interp = te.clone();
      interp.start_x = lerp(fe.start_x, te.start_x, move_t);
      interp.start_y = lerp(fe.start_y, te.start_y, move_t);
      interp.ctrl_x = lerp(fe.ctrl_x, te.ctrl_x, move_t);
      interp.ctrl_y = lerp(fe.ctrl_y, te.ctrl_y, move_t);
      interp.end_x = lerp(fe.end_x, te.end_x, move_t);
      interp.end_y = lerp(fe.end_y, te.end_y, move_t);
      interp.tip_x = lerp(fe.tip_x, te.tip_x, move_t);
      interp.tip_y = lerp(fe.tip_y, te.tip_y, move_t);
      interp.weight_rect = te.weight_rect.map(|dwr| {
        fe.weight_rect
          .map_or(dwr, |swr| lerp_rect(swr, dwr, move_t))
      });
      interp.weight_x = lerp(fe.weight_x, te.weight_x, move_t);
      interp.weight_y = lerp(fe.weight_y, te.weight_y, move_t);
      emit_graph_edge_styled(
        svg,
        &interp,
        theme,
        lerp_color(src_col, dst_col, move_t),
        lerp(src_sw, dst_sw, move_t),
        lerp(src_op, dst_op, move_t),
        text_mode,
      );
    } else if fade_t > 0.01 {
      emit_graph_edge(svg, te, theme, fade_t, text_mode);
    }
  };

  for te in to.edges.iter().filter(|e| !e.active) {
    emit_edge_step(svg, te);
  }
  for te in to.edges.iter().filter(|e| e.active) {
    emit_edge_step(svg, te);
  }

  for fnd in &from.nodes {
    if !to.nodes.iter().any(|tnd| tnd.id == fnd.id) {
      let op = 1.0 - fade_t;
      if op > 0.01 {
        emit_graph_node(svg, fnd, theme, None, op, text_mode);
      }
    }
  }

  for tnd in &to.nodes {
    if let Some(fnd) = from.nodes.iter().find(|n| n.id == tnd.id) {
      let (sfill, sstroke, ssw, ssop, stop) =
        tree_node_colors(theme, fnd.tone, fnd.changed, fnd.dimmed);
      let (dfill, dstroke, dsw, dsop, dtop) =
        tree_node_colors(theme, tnd.tone, tnd.changed, tnd.dimmed);
      let cx = lerp(fnd.cx, tnd.cx, move_t);
      let cy = lerp(fnd.cy, tnd.cy, move_t);
      let r = lerp(fnd.r, tnd.r, move_t);
      if let Some(u) = pulse_ring
        && tnd.changed
      {
        let col = theme.tone(tnd.tone.unwrap_or(Tone::Success)).stroke;
        emit_circle_pulse_ring(svg, cx, cy, r, col, u);
      }
      let _ = writeln!(
        svg,
        r##"        <circle cx="{cx:.1}" cy="{cy:.1}" r="{r:.1}" fill="{}" stroke="{}" stroke-opacity="{:.2}" stroke-width="{:.1}"/>"##,
        lerp_color(sfill, dfill, move_t).to_hex(),
        lerp_color(sstroke, dstroke, move_t).to_hex(),
        lerp(ssop, dsop, move_t),
        lerp(ssw, dsw, move_t)
      );
      if tnd.changed && !tnd.dimmed && fade_t > 0.25 {
        let dot_col = theme
          .tone(tnd.tone.unwrap_or(Tone::Success))
          .stroke
          .to_hex();
        let _ = writeln!(
          svg,
          r##"        <circle cx="{:.1}" cy="{:.1}" r="2.8" fill="{dot_col}" opacity="{fade_t:.2}"/>"##,
          cx + r * 0.68,
          cy - r * 0.68
        );
      }
      emit_text_runs(
        svg,
        &tnd.runs,
        lerp(fnd.text_x, tnd.text_x, move_t),
        lerp(fnd.text_y, tnd.text_y, move_t),
        lerp(stop, dtop, move_t),
        false,
        text_mode,
        "        ",
      );

      match (fnd.badge_rect, tnd.badge_rect) {
        (Some(fbr), Some(tbr)) => {
          let br = lerp_rect(fbr, tbr, move_t);
          let (bbg, bstroke) = if let Some(t) = tnd.tone
            && !tnd.dimmed
          {
            (theme.callout_pill_bg(t), theme.tone(t).stroke)
          } else if tnd.changed && !tnd.dimmed {
            (
              theme.callout_pill_bg(Tone::Success),
              theme.tone(Tone::Success).stroke,
            )
          } else {
            (theme.card_bg, theme.border)
          };
          let _ = writeln!(
            svg,
            r##"        <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="4" ry="4" fill="{}" stroke="{}" stroke-width="1"/>"##,
            br.x,
            br.y,
            br.w,
            br.h,
            bbg.to_hex(),
            bstroke.to_hex()
          );
          if fnd.badge == tnd.badge {
            emit_text_runs(
              svg,
              &tnd.badge_runs,
              lerp(fnd.badge_x, tnd.badge_x, move_t),
              lerp(fnd.badge_y, tnd.badge_y, move_t),
              lerp(stop, dtop, move_t),
              false,
              text_mode,
              "        ",
            );
          } else {
            // Staggered crossfade prevents double-text ghosting on `d=∞ -> d=5` badge updates.
            if fade_t < 0.44 {
              let out_op = (1.0 - ease_in_out_cubic((fade_t / 0.44).clamp(0.0, 1.0))) * stop;
              if out_op > 0.01 {
                emit_text_runs(
                  svg,
                  &fnd.badge_runs,
                  lerp(fnd.badge_x, tnd.badge_x, move_t),
                  lerp(fnd.badge_y, tnd.badge_y, move_t),
                  out_op,
                  false,
                  text_mode,
                  "        ",
                );
              }
            }
            if fade_t > 0.48 {
              let in_op = ease_in_out_cubic(((fade_t - 0.48) / 0.52).clamp(0.0, 1.0)) * dtop;
              if in_op > 0.01 {
                emit_text_runs(
                  svg,
                  &tnd.badge_runs,
                  lerp(fnd.badge_x, tnd.badge_x, move_t),
                  lerp(fnd.badge_y, tnd.badge_y, move_t),
                  in_op,
                  false,
                  text_mode,
                  "        ",
                );
              }
            }
          }
        }
        (None, Some(_)) if fade_t > 0.01 => {
          emit_graph_node(svg, tnd, theme, None, fade_t, text_mode);
        }
        _ => {}
      }
    } else if fade_t > 0.01 {
      emit_graph_node(svg, tnd, theme, pulse_ring, fade_t, text_mode);
    }
  }

  let to_visual_ptr = |gp: &GraphPointerLayout| VisualPointerLayout {
    name: gp.name.clone(),
    index: 0,
    tone: gp.tone,
    position: PointerPosition::Top,
    tier: gp.tier,
    pill_rect: gp.pill_rect,
    text_x: gp.text_x,
    text_y: gp.text_y,
    runs: gp.runs.clone(),
    target_x: gp.target_x,
    target_y: gp.target_y,
    stem_y: gp.stem_y,
  };
  let from_ptrs: Vec<VisualPointerLayout> = from.pointers.iter().map(to_visual_ptr).collect();
  let to_ptrs: Vec<VisualPointerLayout> = to.pointers.iter().map(to_visual_ptr).collect();
  emit_animated_pointers(svg, &from_ptrs, &to_ptrs, theme, move_t, fade_t, text_mode);

  svg.push_str("      </g>\n");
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
