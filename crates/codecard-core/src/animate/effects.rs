//! Cinematic code animation effects (`Stage 2.3`):
//! - Vector-crisp `CameraMode::FocusZoom` framing & interpolation (16:9 and 9:16 safe),
//! - Smooth cross-step spotlight focus band gliding & tone color morphing,
//! - `TransitionKind::Typewriter` UTF-8 character-by-character reveal with live cursor,
//! - `TransitionKind::Fade` crossfade, and
//! - Callout pop-in / slide-out animation helpers.

use std::fmt::Write as _;

use crate::ir::{CameraMode, FocusMode, ShadowStyle, Tone};
use crate::layout::{CardLayout, FocusGroupLayout, PaneLayout, PaneRow, Rect};
use crate::render::{
  SvgTarget, emit_backdrop_defs, emit_canvas_background, emit_chrome, emit_execution_cursor,
  emit_header_badges, emit_inline_callout, emit_layered_shadow, emit_progress_badge,
  emit_side_callout, emit_terminal, emit_text_runs, emit_value_lens, escape_xml, lerp_color,
};
use crate::text::TextRenderMode;
use crate::theme::{Color, ResolvedTheme};

use super::magic_move::{ease_in_out_cubic, ease_magic_move, lerp, lerp_rect};
use super::storyboard::{Storyboard, StoryboardStep};

/// Vector-space 2D camera transform (`translate(tx, ty) scale(scale)`) applied inside SVG
/// so zoomed code renders directly from vector glyph outlines with zero blur or pixel jitter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraTransform {
  pub scale: f32,
  pub tx: f32,
  pub ty: f32,
}

impl Default for CameraTransform {
  fn default() -> Self {
    Self::identity()
  }
}

impl CameraTransform {
  /// Neutral identity camera (`scale = 1.0`, zero translation).
  #[must_use]
  pub const fn identity() -> Self {
    Self {
      scale: 1.0,
      tx: 0.0,
      ty: 0.0,
    }
  }

  /// Returns `true` when this transform is effectively identity.
  #[must_use]
  pub fn is_identity(self) -> bool {
    (self.scale - 1.0).abs() < 0.0005 && self.tx.abs() < 0.05 && self.ty.abs() < 0.05
  }

  /// Smoothly interpolates between two camera states at eased progress `t ∈ [0.0, 1.0]`.
  #[must_use]
  pub fn lerp(self, other: Self, t: f32) -> Self {
    Self {
      scale: lerp(self.scale, other.scale, t),
      tx: lerp(self.tx, other.tx, t),
      ty: lerp(self.ty, other.ty, t),
    }
  }

  /// Formats the SVG `transform="..."` attribute value with deterministic precision.
  #[must_use]
  pub fn to_svg_transform(self) -> String {
    format!(
      "translate({:.3} {:.3}) scale({:.5})",
      self.tx, self.ty, self.scale
    )
  }

  /// Maps a point `(x, y)` from logical card coordinates to final viewport coordinates.
  #[must_use]
  pub fn map_point(self, x: f32, y: f32) -> (f32, f32) {
    (x * self.scale + self.tx, y * self.scale + self.ty)
  }
}

/// Computes the deterministic vector camera framing for one [`StoryboardStep`], keeping
/// focused code and callouts safely framed on both `16:9` landscape and `9:16` portrait canvases.
#[must_use]
pub fn compute_step_camera(step: &StoryboardStep, canvas_w: f32, canvas_h: f32) -> CameraTransform {
  if step.camera.mode != CameraMode::FocusZoom {
    return CameraTransform::identity();
  }

  let is_portrait = canvas_h > canvas_w;
  let default_zoom = if is_portrait { 1.14 } else { 1.18 };
  let requested_zoom = step.camera.zoom.unwrap_or(default_zoom).clamp(1.0, 2.0);
  if requested_zoom <= 1.001 {
    return CameraTransform::identity();
  }

  let layout = &step.layout;
  let focus_rect = compute_focus_content_bounds(layout);
  let safe_margin = if is_portrait { 28.0 } else { 36.0 };

  // Ensure the focused content box never overflows the viewport after zoom.
  let max_zoom_x = ((canvas_w - 2.0 * safe_margin) / focus_rect.w.max(1.0)).max(1.0);
  let max_zoom_y = ((canvas_h - 2.0 * safe_margin) / focus_rect.h.max(1.0)).max(1.0);
  let z = requested_zoom
    .min(max_zoom_x)
    .min(max_zoom_y)
    .clamp(1.0, 2.0);
  if z <= 1.001 {
    return CameraTransform::identity();
  }

  // Blend horizontally toward focused code, while preventing wide cards from drifting
  // rightward and exposing empty left margin while clipping the card's right edge.
  let card_cx = layout.card_rect.x + layout.card_rect.w * 0.5;
  let focus_cx = focus_rect.x + focus_rect.w * 0.5;
  let focus_cy = focus_rect.y + focus_rect.h * 0.5;
  let target_cx = lerp(card_cx, focus_cx, 0.35);

  let raw_tx = canvas_w * 0.5 - target_cx * z;
  let raw_ty = canvas_h * 0.5 - focus_cy * z;

  // Keep zoomed card well-balanced horizontally: never push card left edge further right than
  // its unzoomed position when the zoomed card already spans the viewport width.
  let card_left_cap = layout.card_rect.x - layout.card_rect.x * z;
  let card_right_floor = (canvas_w - layout.card_rect.x) - layout.card_rect.right() * z;
  let balanced_tx = if card_right_floor <= card_left_cap {
    raw_tx.clamp(card_right_floor, card_left_cap)
  } else {
    raw_tx
  };

  // Also ensure the focused content box stays strictly inside safe margins:
  //   focus_rect.x * z + tx >= safe_margin                 => tx >= safe_margin - focus_rect.x * z
  //   focus_rect.right() * z + tx <= canvas_w - safe_margin => tx <= (canvas_w - safe_margin) - focus_rect.right() * z
  let min_tx = safe_margin - focus_rect.x * z;
  let max_tx = (canvas_w - safe_margin) - focus_rect.right() * z;
  let tx = if min_tx <= max_tx {
    balanced_tx.clamp(min_tx, max_tx)
  } else {
    canvas_w * 0.5 - focus_cx * z
  };

  let min_ty = safe_margin - focus_rect.y * z;
  let max_ty = (canvas_h - safe_margin) - focus_rect.bottom() * z;
  let ty = if min_ty <= max_ty {
    raw_ty.clamp(min_ty, max_ty)
  } else {
    canvas_h * 0.5 - focus_cy * z
  };

  CameraTransform { scale: z, tx, ty }
}

