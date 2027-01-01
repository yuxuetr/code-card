//! Pure-Rust deterministic layout and static SVG emission for hierarchical and
//! relational widgets (`tree`, `graph`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn layout_tree(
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

  let present: Vec<(usize, &str)> = tree
    .nodes
    .iter()
    .enumerate()
    .filter_map(|(i, v)| v.as_deref().map(|s| (i, s)))
    .collect();
  if present.is_empty() {
    return VisualTreeLayout {
      label,
      rect: Rect::new(x, y, avail_w, (cy - y + 36.0).max(36.0)),
      tone: tree.tone,
      nodes: Vec::new(),
      edges: Vec::new(),
      pointers: Vec::new(),
    };
  }

  let max_idx = present.iter().map(|&(i, _)| i).max().unwrap_or(0);
  let levels = ((usize::BITS - (max_idx + 1).leading_zeros()) as usize).clamp(1, 5);
  let bottom_cols = 1usize << (levels - 1);
  let slot_w = avail_w / (bottom_cols as f32);
  let r = (slot_w * 0.34).clamp(14.5, 22.0);

  let mut val_font = (base_font_size * 0.78).clamp(11.0, 14.5);
  let max_val_w = present
    .iter()
    .map(|&(_, v)| {
      text_engine.measure_text(
        v,
        FontRole::Code,
        val_font,
        FontStyle {
          bold: true,
          italic: false,
          underline: false,
        },
        custom_font,
      )
    })
    .fold(10.0f32, f32::max);
  let max_inner = r * 1.66;
  if max_val_w > max_inner && max_val_w > 1.0 {
    val_font = (val_font * (max_inner / max_val_w)).clamp(9.2, val_font);
  }

  let ptr_font = (base_font_size * 0.64).clamp(9.8, 12.0);
  let ptr_pill_h = (ptr_font + 8.0).clamp(18.0, 22.0);
  let ptr_gap = 4.0f32;
  let ptr_stem_len = 9.0f32;

  let root_top_ptrs = tree
    .pointers
    .iter()
    .filter(|p| p.index == 0 && p.position == PointerPosition::Top)
    .count();
  let has_any_top_ptr = tree
    .pointers
    .iter()
    .any(|p| p.position == PointerPosition::Top);
  // Reserve at least 1 pointer lane above root whenever the tree has top pointers so
  // nodes stay 0px stationary across steps as a pointer climbs onto the root.
  let top_lanes = root_top_ptrs.max(usize::from(has_any_top_ptr));
  let top_pad = if top_lanes > 0 {
    (top_lanes as f32) * (ptr_pill_h + ptr_gap) + ptr_stem_len + 4.0
  } else {
    6.0
  };
  let has_bot_leaf_ptr = tree.pointers.iter().any(|p| {
    p.position == PointerPosition::Bottom
      && p.index < tree.nodes.len()
      && tree.nodes[p.index].is_some()
      && ((usize::BITS - (p.index + 1).leading_zeros()) as usize) == levels
  });
  let idx_font = (base_font_size * 0.56).clamp(9.0, 11.0);
  let idx_extra = if tree.show_indices {
    idx_font + 5.0
  } else {
    0.0
  };
  let level_gap = (r * 2.0 + idx_extra + 18.0).clamp(54.0, 74.0);
  let nodes_top_y = cy + top_pad;

  let mut node_pos: BTreeMap<usize, (f32, f32)> = BTreeMap::new();
  let mut nodes = Vec::with_capacity(present.len());
  let muted_fg = visual_muted_fg(theme);

  for &(idx, val) in &present {
    let depth = ((usize::BITS - (idx + 1).leading_zeros()) as usize).saturating_sub(1);
    let level_count = 1usize << depth;
    let pos_in_level = idx - (level_count - 1);
    let cx = x + ((pos_in_level as f32 + 0.5) / (level_count as f32)) * avail_w;
    let cy_node = nodes_top_y + (depth as f32) * level_gap + r;
    node_pos.insert(idx, (cx, cy_node));

    let hl = tree.highlights.iter().find(|h| h.index == idx);
    let tone = hl.map(|h| h.tone);
    let changed = hl.is_some_and(|h| h.changed);
    let dimmed = hl.is_some_and(|h| h.dimmed);
    let fill_bg = if dimmed {
      theme.fold_bg
    } else if let Some(t) = tone {
      visual_cell_highlight_bg(theme, t)
    } else {
      theme.card_bg
    };
    let fg = visual_cell_text_fg(theme, fill_bg);
    let span = StyledSpan {
      text: val.to_string(),
      color: fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: val.len(),
    };
    let shaped =
      text_engine.shape_spans(&[span], FontRole::Code, val_font, custom_font, false, mode);
    record_missing_glyphs(
      &format!("{path}.nodes[{idx}]"),
      &shaped.missing_glyphs,
      metrics,
    );

    let (index_x, index_y, index_runs) = if tree.show_indices {
      let id_str = idx.to_string();
      let ispan = StyledSpan {
        text: id_str.clone(),
        color: muted_fg,
        bg: None,
        style: FontStyle::default(),
        byte_start: 0,
        byte_end: id_str.len(),
      };
      let ishaped =
        text_engine.shape_spans(&[ispan], FontRole::Code, idx_font, custom_font, false, mode);
      (
        Some(cx - ishaped.width * 0.5),
        Some(cy_node + r + idx_font + 2.0),
        ishaped.runs,
      )
    } else {
      (None, None, Vec::new())
    };

    nodes.push(TreeNodeLayout {
      index: idx,
      value: val.to_string(),
      cx,
      cy: cy_node,
      r,
      text_x: cx - shaped.width * 0.5,
      text_y: cy_node + val_font * 0.34,
      runs: shaped.runs,
      tone,
      changed,
      dimmed,
      index_x,
      index_y,
      index_runs,
    });
  }

  let active_set: BTreeSet<usize> = tree.active_edges.iter().copied().collect();
  let mut edges = Vec::new();
  for node in &nodes {
    if node.index == 0 {
      continue;
    }
    let parent_idx = (node.index - 1) / 2;
    let Some(&(px, py)) = node_pos.get(&parent_idx) else {
      continue;
    };
    let dx = node.cx - px;
    let dy = node.cy - py;
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < r * 1.5 {
      continue;
    }
    let ux = dx / dist;
    let uy = dy / dist;
    let pad = r + 1.0;
    let parent_dimmed = nodes
      .iter()
      .find(|n| n.index == parent_idx)
      .is_some_and(|n| n.dimmed);
    edges.push(TreeEdgeLayout {
      parent_index: parent_idx,
      child_index: node.index,
      x1: px + ux * pad,
      y1: py + uy * pad,
      x2: node.cx - ux * pad,
      y2: node.cy - uy * pad,
      active: active_set.contains(&node.index),
      dimmed: node.dimmed || parent_dimmed,
      tone: tree.tone,
    });
  }

  // Lay out tree node pointers, shifting left/right child top pointers away from parent edges.
  let mut slot_tiers: BTreeMap<(usize, bool), usize> = BTreeMap::new();
  let mut pointers = Vec::new();
  let max_right = x + avail_w;

  for (pi, ptr) in tree.pointers.iter().enumerate() {
    let Some(&(cx, cy_node)) = node_pos.get(&ptr.index) else {
      continue;
    };
    let tier = *slot_tiers
      .entry((ptr.index, ptr.position == PointerPosition::Bottom))
      .and_modify(|t| *t += 1)
      .or_insert(0);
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
    let pill_w = (shaped.width + 13.0).max(22.0);
    let side_shift = if ptr.index == 0 || ptr.position == PointerPosition::Bottom {
      0.0
    } else if ptr.index % 2 == 1 {
      -r * 0.90
    } else {
      r * 0.90
    };
    let anchor_x = cx + side_shift * 0.45;
    let pill_x = (cx + side_shift - pill_w * 0.5).clamp(x, (max_right - pill_w).max(x));
    let (pill_y, target_y, stem_y) = match ptr.position {
      PointerPosition::Top => {
        let ty = if ptr.index == 0 {
          cy_node - r - 2.0
        } else {
          cy_node - r * 0.88 - 1.5
        };
        let py = ty - ptr_stem_len - ptr_pill_h - (tier as f32) * (ptr_pill_h + ptr_gap);
        (py, ty, py + ptr_pill_h)
      }
      PointerPosition::Bottom => {
        let ty = cy_node + r + idx_extra + 2.0;
        let py = ty + ptr_stem_len + (tier as f32) * (ptr_pill_h + ptr_gap);
        (py, ty, py)
      }
    };
    pointers.push(VisualPointerLayout {
      name: ptr.name.clone(),
      index: ptr.index,
      tone: ptr.tone,
      position: ptr.position,
      tier,
      pill_rect: Rect::new(pill_x, pill_y, pill_w, ptr_pill_h),
      text_x: pill_x + (pill_w - shaped.width) * 0.5,
      text_y: pill_y + ptr_pill_h * 0.5 + ptr_font * 0.34,
      runs: shaped.runs,
      target_x: anchor_x,
      target_y,
      stem_y,
    });
  }

  let nodes_bottom = nodes_top_y + ((levels - 1) as f32) * level_gap + r * 2.0 + idx_extra;
  let ptr_bottom = pointers
    .iter()
    .map(|p| p.pill_rect.bottom())
    .fold(nodes_bottom, f32::max);
  let bot_pad = if has_bot_leaf_ptr { 6.0 } else { 4.0 };
  let total_h = (ptr_bottom - y + bot_pad).max(60.0);

  VisualTreeLayout {
    label,
    rect: Rect::new(x, y, avail_w, total_h),
    tone: tree.tone,
    nodes,
    edges,
    pointers,
  }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn layout_graph(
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

  if graph.nodes.is_empty() {
    return VisualGraphLayout {
      label,
      rect: Rect::new(x, y, avail_w, (cy - y + 36.0).max(36.0)),
      nodes: Vec::new(),
      edges: Vec::new(),
      pointers: Vec::new(),
    };
  }

  let n = graph.nodes.len();
  let r = if n <= 5 {
    21.0f32
  } else if n <= 8 {
    19.0f32
  } else {
    17.0f32
  };
  let mut val_font = (base_font_size * 0.78).clamp(11.0, 14.5);
  let max_val_w = graph
    .nodes
    .iter()
    .map(|nd| {
      let txt = nd.label.as_deref().unwrap_or(&nd.id);
      text_engine.measure_text(
        txt,
        FontRole::Code,
        val_font,
        FontStyle {
          bold: true,
          italic: false,
          underline: false,
        },
        custom_font,
      )
    })
    .fold(10.0f32, f32::max);
  let max_inner = r * 1.66;
  if max_val_w > max_inner && max_val_w > 1.0 {
    val_font = (val_font * (max_inner / max_val_w)).clamp(9.2, val_font);
  }

  let has_badges = graph
    .nodes
    .iter()
    .any(|nd| nd.badge.as_deref().is_some_and(|b| !b.trim().is_empty()));
  let has_ptrs = !graph.pointers.is_empty();
  let has_self_loop = graph.edges.iter().any(|e| e.from == e.to);

  let pad_x = r + 26.0;
  let pad_top = r
    + if has_ptrs {
      32.0
    } else if has_self_loop {
      26.0
    } else {
      10.0
    };
  let pad_bot = r + if has_badges { 26.0 } else { 10.0 };

  let plot_h = match graph.layout {
    GraphLayoutMode::Circle => {
      if n <= 2 {
        24.0f32
      } else {
        let base = if n <= 4 {
          144.0f32
        } else if n <= 6 {
          164.0f32
        } else {
          184.0f32
        };
        base.min((avail_w * 0.44).max(132.0))
      }
    }
    GraphLayoutMode::Grid => {
      let cols = if avail_w >= 520.0 && n <= 6 {
        n.clamp(1, 4)
      } else {
        (n as f32).sqrt().ceil().max(1.0) as usize
      };
      let rows = n.div_ceil(cols);
      let row_step = if has_badges { 96.0f32 } else { 78.0f32 };
      (((rows.saturating_sub(1)) as f32) * row_step).clamp(24.0, 210.0)
    }
    GraphLayoutMode::Coords => {
      let mut min_y = 1.0f32;
      let mut max_y = 0.0f32;
      for nd in &graph.nodes {
        let ny = nd.y.unwrap_or(0.5).clamp(0.0, 1.0);
        min_y = min_y.min(ny);
        max_y = max_y.max(ny);
      }
      if (max_y - min_y) < 0.15 {
        24.0f32
      } else {
        let target = if has_badges { 156.0f32 } else { 132.0f32 };
        target.min((avail_w * 0.44).max(136.0))
      }
    }
  };
  let area_h = pad_top + pad_bot + plot_h;

  let plot_x = x + pad_x;
  let plot_w = (avail_w - pad_x * 2.0).max(72.0);
  let plot_y = cy + pad_top;

  let cols = if avail_w >= 520.0 && n <= 6 {
    n.clamp(1, 4)
  } else {
    (n as f32).sqrt().ceil().max(1.0) as usize
  };
  let rows = n.div_ceil(cols).max(1);

  let badge_font = (base_font_size * 0.60).clamp(9.4, 11.5);
  let badge_h = (badge_font + 6.0).clamp(15.5, 19.0);
  let max_right = x + avail_w;

  let mut pos_by_id: BTreeMap<&str, (f32, f32)> = BTreeMap::new();
  let mut nodes = Vec::with_capacity(n);

  for (ni, nd) in graph.nodes.iter().enumerate() {
    let (cx, cy_node) = match graph.layout {
      GraphLayoutMode::Coords => {
        let nx = nd.x.unwrap_or(0.5).clamp(0.0, 1.0);
        let ny = nd.y.unwrap_or(0.5).clamp(0.0, 1.0);
        (plot_x + nx * plot_w, plot_y + ny * plot_h)
      }
      GraphLayoutMode::Grid => {
        let row = ni / cols;
        let col = ni % cols;
        let nx = if cols <= 1 {
          0.5
        } else {
          (col as f32) / ((cols - 1) as f32)
        };
        let ny = if rows <= 1 {
          0.5
        } else {
          (row as f32) / ((rows - 1) as f32)
        };
        (plot_x + nx * plot_w, plot_y + ny * plot_h)
      }
      GraphLayoutMode::Circle => {
        if let (Some(nx), Some(ny)) = (nd.x, nd.y) {
          (
            plot_x + nx.clamp(0.0, 1.0) * plot_w,
            plot_y + ny.clamp(0.0, 1.0) * plot_h,
          )
        } else if n == 1 {
          (plot_x + plot_w * 0.5, plot_y + plot_h * 0.5)
        } else if n == 2 {
          let nx = if ni == 0 { 0.14 } else { 0.86 };
          (plot_x + nx * plot_w, plot_y + plot_h * 0.5)
        } else {
          let angle =
            -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * (ni as f32) / (n as f32);
          let rx = plot_w * 0.48;
          let ry = plot_h * 0.48;
          (
            plot_x + plot_w * 0.5 + rx * angle.cos(),
            plot_y + plot_h * 0.5 + ry * angle.sin(),
          )
        }
      }
    };
    pos_by_id.insert(nd.id.as_str(), (cx, cy_node));

    let display = nd.label.as_deref().unwrap_or(&nd.id).to_string();
    let fill_bg = if nd.dimmed {
      theme.fold_bg
    } else if let Some(t) = nd.tone {
      visual_cell_highlight_bg(theme, t)
    } else {
      theme.card_bg
    };
    let fg = visual_cell_text_fg(theme, fill_bg);
    let span = StyledSpan {
      text: display.clone(),
      color: fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: display.len(),
    };
    let shaped =
      text_engine.shape_spans(&[span], FontRole::Code, val_font, custom_font, false, mode);
    record_missing_glyphs(
      &format!("{path}.nodes[{ni}]"),
      &shaped.missing_glyphs,
      metrics,
    );

    let mut badge_rect = None;
    let mut badge_x = cx;
    let mut badge_y = cy_node + r + 14.0;
    let mut badge_runs = Vec::new();
    let badge_clean = nd
      .badge
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(ToOwned::to_owned);
    if let Some(ref btext) = badge_clean {
      let bfg = if let Some(t) = nd.tone
        && !nd.dimmed
      {
        theme.callout_label_fg(t)
      } else if nd.changed && !nd.dimmed {
        theme.callout_label_fg(Tone::Success)
      } else {
        visual_cell_text_fg(theme, theme.card_bg)
      };
      let bspan = StyledSpan {
        text: btext.clone(),
        color: bfg,
        bg: None,
        style: FontStyle {
          bold: nd.changed || nd.tone.is_some(),
          italic: false,
          underline: false,
        },
        byte_start: 0,
        byte_end: btext.len(),
      };
      let bshaped = text_engine.shape_spans(
        &[bspan],
        FontRole::Code,
        badge_font,
        custom_font,
        false,
        mode,
      );
      record_missing_glyphs(
        &format!("{path}.nodes[{ni}].badge"),
        &bshaped.missing_glyphs,
        metrics,
      );
      let bw = (bshaped.width + 10.0).max(24.0);
      let bx = (cx - bw * 0.5).clamp(x, (max_right - bw).max(x));
      let by = cy_node + r + 4.5;
      badge_rect = Some(Rect::new(bx, by, bw, badge_h));
      badge_x = bx + (bw - bshaped.width) * 0.5;
      badge_y = by + badge_h * 0.5 + badge_font * 0.34;
      badge_runs = bshaped.runs;
    }

    nodes.push(GraphNodeLayout {
      id: nd.id.clone(),
      display,
      badge: badge_clean,
      cx,
      cy: cy_node,
      r,
      text_x: cx - shaped.width * 0.5,
      text_y: cy_node + val_font * 0.34,
      runs: shaped.runs,
      badge_rect,
      badge_x,
      badge_y,
      badge_runs,
      tone: nd.tone,
      changed: nd.changed,
      dimmed: nd.dimmed,
    });
  }

  let directed_pairs: BTreeSet<(&str, &str)> = graph
    .edges
    .iter()
    .map(|e| (e.from.as_str(), e.to.as_str()))
    .collect();

  let weight_font = (base_font_size * 0.62).clamp(9.6, 12.0);
  let weight_h = (weight_font + 6.0).clamp(16.0, 19.5);
  let mut edges = Vec::with_capacity(graph.edges.len());

  for (ei, edge) in graph.edges.iter().enumerate() {
    let (Some(&(x1, y1)), Some(&(x2, y2))) = (
      pos_by_id.get(edge.from.as_str()),
      pos_by_id.get(edge.to.as_str()),
    ) else {
      continue;
    };

    let is_self_loop = edge.from == edge.to;
    let is_bidir = graph.directed
      && !is_self_loop
      && directed_pairs.contains(&(edge.to.as_str(), edge.from.as_str()));

    let (start_x, start_y, ctrl_x, ctrl_y, end_x, end_y, tip_x, tip_y, mid_x, mid_y, is_curved) =
      if is_self_loop {
        let sx = x1 - r * 0.55;
        let sy = y1 - r * 0.84;
        let tx = x1 + r * 0.55;
        let ty = y1 - r * 0.84;
        let cpx = x1;
        let cpy = y1 - r * 2.55;
        let ex = tx - 2.0;
        let ey = ty - 3.5;
        let mx = 0.25 * sx + 0.5 * cpx + 0.25 * tx;
        let my = 0.25 * sy + 0.5 * cpy + 0.25 * ty;
        (sx, sy, cpx, cpy, ex, ey, tx, ty, mx, my, true)
      } else {
        let dx = x2 - x1;
        let dy = y2 - y1;
        let dist = (dx * dx + dy * dy).sqrt().max(1.0);
        let ux = dx / dist;
        let uy = dy / dist;
        if is_bidir {
          let bow = (dist * 0.16).clamp(15.0, 26.0);
          let cpx = (x1 + x2) * 0.5 - uy * bow;
          let cpy = (y1 + y2) * 0.5 + ux * bow;
          let s_dx = cpx - x1;
          let s_dy = cpy - y1;
          let s_len = (s_dx * s_dx + s_dy * s_dy).sqrt().max(1.0);
          let sx = x1 + (s_dx / s_len) * (r + 1.5);
          let sy = y1 + (s_dy / s_len) * (r + 1.5);

          let e_dx = x2 - cpx;
          let e_dy = y2 - cpy;
          let e_len = (e_dx * e_dx + e_dy * e_dy).sqrt().max(1.0);
          let tx = x2 - (e_dx / e_len) * (r + 1.5);
          let ty = y2 - (e_dy / e_len) * (r + 1.5);
          let arrow_back = if graph.directed { 4.8 } else { 0.0 };
          let ex = tx - (e_dx / e_len) * arrow_back;
          let ey = ty - (e_dy / e_len) * arrow_back;

          let mx = 0.25 * sx + 0.5 * cpx + 0.25 * tx;
          let my = 0.25 * sy + 0.5 * cpy + 0.25 * ty;
          (sx, sy, cpx, cpy, ex, ey, tx, ty, mx, my, true)
        } else {
          let sx = x1 + ux * (r + 1.5);
          let sy = y1 + uy * (r + 1.5);
          let tx = x2 - ux * (r + 1.5);
          let ty = y2 - uy * (r + 1.5);
          let arrow_back = if graph.directed { 4.8 } else { 0.0 };
          let ex = tx - ux * arrow_back;
          let ey = ty - uy * arrow_back;
          let mx = (sx + tx) * 0.5;
          let my = (sy + ty) * 0.5;
          (sx, sy, mx, my, ex, ey, tx, ty, mx, my, false)
        }
      };

    let mut weight_rect = None;
    let mut weight_x = mid_x;
    let mut weight_y = mid_y;
    let mut weight_runs = Vec::new();
    if let Some(wtext) = edge
      .weight
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      let wfg = if edge.active && !edge.dimmed {
        theme.callout_label_fg(edge.tone.unwrap_or(Tone::Accent))
      } else {
        visual_muted_fg(theme)
      };
      let wspan = StyledSpan {
        text: wtext.to_string(),
        color: wfg,
        bg: None,
        style: FontStyle {
          bold: edge.active,
          italic: false,
          underline: false,
        },
        byte_start: 0,
        byte_end: wtext.len(),
      };
      let wshaped = text_engine.shape_spans(
        &[wspan],
        FontRole::Code,
        weight_font,
        custom_font,
        false,
        mode,
      );
      record_missing_glyphs(
        &format!("{path}.edges[{ei}].weight"),
        &wshaped.missing_glyphs,
        metrics,
      );
      let ww = (wshaped.width + 9.0).max(18.0);
      let wx = (mid_x - ww * 0.5).clamp(x, (max_right - ww).max(x));
      let wy = mid_y - weight_h * 0.5;
      weight_rect = Some(Rect::new(wx, wy, ww, weight_h));
      weight_x = wx + (ww - wshaped.width) * 0.5;
      weight_y = wy + weight_h * 0.5 + weight_font * 0.34;
      weight_runs = wshaped.runs;
    }

    edges.push(GraphEdgeLayout {
      from: edge.from.clone(),
      to: edge.to.clone(),
      directed: graph.directed,
      is_curved,
      is_self_loop,
      start_x,
      start_y,
      ctrl_x,
      ctrl_y,
      end_x,
      end_y,
      tip_x,
      tip_y,
      weight_rect,
      weight_x,
      weight_y,
      weight_runs,
      tone: edge.tone,
      active: edge.active,
      dimmed: edge.dimmed,
    });
  }

  let ptr_font = (base_font_size * 0.64).clamp(9.8, 12.0);
  let ptr_pill_h = (ptr_font + 8.0).clamp(18.0, 22.0);
  let ptr_gap = 4.0f32;
  let ptr_stem_len = 8.0f32;
  let mut node_tiers: BTreeMap<&str, usize> = BTreeMap::new();
  let mut pointers = Vec::with_capacity(graph.pointers.len());

  for (pi, ptr) in graph.pointers.iter().enumerate() {
    let Some(&(cx, cy_node)) = pos_by_id.get(ptr.node.as_str()) else {
      continue;
    };
    let tier = *node_tiers
      .entry(ptr.node.as_str())
      .and_modify(|t| *t += 1)
      .or_insert(0);
    let pal = theme.tone(ptr.tone);
    let pspan = StyledSpan {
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
    let pshaped = text_engine.shape_spans(&[pspan], FontRole::Ui, ptr_font, None, true, mode);
    record_missing_glyphs(
      &format!("{path}.pointers[{pi}].name"),
      &pshaped.missing_glyphs,
      metrics,
    );
    let pill_w = (pshaped.width + 13.0).max(22.0);
    let pill_x = (cx - pill_w * 0.5).clamp(x, (max_right - pill_w).max(x));
    let ty = cy_node - r - 2.0;
    let pill_y = ty - ptr_stem_len - ptr_pill_h - (tier as f32) * (ptr_pill_h + ptr_gap);
    let stem_x = cx.clamp(pill_x + 5.0, pill_x + pill_w - 5.0);
    pointers.push(GraphPointerLayout {
      name: ptr.name.clone(),
      node_id: ptr.node.clone(),
      tone: ptr.tone,
      tier,
      pill_rect: Rect::new(pill_x, pill_y, pill_w, ptr_pill_h),
      text_x: pill_x + (pill_w - pshaped.width) * 0.5,
      text_y: pill_y + ptr_pill_h * 0.5 + ptr_font * 0.34,
      runs: pshaped.runs,
      stem_x,
      stem_y: pill_y + ptr_pill_h,
      target_x: cx,
      target_y: ty,
    });
  }

  let min_ptr_y = pointers
    .iter()
    .map(|p| p.pill_rect.y)
    .fold(cy + 2.0, f32::min);
  let shift_down = (cy + 2.0 - min_ptr_y).max(0.0);
  if shift_down > 0.01 {
    for nd in &mut nodes {
      nd.cy += shift_down;
      nd.text_y += shift_down;
      if let Some(ref mut br) = nd.badge_rect {
        br.y += shift_down;
      }
      nd.badge_y += shift_down;
    }
    for e in &mut edges {
      e.start_y += shift_down;
      e.ctrl_y += shift_down;
      e.end_y += shift_down;
      e.tip_y += shift_down;
      if let Some(ref mut wr) = e.weight_rect {
        wr.y += shift_down;
      }
      e.weight_y += shift_down;
    }
    for p in &mut pointers {
      p.pill_rect.y += shift_down;
      p.text_y += shift_down;
      p.stem_y += shift_down;
      p.target_y += shift_down;
    }
  }

  let content_bottom = nodes
    .iter()
    .map(|nd| nd.badge_rect.map_or(nd.cy + nd.r, |br| br.bottom()))
    .fold(cy + area_h + shift_down, f32::max);
  let total_h = (content_bottom - y + 6.0).max(60.0);

  VisualGraphLayout {
    label,
    rect: Rect::new(x, y, avail_w, total_h),
    nodes,
    edges,
    pointers,
  }
}

