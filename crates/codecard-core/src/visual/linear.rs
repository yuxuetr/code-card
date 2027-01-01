//! Pure-Rust deterministic layout and static SVG emission for linear data-structure
//! widgets (`array`, `matrix`, `stack`, `queue`, `map`, `list`).

use std::fmt::Write as _;

use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn layout_array(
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
pub(super) fn layout_matrix(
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
pub(super) fn layout_stack(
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
pub(super) fn layout_queue(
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
pub(super) fn layout_map(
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
pub(super) fn layout_list(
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

pub(super) fn emit_array(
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

pub(super) fn emit_matrix(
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

pub(super) fn emit_stack(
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

pub(super) fn emit_queue(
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

pub(super) fn emit_map(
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

pub(super) fn emit_list(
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