/// Computes the tight visual bounding box around focused code lines + their callouts.
fn compute_focus_content_bounds(layout: &CardLayout) -> Rect {
  let Some(pane) = layout.panes.first() else {
    return layout.card_rect;
  };
  if pane.focus_groups.is_empty() {
    return layout.card_rect;
  }

  let mut min_x = f32::INFINITY;
  let mut min_y = f32::INFINITY;
  let mut max_x = f32::NEG_INFINITY;
  let mut max_y = f32::NEG_INFINITY;

  for fg in &pane.focus_groups {
    min_y = min_y.min(fg.rect.y - 6.0);
    max_y = max_y.max(fg.rect.bottom() + 6.0);
  }

  let mut saw_focused_code = false;
  for row in &pane.rows {
    match row {
      PaneRow::Code(c) if c.focus_group_idx.is_some() => {
        saw_focused_code = true;
        let row_left = pane.gutter_x.min(pane.code_x - 24.0);
        let row_right = (pane.code_x + c.measured_width + 36.0).min(pane.rect.right());
        min_x = min_x.min(row_left);
        max_x = max_x.max(row_right);
        min_y = min_y.min(c.y);
        max_y = max_y.max(c.y + c.height);
      }
      PaneRow::InlineCallout(ic) => {
        min_x = min_x.min(ic.pill_rect.x - 10.0);
        max_x = max_x.max(ic.pill_rect.right() + 16.0);
        min_y = min_y.min(ic.pill_rect.y - 6.0);
        max_y = max_y.max(ic.pill_rect.bottom() + 8.0);
      }
      _ => {}
    }
  }
  for sc in &pane.side_callouts {
    min_x = min_x.min(sc.box_rect.x - 12.0);
    max_x = max_x.max(sc.box_rect.right() + 12.0);
    min_y = min_y.min(sc.box_rect.y - 6.0);
    max_y = max_y.max(sc.box_rect.bottom() + 6.0);
  }
  for vl in &pane.value_lenses {
    min_x = min_x.min(vl.rect.x - 8.0);
    max_x = max_x.max(vl.rect.right() + 12.0);
    min_y = min_y.min(vl.rect.y - 4.0);
    max_y = max_y.max(vl.rect.bottom() + 4.0);
  }

  if !saw_focused_code || !min_x.is_finite() || !min_y.is_finite() {
    let first = pane.focus_groups[0].rect;
    return first;
  }

  Rect::new(
    min_x,
    min_y,
    (max_x - min_x).max(80.0),
    (max_y - min_y).max(40.0),
  )
}