pub(super) fn emit_circle_pulse_ring(
  svg: &mut String,
  cx: f32,
  cy: f32,
  r: f32,
  color: Color,
  phase: f32,
) {
  let u = phase.clamp(0.0, 1.0);
  let expand = 2.0 + u * 7.0;
  let op = ((1.0 - u) * 0.85).max(0.0);
  if op > 0.01 {
    let _ = writeln!(
      svg,
      r##"        <circle class="visual-pulse" cx="{cx:.1}" cy="{cy:.1}" r="{:.1}" fill="none" stroke="{}" stroke-opacity="{op:.3}" stroke-width="2.0"/>"##,
      r + expand,
      color.to_hex()
    );
  }
}

pub(super) fn tree_node_colors(
  theme: &ResolvedTheme,
  tone: Option<Tone>,
  changed: bool,
  dimmed: bool,
) -> (Color, Color, f32, f32, f32) {
  if dimmed {
    (
      theme.fold_bg,
      theme.border,
      1.1,
      0.55,
      if theme.is_light { 0.58 } else { 0.46 },
    )
  } else if let Some(t) = tone {
    let pal = theme.tone(t);
    (
      visual_cell_highlight_bg(theme, t),
      pal.stroke,
      if changed { 2.2 } else { 1.7 },
      1.0,
      1.0,
    )
  } else {
    (theme.card_bg, theme.border, 1.3, 0.92, 1.0)
  }
}