/// Applies a vector [`CameraTransform`] around the foreground card content of an already-emitted
/// standalone SVG string while keeping `<defs>` and any opaque canvas backdrop stationary.
#[must_use]
pub fn apply_camera_to_svg(svg: &str, camera: CameraTransform, transparent: bool) -> String {
  if camera.is_identity() {
    return svg.to_string();
  }
  let Some(defs_end) = svg.find("</defs>\n") else {
    return svg.to_string();
  };
  let mut insert_at = defs_end + "</defs>\n".len();

  // If the canvas has a stationary backdrop `<rect id="canvas-backdrop" .../>` (or legacy
  // opaque `<rect x="0" y="0" .../>`), leave it outside the camera transform so zooming/panning
  // never exposes empty edges around the canvas.
  if let Some(rest) = svg.get(insert_at..)
    && (rest.starts_with(r#"  <rect id="canvas-backdrop""#)
      || (!transparent && rest.starts_with(r#"  <rect x="0" y="0""#)))
    && let Some(nl) = rest.find('\n')
  {
    insert_at += nl + 1;
  }

  let Some(close_pos) = svg.rfind("</svg>") else {
    return svg.to_string();
  };
  if insert_at >= close_pos {
    return svg.to_string();
  }

  let mut out = String::with_capacity(svg.len() + 96);
  out.push_str(&svg[..insert_at]);
  let _ = writeln!(
    out,
    r##"  <g id="camera" transform="{}">"##,
    camera.to_svg_transform()
  );
  out.push_str(&svg[insert_at..close_pos]);
  out.push_str("  </g>\n");
  out.push_str(&svg[close_pos..]);
  out
}

// ---------------------------------------------------------------------------
// Smooth Spotlight Focus Band Gliding
// ---------------------------------------------------------------------------

/// Interpolatable visual state of one focus highlight band across a step transition.
#[derive(Debug, Clone, PartialEq)]
pub struct FocusBandState {
  pub mode: FocusMode,
  pub rect: Rect,
  pub fill: Color,
  pub fill_opacity: f32,
  pub stroke: Color,
  pub opacity: f32,
}

/// Trajectory for a focus highlight band (`Matched` glides & morphs color; `Exiting`/`Entering`
/// crossfade cleanly without popping).
#[derive(Debug, Clone, PartialEq)]
pub enum FocusBandTrajectory {
  Matched {
    from_mode: FocusMode,
    to_mode: FocusMode,
    from_rect: Rect,
    to_rect: Rect,
    from_tone: Tone,
    to_tone: Tone,
  },
  Exiting {
    mode: FocusMode,
    rect: Rect,
    tone: Tone,
  },
  Entering {
    mode: FocusMode,
    rect: Rect,
    tone: Tone,
  },
}

/// Matches focus groups between consecutive panes (preferring identical badge labels, then
/// ordinal pairing) so spotlight bands glide smoothly from old lines to new lines.
#[must_use]
pub fn build_focus_band_trajectories(
  from_pane: Option<&PaneLayout>,
  to_pane: Option<&PaneLayout>,
) -> Vec<FocusBandTrajectory> {
  let empty: &[FocusGroupLayout] = &[];
  let from_groups = from_pane.map_or(empty, |p| p.focus_groups.as_slice());
  let to_groups = to_pane.map_or(empty, |p| p.focus_groups.as_slice());

  let mut out = Vec::new();
  let mut from_used = vec![false; from_groups.len()];
  let mut to_used = vec![false; to_groups.len()];

  // Pass 1: Match by explicit badge (e.g. `①` -> `①`).
  for (fi, fg) in from_groups.iter().enumerate() {
    let Some(ref badge) = fg.badge else {
      continue;
    };
    if let Some((ti, tg)) = to_groups
      .iter()
      .enumerate()
      .find(|(ti, tg)| !to_used[*ti] && tg.badge.as_deref() == Some(badge.as_str()))
    {
      from_used[fi] = true;
      to_used[ti] = true;
      out.push(FocusBandTrajectory::Matched {
        from_mode: fg.mode,
        to_mode: tg.mode,
        from_rect: fg.rect,
        to_rect: tg.rect,
        from_tone: fg.tone,
        to_tone: tg.tone,
      });
    }
  }

  // Pass 2: Pair remaining groups in visual top-to-bottom order so a single spotlight smoothly
  // glides from step N's emphasized line(s) to step N+1's emphasized line(s).
  let rem_from: Vec<usize> = (0..from_groups.len()).filter(|&i| !from_used[i]).collect();
  let rem_to: Vec<usize> = (0..to_groups.len()).filter(|&i| !to_used[i]).collect();
  let pair_n = rem_from.len().min(rem_to.len());
  for k in 0..pair_n {
    let fi = rem_from[k];
    let ti = rem_to[k];
    from_used[fi] = true;
    to_used[ti] = true;
    let fg = &from_groups[fi];
    let tg = &to_groups[ti];
    out.push(FocusBandTrajectory::Matched {
      from_mode: fg.mode,
      to_mode: tg.mode,
      from_rect: fg.rect,
      to_rect: tg.rect,
      from_tone: fg.tone,
      to_tone: tg.tone,
    });
  }

  for (fi, fg) in from_groups.iter().enumerate() {
    if !from_used[fi] {
      out.push(FocusBandTrajectory::Exiting {
        mode: fg.mode,
        rect: fg.rect,
        tone: fg.tone,
      });
    }
  }
  for (ti, tg) in to_groups.iter().enumerate() {
    if !to_used[ti] {
      out.push(FocusBandTrajectory::Entering {
        mode: tg.mode,
        rect: tg.rect,
        tone: tg.tone,
      });
    }
  }

  out
}

/// Evaluates focus band rectangles, colors, and opacities at `progress ∈ [0.0, 1.0]`.
#[must_use]
pub fn evaluate_focus_bands(
  trajectories: &[FocusBandTrajectory],
  theme: &ResolvedTheme,
  progress: f32,
) -> Vec<FocusBandState> {
  let p = progress.clamp(0.0, 1.0);
  let move_t = ease_magic_move(p);
  let fade_t = ease_in_out_cubic(p);
  let exit_op = if p >= 0.45 {
    0.0
  } else {
    1.0 - ease_in_out_cubic(p / 0.45)
  };
  let enter_u = ((p - 0.35) / 0.65).clamp(0.0, 1.0);
  let enter_op = ease_in_out_cubic(enter_u);

  let mut states = Vec::with_capacity(trajectories.len());
  for traj in trajectories {
    match *traj {
      FocusBandTrajectory::Matched {
        from_mode,
        to_mode,
        from_rect,
        to_rect,
        from_tone,
        to_tone,
      } => {
        let fp = theme.tone(from_tone);
        let tp = theme.tone(to_tone);
        states.push(FocusBandState {
          mode: if p < 0.5 { from_mode } else { to_mode },
          rect: lerp_rect(from_rect, to_rect, move_t),
          fill: lerp_color(fp.fill, tp.fill, fade_t),
          fill_opacity: lerp(fp.fill_opacity, tp.fill_opacity, fade_t),
          stroke: lerp_color(fp.stroke, tp.stroke, fade_t),
          opacity: 1.0,
        });
      }
      FocusBandTrajectory::Exiting { mode, rect, tone } => {
        if exit_op > 0.01 {
          let pal = theme.tone(tone);
          states.push(FocusBandState {
            mode,
            rect,
            fill: pal.fill,
            fill_opacity: pal.fill_opacity,
            stroke: pal.stroke,
            opacity: exit_op,
          });
        }
      }
      FocusBandTrajectory::Entering { mode, rect, tone } => {
        if enter_op > 0.01 {
          let pal = theme.tone(tone);
          states.push(FocusBandState {
            mode,
            rect,
            fill: pal.fill,
            fill_opacity: pal.fill_opacity,
            stroke: pal.stroke,
            opacity: enter_op,
          });
        }
      }
    }
  }
  states
}

/// Emits smoothly gliding spotlight / box / popout focus bands into an SVG frame.
pub(crate) fn emit_animated_focus_bands(svg: &mut String, bands: &[FocusBandState]) {
  for band in bands {
    if band.opacity <= 0.01 {
      continue;
    }
    let r = band.rect;
    let fill_hex = band.fill.to_hex();
    let stroke_hex = band.stroke.to_hex();
    let eff_fill_op = band.fill_opacity * band.opacity;

    match band.mode {
      FocusMode::Spotlight | FocusMode::Band => {
        let _ = writeln!(
          svg,
          r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="4" fill="{fill_hex}" fill-opacity="{eff_fill_op:.3}"/>"##,
          r.x, r.y, r.w, r.h
        );
        let _ = writeln!(
          svg,
          r##"    <rect x="{:.1}" y="{:.1}" width="4" height="{:.1}" rx="2" fill="{stroke_hex}" fill-opacity="{:.3}"/>"##,
          r.x, r.y, r.h, band.opacity
        );
      }
      FocusMode::Box => {
        let _ = writeln!(
          svg,
          r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="7" fill="{fill_hex}" fill-opacity="{:.3}" stroke="{stroke_hex}" stroke-opacity="{:.3}" stroke-width="1.6"/>"##,
          r.x + 2.0,
          r.y,
          (r.w - 4.0).max(20.0),
          r.h,
          eff_fill_op * 0.75,
          band.opacity
        );
      }
      FocusMode::Popout => {
        let _ = writeln!(
          svg,
          r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="8" fill="{fill_hex}" fill-opacity="{:.3}" stroke="{stroke_hex}" stroke-opacity="{:.3}" stroke-width="2"/>"##,
          r.x - 4.0,
          r.y - 2.0,
          r.w + 8.0,
          r.h + 4.0,
          eff_fill_op * 1.15,
          band.opacity
        );
        let _ = writeln!(
          svg,
          r##"    <rect x="{:.1}" y="{:.1}" width="5" height="{:.1}" rx="2.5" fill="{stroke_hex}" fill-opacity="{:.3}"/>"##,
          r.x - 3.0,
          r.y - 1.0,
          (r.h + 2.0).max(10.0),
          band.opacity
        );
      }
    }
  }
}

/// Emits animated execution-trace value lenses (`values`) across a step transition:
/// unchanged lenses glide smoothly, updated/inserted lenses fade in with a subtle upward
/// settle, and `changed: true` lenses fire a pure-vector expanding pulse ring.
pub(crate) fn emit_animated_value_lenses(
  svg: &mut String,
  from_pane: Option<&PaneLayout>,
  to_pane: Option<&PaneLayout>,
  theme: &ResolvedTheme,
  progress: f32,
  text_mode: TextRenderMode,
) {
  let p = progress.clamp(0.0, 1.0);
  let from_lenses = from_pane.map_or(&[][..], |fp| fp.value_lenses.as_slice());
  let to_lenses = to_pane.map_or(&[][..], |tp| tp.value_lenses.as_slice());
  if from_lenses.is_empty() && to_lenses.is_empty() {
    return;
  }

  let mut matched_from = vec![false; from_lenses.len()];
  let mut matched_to = vec![false; to_lenses.len()];
  let move_t = ease_magic_move(p);

  // 1. Persisting unchanged lenses (same source line & exact text & `!to.changed`): smooth glide.
  for (ti, tl) in to_lenses.iter().enumerate() {
    if tl.changed {
      continue;
    }
    if let Some((fi, fl)) = from_lenses.iter().enumerate().find(|(fi, fl)| {
      !matched_from[*fi] && fl.source_line_idx == tl.source_line_idx && fl.text == tl.text
    }) {
      matched_from[fi] = true;
      matched_to[ti] = true;
      let mut morphed = tl.clone();
      let dx = lerp(fl.rect.x, tl.rect.x, move_t) - tl.rect.x;
      let dy = lerp(fl.rect.y, tl.rect.y, move_t) - tl.rect.y;
      morphed.rect.x += dx;
      morphed.rect.y += dy;
      morphed.text_x += dx;
      morphed.text_y += dy;
      if let Some((ref mut x1, ref mut cy, ref mut x2)) = morphed.connector {
        *x1 += dx;
        *cy += dy;
        *x2 += dx;
      }
      emit_value_lens(svg, &morphed, theme, 1.0, None, text_mode);
    }
  }

  // 2. Exiting / replaced lenses from `from_pane`: fade out smoothly in [0.0, 0.38].
  if p < 0.40 {
    let exit_u = (p / 0.40).clamp(0.0, 1.0);
    let op = 1.0 - ease_in_out_cubic(exit_u);
    let dy = -3.0 * ease_in_out_cubic(exit_u);
    if op > 0.01 {
      let has_exiting = matched_from.iter().any(|&m| !m);
      if has_exiting {
        let _ = writeln!(svg, r##"    <g transform="translate(0 {dy:.2})">"##);
        for (fi, fl) in from_lenses.iter().enumerate() {
          if !matched_from[fi] {
            emit_value_lens(svg, fl, theme, op, None, text_mode);
          }
        }
        svg.push_str("    </g>\n");
      }
    }
  }

  // 3. Entering / updated lenses from `to_pane`: settle in [0.34, 0.82] + pulse ring if `changed`.
  if p > 0.34 {
    let enter_u = ((p - 0.34) / 0.48).clamp(0.0, 1.0);
    let op = ease_in_out_cubic(enter_u);
    let dy = 4.0 * (1.0 - ease_magic_move(enter_u));
    let pulse_u = ((p - 0.38) / 0.62).clamp(0.0, 1.0);
    if op > 0.01 {
      let has_entering = matched_to.iter().any(|&m| !m);
      if has_entering {
        let _ = writeln!(svg, r##"    <g transform="translate(0 {dy:.2})">"##);
        for (ti, tl) in to_lenses.iter().enumerate() {
          if !matched_to[ti] {
            let pulse = tl.changed.then_some(pulse_u);
            emit_value_lens(svg, tl, theme, op, pulse, text_mode);
          }
        }
        svg.push_str("    </g>\n");
      }
    }
  }
}

/// Emits animated inline and right-margin callouts (old callouts fade out quickly in `[0, 0.35]`,
/// new callouts pop in with a subtle upward settle in `[0.42, 1.0]`).
pub(crate) fn emit_animated_callouts(
  svg: &mut String,
  from_pane: Option<&PaneLayout>,
  to_pane: Option<&PaneLayout>,
  theme: &ResolvedTheme,
  progress: f32,
  text_mode: TextRenderMode,
) {
  let p = progress.clamp(0.0, 1.0);

  // Exiting callouts from previous step.
  if p < 0.36
    && let Some(fp) = from_pane
  {
    let exit_u = (p / 0.36).clamp(0.0, 1.0);
    let op = 1.0 - ease_in_out_cubic(exit_u);
    let dy = -5.0 * ease_in_out_cubic(exit_u);
    if op > 0.01 {
      let has_any = fp
        .rows
        .iter()
        .any(|r| matches!(r, PaneRow::InlineCallout(_)))
        || !fp.side_callouts.is_empty();
      if has_any {
        let _ = writeln!(
          svg,
          r##"    <g opacity="{op:.3}" transform="translate(0 {dy:.2})">"##
        );
        for row in &fp.rows {
          if let PaneRow::InlineCallout(ic) = row {
            emit_inline_callout(svg, ic, theme, text_mode);
          }
        }
        for sc in &fp.side_callouts {
          emit_side_callout(svg, sc, theme, text_mode);
        }
        svg.push_str("    </g>\n");
      }
    }
  }

  // Entering callouts for next step (subtle upward pop-in settle).
  if p > 0.42
    && let Some(tp) = to_pane
  {
    let enter_u = ((p - 0.42) / 0.58).clamp(0.0, 1.0);
    let op = ease_in_out_cubic(enter_u);
    let dy = 8.0 * (1.0 - ease_magic_move(enter_u));
    if op > 0.01 {
      let has_any = tp
        .rows
        .iter()
        .any(|r| matches!(r, PaneRow::InlineCallout(_)))
        || !tp.side_callouts.is_empty();
      if has_any {
        let _ = writeln!(
          svg,
          r##"    <g opacity="{op:.3}" transform="translate(0 {dy:.2})">"##
        );
        for row in &tp.rows {
          if let PaneRow::InlineCallout(ic) = row {
            emit_inline_callout(svg, ic, theme, text_mode);
          }
        }
        for sc in &tp.side_callouts {
          emit_side_callout(svg, sc, theme, text_mode);
        }
        svg.push_str("    </g>\n");
      }
    }
  }
}

// ---------------------------------------------------------------------------
// Typewriter Transition (`TransitionKind::Typewriter`)
// ---------------------------------------------------------------------------

/// Renders a UTF-8 safe character-by-character typewriter reveal frame for `step_index`
/// at `progress ∈ [0.0, 1.0]`, drawing a crisp blinking cursor at the live insertion point.
#[must_use]
pub fn render_typewriter_svg(
  storyboard: &Storyboard,
  step_index: usize,
  progress: f32,
  camera: CameraTransform,
  text_mode: TextRenderMode,
  target: SvgTarget,
) -> String {
  let p = progress.clamp(0.0, 1.0);
  if p >= 0.9999 {
    let base = storyboard
      .render_step_svg(step_index, text_mode, target)
      .unwrap_or_default();
    let transparent = storyboard.steps[step_index].layout.transparent;
    return apply_camera_to_svg(&base, camera, transparent);
  }

  let layout = &storyboard.steps[step_index].layout;
  let theme = &layout.theme;
  let w = storyboard.canvas_width;
  let h = storyboard.canvas_height;
  let card = layout.card_rect;
  let radius = 12.0f32;

  let effective_shadow = match (layout.theme_config.shadow, target) {
    (ShadowStyle::Blur, SvgTarget::Pdf) => ShadowStyle::Layered,
    (other, _) => other,
  };

  let mut svg = String::with_capacity(16 * 1024);
  let title = storyboard.step_title(step_index);
  let alt = storyboard.step_alt(step_index);

  let _ = write!(
    svg,
    r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.0}" height="{h:.0}" viewBox="0 0 {w:.1} {h:.1}" role="img" aria-label="{}">"##,
    escape_xml(&title)
  );
  svg.push('\n');
  let _ = writeln!(svg, "  <title>{}</title>", escape_xml(&title));
  let _ = writeln!(svg, "  <desc>{}</desc>", escape_xml(&alt));

  svg.push_str("  <defs>\n");
  let _ = writeln!(
    svg,
    r##"    <clipPath id="card-clip"><rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{radius:.1}" ry="{radius:.1}"/></clipPath>"##,
    card.x, card.y, card.w, card.h
  );
  emit_backdrop_defs(&mut svg, layout.backdrop.as_ref());
  if effective_shadow == ShadowStyle::Blur {
    let blur_op = if theme.is_light && layout.backdrop.is_none() {
      0.14
    } else {
      0.42
    };
    let _ = writeln!(
      svg,
      r##"    <filter id="card-shadow" x="-15%" y="-15%" width="130%" height="140%"><feDropShadow dx="0" dy="10" stdDeviation="12" flood-color="{}" flood-opacity="{blur_op:.2}"/></filter>"##,
      theme.shadow_color.to_hex()
    );
  }
  svg.push_str("  </defs>\n");

  emit_canvas_background(
    &mut svg,
    w,
    h,
    layout.transparent,
    layout.backdrop.as_ref(),
    theme,
  );

  let has_cam = !camera.is_identity();
  if has_cam {
    let _ = writeln!(
      svg,
      r##"  <g id="camera" transform="{}">"##,
      camera.to_svg_transform()
    );
  }

  if let Some(ref hdr) = layout.header
    && !hdr.embedded
  {
    svg.push_str("  <g id=\"header\">\n");
    for (ty, runs) in &hdr.title_lines {
      emit_text_runs(
        &mut svg,
        runs,
        hdr.title_x,
        *ty,
        1.0,
        true,
        text_mode,
        "    ",
      );
    }
    for (sy, runs) in &hdr.subtitle_lines {
      emit_text_runs(
        &mut svg,
        runs,
        hdr.title_x,
        *sy,
        1.0,
        true,
        text_mode,
        "    ",
      );
    }
    emit_header_badges(&mut svg, &hdr.badges, theme, 1.0, text_mode);
    if let Some(ref pb) = layout.progress_badge
      && !pb.in_card
    {
      emit_progress_badge(&mut svg, pb, theme, 1.0, text_mode);
    }
    svg.push_str("  </g>\n");
  } else if let Some(ref pb) = layout.progress_badge
    && !pb.in_card
  {
    emit_progress_badge(&mut svg, pb, theme, 1.0, text_mode);
  }

  if effective_shadow == ShadowStyle::Layered {
    emit_layered_shadow(&mut svg, card, radius, theme, layout.backdrop.is_some());
  }

  let filter_attr = if effective_shadow == ShadowStyle::Blur {
    r##" filter="url(#card-shadow)""##
  } else {
    ""
  };
  let _ = writeln!(
    svg,
    r##"  <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{radius:.1}" ry="{radius:.1}" fill="{}"{filter_attr}/>"##,
    card.x,
    card.y,
    card.w,
    card.h,
    theme.card_bg.to_hex()
  );

  svg.push_str("  <g clip-path=\"url(#card-clip)\">\n");
  let gutter_font_raw = layout.gutter_font_family(text_mode);
  let gutter_font = escape_xml(gutter_font_raw);
  emit_chrome(&mut svg, &layout.chrome, theme, gutter_font_raw, text_mode);

  if let Some(ref hdr) = layout.header
    && hdr.embedded
  {
    let r = hdr.rect;
    let header_bg = theme
      .chrome_bg
      .blend_over(theme.card_bg, if theme.is_light { 0.5 } else { 0.65 });
    let _ = writeln!(
      svg,
      r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}"/>"##,
      r.x,
      r.y,
      r.w,
      r.h,
      header_bg.to_hex()
    );
    let _ = writeln!(
      svg,
      r##"    <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{}" stroke-width="1" stroke-opacity="0.7"/>"##,
      r.x,
      r.bottom(),
      r.right(),
      r.bottom(),
      theme.border.to_hex()
    );
    for (ty, runs) in &hdr.title_lines {
      emit_text_runs(
        &mut svg,
        runs,
        hdr.title_x,
        *ty,
        1.0,
        true,
        text_mode,
        "    ",
      );
    }
    for (sy, runs) in &hdr.subtitle_lines {
      emit_text_runs(
        &mut svg,
        runs,
        hdr.title_x,
        *sy,
        1.0,
        true,
        text_mode,
        "    ",
      );
    }
    emit_header_badges(&mut svg, &hdr.badges, theme, 1.0, text_mode);
  }

  if let Some(ref pb) = layout.progress_badge
    && pb.in_card
  {
    emit_progress_badge(&mut svg, pb, theme, 1.0, text_mode);
  }

  // Reveal code characters progressively across the primary pane.
  if let Some(pane) = layout.panes.first() {
    let total_chars: usize = pane
      .rows
      .iter()
      .filter_map(|r| match r {
        PaneRow::Code(c) => Some(
          c.runs
            .iter()
            .map(|run| run.text.chars().count())
            .sum::<usize>(),
        ),
        _ => None,
      })
      .sum();

    // Finish typing at p = 0.90 so callouts and focus bands can settle cleanly in the last 10%.
    let type_u = (p / 0.90).clamp(0.0, 1.0);
    let visible_budget = ((total_chars as f32) * type_u).round() as usize;

    // Fade focus bands in as typing nears completion.
    if p > 0.72 {
      let band_u = ((p - 0.72) / 0.28).clamp(0.0, 1.0);
      let bands: Vec<FocusBandState> = pane
        .focus_groups
        .iter()
        .map(|fg| {
          let pal = theme.tone(fg.tone);
          FocusBandState {
            mode: fg.mode,
            rect: fg.rect,
            fill: pal.fill,
            fill_opacity: pal.fill_opacity,
            stroke: pal.stroke,
            opacity: ease_in_out_cubic(band_u),
          }
        })
        .collect();
      emit_animated_focus_bands(&mut svg, &bands);
    }

    let mut remaining = visible_budget;
    let mut cursor_pos: Option<(f32, f32, f32)> = None;
    let g_font_size = (pane.font_size * 0.85).clamp(10.0, pane.font_size);
    let g_color = theme.gutter_fg.to_hex();
    let num_right = pane.gutter_x + pane.gutter_width
      - if pane.code_x - (pane.gutter_x + pane.gutter_width) <= 8.0 {
        8.0
      } else {
        18.0
      };

    for row in &pane.rows {
      if let PaneRow::Code(c) = row {
        let row_chars: usize = c.runs.iter().map(|r| r.text.chars().count()).sum();
        if remaining == 0 && cursor_pos.is_some() {
          break;
        }
        if pane.show_line_numbers
          && !c.is_continuation
          && let Some(line_n) = c.display_line_no
        {
          let _ = writeln!(
            svg,
            r##"    <text x="{num_right:.1}" y="{:.1}" text-anchor="end" font-family="{gutter_font}" font-size="{g_font_size:.1}" fill="{g_color}">{line_n}</text>"##,
            c.baseline_y
          );
        }

        if remaining >= row_chars {
          emit_text_runs(
            &mut svg,
            &c.runs,
            pane.code_x,
            c.baseline_y,
            c.opacity,
            layout.theme_config.ligatures,
            text_mode,
            "    ",
          );
          remaining -= row_chars;
          if remaining == 0 {
            cursor_pos = Some((pane.code_x + c.measured_width + 2.0, c.y, c.height));
          }
        } else {
          let mut partial_runs = Vec::new();
          let mut cur_x = pane.code_x;
          for run in &c.runs {
            if remaining == 0 {
              break;
            }
            let r_chars = run.text.chars().count();
            if remaining >= r_chars {
              cur_x = pane.code_x + run.x + run.width;
              partial_runs.push(run.clone());
              remaining -= r_chars;
            } else {
              let cut_byte = run
                .text
                .char_indices()
                .nth(remaining)
                .map_or(run.text.len(), |(b, _)| b);
              let mut clipped = run.clone();
              let frac = (remaining as f32) / (r_chars.max(1) as f32);
              clipped.text = run.text[..cut_byte].to_string();
              clipped.width = run.width * frac;
              cur_x = pane.code_x + clipped.x + clipped.width;
              partial_runs.push(clipped);
              remaining = 0;
            }
          }
          emit_text_runs(
            &mut svg,
            &partial_runs,
            pane.code_x,
            c.baseline_y,
            c.opacity,
            layout.theme_config.ligatures,
            text_mode,
            "    ",
          );
          cursor_pos = Some((cur_x + 2.0, c.y, c.height));
        }
      }
    }

    // Crisp typing caret at live insertion point.
    if let Some((cx, cy, ch)) = cursor_pos {
      let caret_h = (ch * 0.78).max(14.0);
      let caret_y = cy + (ch - caret_h) * 0.5;
      let caret_color = theme.tone(Tone::Accent).stroke.to_hex();
      let _ = writeln!(
        svg,
        r##"    <rect id="typewriter-caret" x="{cx:.1}" y="{caret_y:.1}" width="2.8" height="{caret_h:.1}" rx="1.4" fill="{caret_color}"/>"##
      );
    }

    // Pop callouts, cursor, and value lenses in smoothly during the final 25% of typewriter.
    if p > 0.75 {
      let pop_u = ((p - 0.75) / 0.25).clamp(0.0, 1.0);
      let pop_p = 0.42 + pop_u * 0.58;
      if let Some(cursor_idx) = pane.cursor_line
        && let Some(PaneRow::Code(row)) = pane
          .rows
          .iter()
          .find(|r| matches!(r, PaneRow::Code(c) if c.source_line_idx == cursor_idx && !c.is_continuation))
      {
        emit_execution_cursor(
          &mut svg,
          pane.rect.x,
          pane.rect.w,
          row.y,
          row.height,
          row.focus_group_idx.is_some(),
          theme,
          ease_in_out_cubic(pop_u),
        );
      }
      emit_animated_value_lenses(&mut svg, None, Some(pane), theme, pop_p, text_mode);
      emit_animated_callouts(&mut svg, None, Some(pane), theme, pop_p, text_mode);
    }
  }

  // Slide visual dock in smoothly during the final 30%.
  if let Some(ref vis) = layout.visual
    && p > 0.70
  {
    let u = ((p - 0.70) / 0.30).clamp(0.0, 1.0);
    let op = ease_in_out_cubic(u);
    let slide_y = (1.0 - ease_magic_move(u)) * vis.rect.h.min(32.0);
    let _ = writeln!(svg, r##"    <g transform="translate(0 {slide_y:.2})">"##);
    crate::visual::emit_visual_panel(&mut svg, vis, theme, op, Some(u), text_mode);
    svg.push_str("    </g>\n");
  }

  // Slide terminal dock in smoothly during the final 30%.
  if let Some(ref term) = layout.terminal
    && p > 0.70
  {
    let u = ((p - 0.70) / 0.30).clamp(0.0, 1.0);
    let op = ease_in_out_cubic(u);
    let slide_y = (1.0 - ease_magic_move(u)) * term.rect.h.min(48.0);
    let _ = writeln!(
      svg,
      r##"    <g opacity="{op:.3}" transform="translate(0 {slide_y:.2})">"##
    );
    emit_terminal(
      &mut svg,
      term,
      theme,
      layout.theme_config.ligatures,
      text_mode,
    );
    svg.push_str("    </g>\n");
  }

  svg.push_str("  </g>\n");

  let _ = writeln!(
    svg,
    r##"  <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{radius:.1}" ry="{radius:.1}" fill="none" stroke="{}" stroke-width="1.2"/>"##,
    card.x,
    card.y,
    card.w,
    card.h,
    theme.border.to_hex()
  );

  if let Some(ref cap) = layout.caption {
    svg.push_str("  <g id=\"caption\">\n");
    emit_text_runs(
      &mut svg, &cap.runs, cap.x, cap.y, 1.0, true, text_mode, "    ",
    );
    svg.push_str("  </g>\n");
  }

  if let Some(ref wm) = layout.watermark {
    svg.push_str("  <g id=\"watermark\" opacity=\"0.88\">\n");
    emit_text_runs(&mut svg, &wm.runs, wm.x, wm.y, 1.0, true, text_mode, "    ");
    svg.push_str("  </g>\n");
  }

  if has_cam {
    svg.push_str("  </g>\n");
  }
  svg.push_str("</svg>\n");
  svg
}

// ---------------------------------------------------------------------------
// Crossfade Transition (`TransitionKind::Fade`)
// ---------------------------------------------------------------------------

/// Renders a clean crossfade frame between two steps by compositing both pre-rendered step
/// bodies with complementary opacities under a single interpolated vector camera transform.
#[must_use]
pub fn render_fade_svg(
  storyboard: &Storyboard,
  from_index: usize,
  to_index: usize,
  progress: f32,
  camera: CameraTransform,
  text_mode: TextRenderMode,
  target: SvgTarget,
) -> String {
  let p = progress.clamp(0.0, 1.0);
  let transparent = storyboard.steps[to_index].layout.transparent;
  if p <= 0.0001 {
    let base = storyboard
      .render_step_svg(from_index, text_mode, target)
      .unwrap_or_default();
    return apply_camera_to_svg(&base, camera, transparent);
  }
  if p >= 0.9999 {
    let base = storyboard
      .render_step_svg(to_index, text_mode, target)
      .unwrap_or_default();
    return apply_camera_to_svg(&base, camera, transparent);
  }

  let from_svg = storyboard
    .render_step_svg(from_index, text_mode, target)
    .unwrap_or_default();
  let to_svg = storyboard
    .render_step_svg(to_index, text_mode, target)
    .unwrap_or_default();

  let from_inner = extract_svg_body(&from_svg, "fade-from");
  let to_inner = extract_svg_body(&to_svg, "fade-to");
  let w = storyboard.canvas_width;
  let h = storyboard.canvas_height;
  let to_layout = &storyboard.steps[to_index].layout;
  let theme = &to_layout.theme;
  let fade_t = ease_in_out_cubic(p);
  let title = storyboard.step_title(to_index);
  let alt = storyboard.step_alt(to_index);

  let mut svg = String::with_capacity(from_svg.len() + to_svg.len() + 256);
  let _ = write!(
    svg,
    r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.0}" height="{h:.0}" viewBox="0 0 {w:.1} {h:.1}" role="img" aria-label="{}">"##,
    escape_xml(&title)
  );
  svg.push('\n');
  let _ = writeln!(svg, "  <title>{}</title>", escape_xml(&title));
  let _ = writeln!(svg, "  <desc>{}</desc>", escape_xml(&alt));

  if to_layout.backdrop.is_some() {
    svg.push_str("  <defs>\n");
    emit_backdrop_defs(&mut svg, to_layout.backdrop.as_ref());
    svg.push_str("  </defs>\n");
  }

  emit_canvas_background(
    &mut svg,
    w,
    h,
    transparent,
    to_layout.backdrop.as_ref(),
    theme,
  );

  let has_cam = !camera.is_identity();
  if has_cam {
    let _ = writeln!(
      svg,
      r##"  <g id="camera" transform="{}">"##,
      camera.to_svg_transform()
    );
  }

  let from_op = 1.0 - fade_t;
  if from_op > 0.01 {
    let _ = writeln!(svg, r##"  <g id="fade-out" opacity="{from_op:.3}">"##);
    svg.push_str(&from_inner);
    svg.push_str("  </g>\n");
  }
  if fade_t > 0.01 {
    let _ = writeln!(svg, r##"  <g id="fade-in" opacity="{fade_t:.3}">"##);
    svg.push_str(&to_inner);
    svg.push_str("  </g>\n");
  }

  if has_cam {
    svg.push_str("  </g>\n");
  }
  svg.push_str("</svg>\n");
  svg
}

/// Extracts inner SVG markup (stripping stationary canvas backdrop rects and rewriting
/// clip/filter/gradient IDs with `prefix` so two composited steps never collide).
pub(crate) fn extract_svg_body(svg: &str, prefix: &str) -> String {
  let start = svg.find("<defs>").unwrap_or(0);
  let end = svg.rfind("</svg>").unwrap_or(svg.len());
  if start >= end {
    return String::new();
  }
  let mut filtered = String::with_capacity(end - start);
  for line in svg[start..end].lines() {
    if line
      .trim_start()
      .starts_with(r#"<rect id="canvas-backdrop""#)
    {
      continue;
    }
    filtered.push_str(line);
    filtered.push('\n');
  }
  filtered
    .replace("id=\"card-clip\"", &format!("id=\"{prefix}-card-clip\""))
    .replace("url(#card-clip)", &format!("url(#{prefix}-card-clip)"))
    .replace(
      "id=\"card-shadow\"",
      &format!("id=\"{prefix}-card-shadow\""),
    )
    .replace("url(#card-shadow)", &format!("url(#{prefix}-card-shadow)"))
    .replace(
      "id=\"canvas-backdrop-grad\"",
      &format!("id=\"{prefix}-canvas-backdrop-grad\""),
    )
    .replace(
      "url(#canvas-backdrop-grad)",
      &format!("url(#{prefix}-canvas-backdrop-grad)"),
    )
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::animate::{CompiledStoryboard, build_storyboard};
  use crate::ir::{CanvasPreset, Document, TransitionKind};
  use crate::text::TextEngine;

  const FIXTURE_VIDEO: &str =
    include_str!("../../tests/fixtures/video-auth-refactor.codecard.json");

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn camera_focus_zoom_frames_16x9_and_9x16_without_clipping_and_interpolates_smoothly() {
    let mut engine = TextEngine::with_default_fonts();
    let doc_16x9 = Document::parse(FIXTURE_VIDEO).expect("parse 16:9 video");
    let sb_16x9 =
      build_storyboard(&doc_16x9, &mut engine, TextRenderMode::UsvgExact).expect("16:9 storyboard");
    let compiled = CompiledStoryboard::compile(sb_16x9);

    // Step 0 is Fit (identity), Step 1 is FocusZoom (zoom 1.12), Step 2 is Fit (identity).
    assert!(compiled.cameras[0].is_identity());
    assert!(
      compiled.cameras[1].scale > 1.05 && compiled.cameras[1].scale <= 1.121,
      "expected 16:9 focus-zoom > 1.05, got {:?}",
      compiled.cameras[1]
    );
    assert!(compiled.cameras[2].is_identity());

    // During Step 0 -> Step 1 transition (3500..4150ms), camera zooms in monotonically,
    // holds zoomed during Step 1 hold (5000ms), then eases back to 1.0 on Step 1 -> Step 2!
    let c_start = compiled.camera_at(3_500);
    let c_mid = compiled.camera_at(3_825);
    let c_hold = compiled.camera_at(5_000);
    let c_out = compiled.camera_at(7_225);
    let c_end = compiled.camera_at(8_500);
    assert!(c_start.scale < c_mid.scale && c_mid.scale < c_hold.scale);
    assert!((c_hold.scale - compiled.cameras[1].scale).abs() < 0.001);
    assert!(c_out.scale < c_hold.scale && c_out.scale > 1.0);
    assert!(c_end.is_identity());

    // Verify focused content box stays strictly inside the 16:9 viewport when zoomed
    // AND the zoomed card remains horizontally balanced instead of drifting far right.
    let focus_bounds = compute_focus_content_bounds(&compiled.storyboard.steps[1].layout);
    let (x0, y0) = compiled.cameras[1].map_point(focus_bounds.x, focus_bounds.y);
    let (x1, y1) = compiled.cameras[1].map_point(focus_bounds.right(), focus_bounds.bottom());
    assert!(x0 >= 20.0 && y0 >= 20.0, "clipped top-left: ({x0}, {y0})");
    assert!(
      x1 <= 1900.0 && y1 <= 1060.0,
      "clipped bottom-right: ({x1}, {y1})"
    );
    let card_left_mapped = compiled.cameras[1]
      .map_point(compiled.storyboard.steps[1].layout.card_rect.x, 0.0)
      .0;
    assert!(
      card_left_mapped <= 120.0,
      "zoomed card drifted too far right: left edge at {card_left_mapped}"
    );

    // Hold frame for Step 1 must include the vector `<g id="camera" transform="...">`.
    let hold_svg = compiled.render_svg_at(5_000, TextRenderMode::UsvgExact, SvgTarget::Raster);
    assert!(hold_svg.contains(r#"<g id="camera" transform="translate("#));

    // Also test 9:16 portrait vertical short video framing (1080x1920).
    let mut doc_9x16 = doc_16x9;
    doc_9x16.canvas.preset = CanvasPreset::Video9x16;
    let sb_9x16 =
      build_storyboard(&doc_9x16, &mut engine, TextRenderMode::UsvgExact).expect("9:16 storyboard");
    let cam_9x16 = compute_step_camera(
      &sb_9x16.steps[1],
      sb_9x16.canvas_width,
      sb_9x16.canvas_height,
    );
    assert!(
      cam_9x16.scale > 1.01,
      "expected portrait zoom > 1.01: {cam_9x16:?}"
    );
    let fb9 = compute_focus_content_bounds(&sb_9x16.steps[1].layout);
    let (px0, py0) = cam_9x16.map_point(fb9.x, fb9.y);
    let (px1, py1) = cam_9x16.map_point(fb9.right(), fb9.bottom());
    assert!(
      px0 >= 10.0 && px1 <= 1070.0,
      "portrait x clipped: {px0}..{px1}"
    );
    assert!(
      py0 >= 10.0 && py1 <= 1910.0,
      "portrait y clipped: {py0}..{py1}"
    );
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn spotlight_focus_band_glides_smoothly_and_morphs_tone_color() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse video fixture");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    let compiled = CompiledStoryboard::compile(sb);

    // Step 0 (danger, L2) -> Step 1 (success, L4): matched single band glides downward and
    // transitions fill/stroke color smoothly from danger to success.
    let bands_01 = &compiled.focus_bands[1];
    assert_eq!(bands_01.len(), 1);
    assert!(matches!(bands_01[0], FocusBandTrajectory::Matched { .. }));

    let theme = &compiled.storyboard.steps[1].layout.theme;
    let b0 = evaluate_focus_bands(bands_01, theme, 0.0);
    let b_mid = evaluate_focus_bands(bands_01, theme, 0.5);
    let b1 = evaluate_focus_bands(bands_01, theme, 1.0);
    assert!(
      b0[0].rect.y < b_mid[0].rect.y && b_mid[0].rect.y < b1[0].rect.y,
      "spotlight band y must glide monotonically downward: {} -> {} -> {}",
      b0[0].rect.y,
      b_mid[0].rect.y,
      b1[0].rect.y
    );
    assert_ne!(b0[0].stroke, b_mid[0].stroke);
    assert_ne!(b_mid[0].stroke, b1[0].stroke);

    // Step 1 (badge ②) -> Step 2 (badge ① + badge ②): badge ② matches while badge ① enters!
    let bands_12 = &compiled.focus_bands[2];
    assert_eq!(bands_12.len(), 2);
    assert!(
      bands_12
        .iter()
        .any(|b| matches!(b, FocusBandTrajectory::Matched { .. }))
    );
    assert!(
      bands_12
        .iter()
        .any(|b| matches!(b, FocusBandTrajectory::Entering { .. }))
    );
  }

  #[cfg(all(feature = "bundled-fonts", feature = "export-raster"))]
  #[test]
  fn typewriter_and_fade_transitions_handle_utf8_cjk_and_rasterize_cleanly() {
    let yaml = r#"version: "0.1"
meta:
  slug: "typewriter-fade-demo"
  title: "打字机与交叉淡入动效验证"
canvas:
  preset: "video-16x9"
  transparent: true
card:
  kind: "sequence"
  filename: "src/demo.rs"
  language: "rust"
  steps:
    - id: "type_intro"
      duration_ms: 2000
      transition: "typewriter"
      transition_ms: 1000
      code: |
        // 中文注释测试安全边界
        fn greet(name: &str) {
          println!("你好, {name}!");
        }
      focus:
        items:
          - target: { match: "println!" }
            tone: "accent"
            label: "格式化输出"
    - id: "fade_next"
      duration_ms: 2000
      transition: "fade"
      transition_ms: 600
      code: |
        fn greet(name: &str) -> String {
          format!("你好, {name}!")
        }
      terminal:
        command: "cargo test"
        output: "✓ ok"
        exit_code: 0
"#;

    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(yaml).expect("parse typewriter+fade doc");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    assert_eq!(sb.steps[0].transition, TransitionKind::Typewriter);
    assert_eq!(sb.steps[0].transition_ms, 1000);
    let compiled = CompiledStoryboard::compile(sb);

    // Early typewriter frame has partial text + blinking caret, never truncates UTF-8 invalidly.
    let tw_early = compiled.render_svg_at(250, TextRenderMode::UsvgExact, SvgTarget::Raster);
    let tw_mid = compiled.render_svg_at(600, TextRenderMode::UsvgExact, SvgTarget::Raster);
    let tw_done = compiled.render_svg_at(1_500, TextRenderMode::UsvgExact, SvgTarget::Raster);
    assert!(tw_early.contains("typewriter-caret"));
    assert!(tw_mid.contains("typewriter-caret"));
    assert!(!tw_done.contains("typewriter-caret"));
    assert!(tw_mid.len() > tw_early.len());

    // Fade transition embeds unique non-colliding clipPath IDs and rasterizes cleanly.
    let fade_mid = compiled.render_svg_at(2_300, TextRenderMode::UsvgExact, SvgTarget::Raster);
    assert!(fade_mid.contains("fade-from-card-clip"));
    assert!(fade_mid.contains("fade-to-card-clip"));

    let fontdb = engine.usvg_fontdb();
    for svg in [&tw_early, &tw_mid, &tw_done, &fade_mid] {
      let pix = crate::render::export::render_svg_to_pixmap_with_fontdb(svg, fontdb.clone(), 0.5)
        .expect("rasterize transition svg");
      assert_eq!(pix.width, 960);
      assert_eq!(pix.height, 540);
    }
  }

  #[cfg(all(feature = "bundled-fonts", feature = "export-pdf"))]
  #[test]
  fn algorithm_trace_golden_fixture_passes_strict_lint_and_pulses_changed_values() {
    const FIXTURE_ALGO: &str =
      include_str!("../../tests/fixtures/algorithm-sliding-window.codecard.yaml");
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::from_yaml(FIXTURE_ALGO).expect("parse algorithm trace fixture");
    let report = crate::lint::validate_document(&doc, &mut engine);
    assert!(
      report.is_strict_ok(),
      "algorithm trace golden fixture must pass strict lint: {:?}",
      report.diagnostics
    );

    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    assert_eq!(sb.len(), 4);
    let compiled = CompiledStoryboard::compile(sb);

    // Mid-transition from step 0 -> step 1 (start=2600, trans=650 -> t=2960 is ~55% progress).
    let mid_svg = compiled.render_svg_at(2_960, TextRenderMode::BrowserClean, SvgTarget::Web);
    assert!(mid_svg.contains(r#"class="value-lens""#));
    assert!(
      mid_svg.contains(r#"class="value-lens-pulse""#),
      "expected changed: true value lens to emit pulse ring during Magic Move transition"
    );
    assert!(!mid_svg.contains("<foreignObject"));

    // Multi-page PDF must stay strictly 0-raster pure vector.
    let pdf = crate::render::render_document_all_steps_pdf(&doc, &mut engine).expect("pdf");
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(!String::from_utf8_lossy(&pdf).contains("/Subtype /Image"));
  }
}