pub(super) fn emit_tree(
  svg: &mut String,
  tree: &VisualTreeLayout,
  theme: &ResolvedTheme,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-tree\">\n");
  emit_widget_label(svg, tree.label.as_ref(), text_mode);

  for edge in &tree.edges {
    let (stroke, sw, sop) = if edge.active {
      (theme.tone(edge.tone).stroke.to_hex(), 2.4, 0.96)
    } else if edge.dimmed {
      (theme.border.to_hex(), 1.2, 0.42)
    } else {
      (visual_muted_fg(theme).to_hex(), 1.5, 0.65)
    };
    let _ = writeln!(
      svg,
      r##"        <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{stroke}" stroke-opacity="{sop:.2}" stroke-width="{sw:.1}" stroke-linecap="round"/>"##,
      edge.x1, edge.y1, edge.x2, edge.y2
    );
  }

  for nd in &tree.nodes {
    let (fill, stroke, sw, sop, top) = tree_node_colors(theme, nd.tone, nd.changed, nd.dimmed);
    if let Some(u) = pulse_ring
      && nd.changed
    {
      let col = theme.tone(nd.tone.unwrap_or(tree.tone)).stroke;
      emit_circle_pulse_ring(svg, nd.cx, nd.cy, nd.r, col, u);
    }
    let _ = writeln!(
      svg,
      r##"        <circle cx="{:.1}" cy="{:.1}" r="{:.1}" fill="{}" stroke="{}" stroke-opacity="{sop:.2}" stroke-width="{sw:.1}"/>"##,
      nd.cx,
      nd.cy,
      nd.r,
      fill.to_hex(),
      stroke.to_hex()
    );
    if nd.changed && !nd.dimmed {
      let dot_col = theme.tone(nd.tone.unwrap_or(tree.tone)).stroke.to_hex();
      let _ = writeln!(
        svg,
        r##"        <circle cx="{:.1}" cy="{:.1}" r="2.8" fill="{dot_col}"/>"##,
        nd.cx + nd.r * 0.68,
        nd.cy - nd.r * 0.68
      );
    }
    emit_text_runs(
      svg, &nd.runs, nd.text_x, nd.text_y, top, false, text_mode, "        ",
    );
    if let (Some(ix), Some(iy)) = (nd.index_x, nd.index_y) {
      emit_text_runs(
        svg,
        &nd.index_runs,
        ix,
        iy,
        if nd.dimmed { 0.45 } else { 0.85 },
        false,
        text_mode,
        "        ",
      );
    }
  }

  for ptr in &tree.pointers {
    let has_lower = tree
      .pointers
      .iter()
      .any(|o| o.index == ptr.index && o.position == ptr.position && o.tier < ptr.tier);
    let pal = theme.tone(ptr.tone);
    let color = pal.badge_bg.to_hex();
    let stem_x = ptr
      .target_x
      .clamp(ptr.pill_rect.x + 5.0, ptr.pill_rect.right() - 5.0);
    let dx = ptr.target_x - stem_x;
    let dy = ptr.target_y - ptr.stem_y;
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let line_end_x = if has_lower {
      ptr.target_x
    } else {
      ptr.target_x - (dx / len) * 4.2
    };
    let line_end_y = if has_lower {
      ptr.target_y
    } else {
      ptr.target_y - (dy / len) * 4.2
    };
    let _ = writeln!(
      svg,
      r##"        <line x1="{stem_x:.1}" y1="{:.1}" x2="{line_end_x:.1}" y2="{line_end_y:.1}" stroke="{color}" stroke-width="1.5" stroke-linecap="round"/>"##,
      ptr.stem_y
    );
    if !has_lower {
      emit_arrowhead(
        svg,
        stem_x,
        ptr.stem_y,
        ptr.target_x,
        ptr.target_y,
        5.2,
        &color,
      );
    }
  }
  for ptr in &tree.pointers {
    emit_visual_pointer_pill(svg, ptr, theme, 1.0, text_mode);
  }

  svg.push_str("      </g>\n");
}

pub(super) fn graph_edge_style(edge: &GraphEdgeLayout, theme: &ResolvedTheme) -> (Color, f32, f32) {
  if edge.active && !edge.dimmed {
    (
      theme.tone(edge.tone.unwrap_or(Tone::Accent)).stroke,
      2.4,
      0.98,
    )
  } else if edge.dimmed {
    (theme.border, 1.2, 0.36)
  } else if let Some(t) = edge.tone {
    (theme.tone(t).stroke, 1.8, 0.85)
  } else {
    (visual_muted_fg(theme), 1.5, 0.72)
  }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_graph_edge_styled(
  svg: &mut String,
  edge: &GraphEdgeLayout,
  theme: &ResolvedTheme,
  stroke_col: Color,
  sw: f32,
  eff_op: f32,
  text_mode: TextRenderMode,
) {
  if eff_op <= 0.01 {
    return;
  }
  let color = stroke_col.to_hex();
  let _ = writeln!(svg, r##"        <g opacity="{eff_op:.3}">"##);
  if edge.is_curved || edge.is_self_loop {
    let _ = writeln!(
      svg,
      r##"          <path d="M {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1}" fill="none" stroke="{color}" stroke-width="{sw:.1}" stroke-linecap="round"/>"##,
      edge.start_x, edge.start_y, edge.ctrl_x, edge.ctrl_y, edge.end_x, edge.end_y
    );
    if edge.directed {
      emit_arrowhead(
        svg,
        edge.ctrl_x,
        edge.ctrl_y,
        edge.tip_x,
        edge.tip_y,
        6.0,
        &color,
      );
    }
  } else {
    let _ = writeln!(
      svg,
      r##"          <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{color}" stroke-width="{sw:.1}" stroke-linecap="round"/>"##,
      edge.start_x, edge.start_y, edge.end_x, edge.end_y
    );
    if edge.directed {
      emit_arrowhead(
        svg,
        edge.start_x,
        edge.start_y,
        edge.tip_x,
        edge.tip_y,
        6.0,
        &color,
      );
    }
  }
  if let Some(wr) = edge.weight_rect {
    let (wbg, wborder) = if edge.active && !edge.dimmed {
      let t = edge.tone.unwrap_or(Tone::Accent);
      (theme.callout_pill_bg(t), theme.tone(t).stroke)
    } else {
      (visual_surface_bg(theme), theme.border)
    };
    let _ = writeln!(
      svg,
      r##"          <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="4" ry="4" fill="{}" stroke="{}" stroke-width="1"/>"##,
      wr.x,
      wr.y,
      wr.w,
      wr.h,
      wbg.to_hex(),
      wborder.to_hex()
    );
    emit_text_runs(
      svg,
      &edge.weight_runs,
      edge.weight_x,
      edge.weight_y,
      1.0,
      false,
      text_mode,
      "          ",
    );
  }
  svg.push_str("        </g>\n");
}

pub(super) fn emit_graph_edge(
  svg: &mut String,
  edge: &GraphEdgeLayout,
  theme: &ResolvedTheme,
  opacity: f32,
  text_mode: TextRenderMode,
) {
  let (col, sw, base_op) = graph_edge_style(edge, theme);
  emit_graph_edge_styled(
    svg,
    edge,
    theme,
    col,
    sw,
    (base_op * opacity).clamp(0.0, 1.0),
    text_mode,
  );
}

pub(super) fn emit_graph_node(
  svg: &mut String,
  nd: &GraphNodeLayout,
  theme: &ResolvedTheme,
  pulse_ring: Option<f32>,
  opacity: f32,
  text_mode: TextRenderMode,
) {
  if opacity <= 0.01 {
    return;
  }
  let (fill, stroke, sw, sop, top) = tree_node_colors(theme, nd.tone, nd.changed, nd.dimmed);
  let _ = writeln!(svg, r##"        <g opacity="{opacity:.3}">"##);
  if let Some(u) = pulse_ring
    && nd.changed
  {
    let col = theme.tone(nd.tone.unwrap_or(Tone::Success)).stroke;
    emit_circle_pulse_ring(svg, nd.cx, nd.cy, nd.r, col, u);
  }
  let _ = writeln!(
    svg,
    r##"          <circle cx="{:.1}" cy="{:.1}" r="{:.1}" fill="{}" stroke="{}" stroke-opacity="{sop:.2}" stroke-width="{sw:.1}"/>"##,
    nd.cx,
    nd.cy,
    nd.r,
    fill.to_hex(),
    stroke.to_hex()
  );
  if nd.changed && !nd.dimmed {
    let dot_col = theme.tone(nd.tone.unwrap_or(Tone::Success)).stroke.to_hex();
    let _ = writeln!(
      svg,
      r##"          <circle cx="{:.1}" cy="{:.1}" r="2.8" fill="{dot_col}"/>"##,
      nd.cx + nd.r * 0.68,
      nd.cy - nd.r * 0.68
    );
  }
  emit_text_runs(
    svg,
    &nd.runs,
    nd.text_x,
    nd.text_y,
    top,
    false,
    text_mode,
    "          ",
  );
  if let Some(br) = nd.badge_rect {
    let (bbg, bstroke) = if let Some(t) = nd.tone
      && !nd.dimmed
    {
      (theme.callout_pill_bg(t), theme.tone(t).stroke)
    } else if nd.changed && !nd.dimmed {
      (
        theme.callout_pill_bg(Tone::Success),
        theme.tone(Tone::Success).stroke,
      )
    } else {
      (theme.card_bg, theme.border)
    };
    let _ = writeln!(
      svg,
      r##"          <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="4" ry="4" fill="{}" stroke="{}" stroke-opacity="{:.2}" stroke-width="1"/>"##,
      br.x,
      br.y,
      br.w,
      br.h,
      bbg.to_hex(),
      bstroke.to_hex(),
      if nd.dimmed { 0.45 } else { 0.85 }
    );
    emit_text_runs(
      svg,
      &nd.badge_runs,
      nd.badge_x,
      nd.badge_y,
      top,
      false,
      text_mode,
      "          ",
    );
  }
  svg.push_str("        </g>\n");
}

pub(super) fn emit_graph(
  svg: &mut String,
  graph: &VisualGraphLayout,
  theme: &ResolvedTheme,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  svg.push_str("      <g class=\"visual-graph\">\n");
  emit_widget_label(svg, graph.label.as_ref(), text_mode);

  for edge in graph.edges.iter().filter(|e| !e.active) {
    emit_graph_edge(svg, edge, theme, 1.0, text_mode);
  }
  for edge in graph.edges.iter().filter(|e| e.active) {
    emit_graph_edge(svg, edge, theme, 1.0, text_mode);
  }

  for nd in &graph.nodes {
    emit_graph_node(svg, nd, theme, pulse_ring, 1.0, text_mode);
  }

  for ptr in &graph.pointers {
    let has_lower = graph
      .pointers
      .iter()
      .any(|o| o.node_id == ptr.node_id && o.tier < ptr.tier);
    let color = theme.tone(ptr.tone).badge_bg.to_hex();
    let end_y = if has_lower {
      ptr.target_y
    } else {
      (ptr.target_y - 4.2).max(ptr.stem_y)
    };
    let _ = writeln!(
      svg,
      r##"        <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{end_y:.1}" stroke="{color}" stroke-width="1.5" stroke-linecap="round"/>"##,
      ptr.stem_x, ptr.stem_y, ptr.target_x
    );
    if !has_lower {
      emit_arrowhead(
        svg,
        ptr.stem_x,
        ptr.stem_y,
        ptr.target_x,
        ptr.target_y,
        5.2,
        &color,
      );
    }
  }
  for ptr in &graph.pointers {
    let pr = ptr.pill_rect;
    let rx = (pr.h * 0.5).min(10.0);
    let color = theme.tone(ptr.tone).badge_bg.to_hex();
    let _ = writeln!(
      svg,
      r##"        <g class="visual-pointer" data-pointer="{}">"##,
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

  svg.push_str("      </g>\n");
}
