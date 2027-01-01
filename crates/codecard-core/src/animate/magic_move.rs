//! Pure-Rust token-level Myers/LCS diff and Magic Move trajectory interpolation.
//!
//! Computes deterministic two-stage (line-level + intraline token-level + bounded
//! cross-line identifier fallback) token matching between consecutive [`CardLayout`]
//! steps, smooth cubic-bezier easing, color/opacity interpolation, and window frame
//! morphing for zero-`<foreignObject>` SVG animation frames.

use std::fmt::Write as _;

use crate::highlight::FontStyle;
use crate::ir::{ChromeStyle, ShadowStyle, Tone, TransitionKind};
use crate::layout::{CardLayout, CodeRowLayout, PaneLayout, PaneRow, Rect};
use crate::render::{
  SvgTarget, emit_backdrop_defs, emit_canvas_background, emit_chrome, emit_chrome_tabs,
  emit_execution_cursor, emit_header_badges, emit_layered_shadow, emit_progress_badge,
  emit_terminal, emit_text_runs, escape_xml, lerp_color,
};
use crate::text::{ShapedRun, TextRenderMode};
use crate::theme::Color;

use super::effects::{
  CameraTransform, FocusBandTrajectory, apply_camera_to_svg, build_focus_band_trajectories,
  compute_step_camera, emit_animated_callouts, emit_animated_focus_bands,
  emit_animated_value_lenses, evaluate_focus_bands, render_fade_svg, render_typewriter_svg,
};
use super::storyboard::Storyboard;
use super::subtitles::{PreparedSubtitle, inject_subtitle_into_svg};

/// Positioned, styled lexical token extracted from a [`CodeRowLayout`].
#[derive(Debug, Clone, PartialEq)]
pub struct TokenPose {
  pub text: String,
  pub x: f32,
  pub baseline_y: f32,
  pub width: f32,
  pub font_family: String,
  pub font_size: f32,
  pub color: Color,
  pub style: FontStyle,
  pub opacity: f32,
  pub row_index: usize,
}

/// Interpolatable animation trajectory for a single code token across a step transition.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenTrajectory {
  /// Token persists across steps and glides smoothly from `from` to `to`.
  Matched { from: TokenPose, to: TokenPose },
  /// Token disappears during the first 40% of the transition with a subtle downward drift.
  Removed { from: TokenPose },
  /// Token appears during the final 60% of the transition with a subtle upward settle.
  Inserted { to: TokenPose },
}

/// Interpolatable trajectory for a gutter line number label.
#[derive(Debug, Clone, PartialEq)]
pub enum LineNumberTrajectory {
  Matched {
    from_label: String,
    to_label: String,
    from_y: f32,
    to_y: f32,
    from_opacity: f32,
    to_opacity: f32,
  },
  Removed {
    label: String,
    y: f32,
    opacity: f32,
  },
  Inserted {
    label: String,
    y: f32,
    opacity: f32,
  },
}

/// Summary statistics for a computed [`MagicMovePlan`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MagicMoveStats {
  pub matched_tokens: usize,
  pub removed_tokens: usize,
  pub inserted_tokens: usize,
  pub matched_rows: usize,
}

/// Precomputed token, line-number, and window-frame transition plan between two steps.
#[derive(Debug, Clone, PartialEq)]
pub struct MagicMovePlan {
  pub from_step_index: usize,
  pub to_step_index: usize,
  pub from_card_rect: Rect,
  pub to_card_rect: Rect,
  pub show_line_numbers: bool,
  pub gutter_num_right: f32,
  pub gutter_font_size: f32,
  pub tokens: Vec<TokenTrajectory>,
  pub line_numbers: Vec<LineNumberTrajectory>,
  pub stats: MagicMoveStats,
}

/// Evaluated visual state of one token at a concrete normalized progress `t ∈ [0.0, 1.0]`.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedToken {
  pub text: String,
  pub x: f32,
  pub baseline_y: f32,
  pub width: f32,
  pub font_family: String,
  pub font_size: f32,
  pub color: Color,
  pub style: FontStyle,
  pub opacity: f32,
}

/// Evaluated gutter line number at a concrete normalized progress `t ∈ [0.0, 1.0]`.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedLineNumber {
  pub label: String,
  pub baseline_y: f32,
  pub opacity: f32,
}

/// Complete deterministic snapshot of a Magic Move transition evaluated at `progress ∈ [0.0, 1.0]`.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedMagicMove {
  pub progress: f32,
  pub eased_move: f32,
  pub card_rect: Rect,
  pub tokens: Vec<EvaluatedToken>,
  pub line_numbers: Vec<EvaluatedLineNumber>,
}

/// Linear interpolation clamped to `t ∈ [0.0, 1.0]`.
#[must_use]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
  let u = t.clamp(0.0, 1.0);
  a + (b - a) * u
}

/// Interpolates all four components of two [`Rect`]s.
#[must_use]
pub fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
  Rect::new(
    lerp(a.x, b.x, t),
    lerp(a.y, b.y, t),
    lerp(a.w, b.w, t),
    lerp(a.h, b.h, t),
  )
}

/// Smooth cubic ease-in-out curve for opacity and crossfade envelopes.
#[must_use]
pub fn ease_in_out_cubic(t: f32) -> f32 {
  let x = t.clamp(0.0, 1.0);
  if x < 0.5 {
    4.0 * x * x * x
  } else {
    1.0 - (-2.0 * x + 2.0).powi(3) * 0.5
  }
}

/// Evaluates a standard CSS `cubic-bezier(x1, y1, x2, y2)` easing curve at `x ∈ [0.0, 1.0]`.
#[must_use]
pub fn cubic_bezier(x: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
  let target_x = x.clamp(0.0, 1.0);
  if target_x <= 0.0 {
    return 0.0;
  }
  if target_x >= 1.0 {
    return 1.0;
  }
  let sample = |t: f32, p1: f32, p2: f32| -> f32 {
    let mt = 1.0 - t;
    3.0 * mt * mt * t * p1 + 3.0 * mt * t * t * p2 + t * t * t
  };
  let mut lo = 0.0f32;
  let mut hi = 1.0f32;
  let mut mid = target_x;
  for _ in 0..16 {
    mid = 0.5 * (lo + hi);
    let sx = sample(mid, x1, x2);
    if (sx - target_x).abs() < 1e-5 {
      break;
    }
    if sx < target_x {
      lo = mid;
    } else {
      hi = mid;
    }
  }
  sample(mid, y1, y2)
}

/// Keynote / Apple-style Magic Move deceleration curve: `cubic-bezier(0.22, 1.0, 0.36, 1.0)`.
#[must_use]
pub fn ease_magic_move(t: f32) -> f32 {
  cubic_bezier(t, 0.22, 1.0, 0.36, 1.0)
}

/// Builds a deterministic [`MagicMovePlan`] matching tokens, rows, line numbers, and window
/// geometry between two consecutive [`CardLayout`] keyframes.
#[must_use]
pub fn build_magic_move_plan(
  from_step_index: usize,
  to_step_index: usize,
  from_layout: &CardLayout,
  to_layout: &CardLayout,
) -> MagicMovePlan {
  let from_pane = from_layout.panes.first();
  let to_pane = to_layout.panes.first();

  let (show_line_numbers, gutter_num_right, gutter_font_size) = to_pane
    .or(from_pane)
    .map_or((false, 0.0, 14.0), pane_gutter_geometry);

  let (Some(fp), Some(tp)) = (from_pane, to_pane) else {
    return MagicMovePlan {
      from_step_index,
      to_step_index,
      from_card_rect: from_layout.card_rect,
      to_card_rect: to_layout.card_rect,
      show_line_numbers,
      gutter_num_right,
      gutter_font_size,
      tokens: Vec::new(),
      line_numbers: Vec::new(),
      stats: MagicMoveStats::default(),
    };
  };

  let from_rows = extract_tokenized_rows(fp);
  let to_rows = extract_tokenized_rows(tp);

  // Stage A: Two-tier row alignment (exact normalized line LCS + local hunk similarity pairing).
  let row_pairs = match_rows(&from_rows, &to_rows);

  let mut matched_from_rows = vec![false; from_rows.len()];
  let mut matched_to_rows = vec![false; to_rows.len()];
  for &(fi, ti) in &row_pairs {
    matched_from_rows[fi] = true;
    matched_to_rows[ti] = true;
  }

  let mut tokens = Vec::new();
  let mut unmatched_from_tokens: Vec<TokenPose> = Vec::new();
  let mut unmatched_to_tokens: Vec<TokenPose> = Vec::new();

  // Stage B1: Within each paired row, run optimal token-level LCS so matching identifiers glide
  // smoothly horizontally while edits fade cleanly in place.
  for &(fi, ti) in &row_pairs {
    let f_toks = &from_rows[fi].tokens;
    let t_toks = &to_rows[ti].tokens;
    let pairs = lcs_match_tokens(f_toks, t_toks);

    let mut f_used = vec![false; f_toks.len()];
    let mut t_used = vec![false; t_toks.len()];
    for (a, b) in pairs {
      f_used[a] = true;
      t_used[b] = true;
      tokens.push(TokenTrajectory::Matched {
        from: f_toks[a].clone(),
        to: t_toks[b].clone(),
      });
    }
    for (idx, tok) in f_toks.iter().enumerate() {
      if !f_used[idx] {
        unmatched_from_tokens.push(tok.clone());
      }
    }
    for (idx, tok) in t_toks.iter().enumerate() {
      if !t_used[idx] {
        unmatched_to_tokens.push(tok.clone());
      }
    }
  }

  // Collect tokens from wholly removed / wholly inserted rows for bounded cross-line matching.
  for (fi, row) in from_rows.iter().enumerate() {
    if !matched_from_rows[fi] {
      unmatched_from_tokens.extend(row.tokens.iter().cloned());
    }
  }
  for (ti, row) in to_rows.iter().enumerate() {
    if !matched_to_rows[ti] {
      unmatched_to_tokens.extend(row.tokens.iter().cloned());
    }
  }

  // Stage B2: Bounded cross-line identifier LCS (skips noisy single-char punctuation so
  // unrelated parentheses/braces never fly wildly across the screen).
  let eligible_from: Vec<usize> = unmatched_from_tokens
    .iter()
    .enumerate()
    .filter_map(|(i, tok)| is_cross_line_matchable(&tok.text).then_some(i))
    .collect();
  let eligible_to: Vec<usize> = unmatched_to_tokens
    .iter()
    .enumerate()
    .filter_map(|(i, tok)| is_cross_line_matchable(&tok.text).then_some(i))
    .collect();

  let sub_from: Vec<TokenPose> = eligible_from
    .iter()
    .map(|&i| unmatched_from_tokens[i].clone())
    .collect();
  let sub_to: Vec<TokenPose> = eligible_to
    .iter()
    .map(|&i| unmatched_to_tokens[i].clone())
    .collect();

  let cross_pairs = lcs_match_tokens(&sub_from, &sub_to);
  let mut from_consumed = vec![false; unmatched_from_tokens.len()];
  let mut to_consumed = vec![false; unmatched_to_tokens.len()];

  for (sa, sb) in cross_pairs {
    let orig_a = eligible_from[sa];
    let orig_b = eligible_to[sb];
    from_consumed[orig_a] = true;
    to_consumed[orig_b] = true;
    tokens.push(TokenTrajectory::Matched {
      from: unmatched_from_tokens[orig_a].clone(),
      to: unmatched_to_tokens[orig_b].clone(),
    });
  }

  for (i, tok) in unmatched_from_tokens.into_iter().enumerate() {
    if !from_consumed[i] {
      tokens.push(TokenTrajectory::Removed { from: tok });
    }
  }
  for (i, tok) in unmatched_to_tokens.into_iter().enumerate() {
    if !to_consumed[i] {
      tokens.push(TokenTrajectory::Inserted { to: tok });
    }
  }

  // Build smooth line-number trajectories aligned with row matches.
  let mut line_numbers = Vec::new();
  for &(fi, ti) in &row_pairs {
    let fr = &from_rows[fi];
    let tr = &to_rows[ti];
    match (fr.line_no, tr.line_no) {
      (Some(a), Some(b)) => line_numbers.push(LineNumberTrajectory::Matched {
        from_label: a.to_string(),
        to_label: b.to_string(),
        from_y: fr.baseline_y,
        to_y: tr.baseline_y,
        from_opacity: fr.opacity,
        to_opacity: tr.opacity,
      }),
      (Some(a), None) => line_numbers.push(LineNumberTrajectory::Removed {
        label: a.to_string(),
        y: fr.baseline_y,
        opacity: fr.opacity,
      }),
      (None, Some(b)) => line_numbers.push(LineNumberTrajectory::Inserted {
        label: b.to_string(),
        y: tr.baseline_y,
        opacity: tr.opacity,
      }),
      (None, None) => {}
    }
  }
  for (fi, row) in from_rows.iter().enumerate() {
    if !matched_from_rows[fi]
      && let Some(num) = row.line_no
    {
      line_numbers.push(LineNumberTrajectory::Removed {
        label: num.to_string(),
        y: row.baseline_y,
        opacity: row.opacity,
      });
    }
  }
  for (ti, row) in to_rows.iter().enumerate() {
    if !matched_to_rows[ti]
      && let Some(num) = row.line_no
    {
      line_numbers.push(LineNumberTrajectory::Inserted {
        label: num.to_string(),
        y: row.baseline_y,
        opacity: row.opacity,
      });
    }
  }

  let mut stats = MagicMoveStats {
    matched_rows: row_pairs.len(),
    ..MagicMoveStats::default()
  };
  for traj in &tokens {
    match traj {
      TokenTrajectory::Matched { .. } => stats.matched_tokens += 1,
      TokenTrajectory::Removed { .. } => stats.removed_tokens += 1,
      TokenTrajectory::Inserted { .. } => stats.inserted_tokens += 1,
    }
  }

  MagicMovePlan {
    from_step_index,
    to_step_index,
    from_card_rect: from_layout.card_rect,
    to_card_rect: to_layout.card_rect,
    show_line_numbers,
    gutter_num_right,
    gutter_font_size,
    tokens,
    line_numbers,
    stats,
  }
}

impl MagicMovePlan {
  /// Deterministically evaluates token positions, colors, opacities, line numbers, and
  /// morphed window frame at normalized `progress ∈ [0.0, 1.0]`.
  #[must_use]
  pub fn evaluate(&self, progress: f32) -> EvaluatedMagicMove {
    let p = progress.clamp(0.0, 1.0);
    let move_t = ease_magic_move(p);
    let fade_t = ease_in_out_cubic(p);

    // Removed tokens exit in the first 40%; inserted tokens settle in the final 60%.
    let exit_alpha = if p >= 0.40 {
      0.0
    } else {
      1.0 - ease_in_out_cubic(p / 0.40)
    };
    let exit_drift_y = 4.0 * ease_in_out_cubic((p / 0.40).min(1.0));

    let enter_progress = ((p - 0.28) / 0.70).clamp(0.0, 1.0);
    let enter_alpha = enter_progress * enter_progress * (3.0 - 2.0 * enter_progress);
    let enter_drift_y = 4.0 * (1.0 - ease_magic_move(enter_progress));

    let mut evaluated_tokens = Vec::with_capacity(self.tokens.len());
    for traj in &self.tokens {
      match traj {
        TokenTrajectory::Matched { from, to } => {
          let opacity = lerp(from.opacity, to.opacity, fade_t);
          if opacity > 0.005 {
            evaluated_tokens.push(EvaluatedToken {
              text: to.text.clone(),
              x: lerp(from.x, to.x, move_t),
              baseline_y: lerp(from.baseline_y, to.baseline_y, move_t),
              width: lerp(from.width, to.width, move_t),
              font_family: if p < 0.5 {
                from.font_family.clone()
              } else {
                to.font_family.clone()
              },
              font_size: lerp(from.font_size, to.font_size, move_t),
              color: lerp_color(from.color, to.color, fade_t),
              style: if p < 0.5 { from.style } else { to.style },
              opacity,
            });
          }
        }
        TokenTrajectory::Removed { from } => {
          let opacity = from.opacity * exit_alpha;
          if opacity > 0.005 {
            evaluated_tokens.push(EvaluatedToken {
              text: from.text.clone(),
              x: from.x,
              baseline_y: from.baseline_y + exit_drift_y,
              width: from.width,
              font_family: from.font_family.clone(),
              font_size: from.font_size,
              color: from.color,
              style: from.style,
              opacity,
            });
          }
        }
        TokenTrajectory::Inserted { to } => {
          let opacity = to.opacity * enter_alpha;
          if opacity > 0.005 {
            evaluated_tokens.push(EvaluatedToken {
              text: to.text.clone(),
              x: to.x,
              baseline_y: to.baseline_y + enter_drift_y,
              width: to.width,
              font_family: to.font_family.clone(),
              font_size: to.font_size,
              color: to.color,
              style: to.style,
              opacity,
            });
          }
        }
      }
    }

    let mut evaluated_lines = Vec::with_capacity(self.line_numbers.len());
    for ln in &self.line_numbers {
      match ln {
        LineNumberTrajectory::Matched {
          from_label,
          to_label,
          from_y,
          to_y,
          from_opacity,
          to_opacity,
        } => {
          let opacity = lerp(*from_opacity, *to_opacity, fade_t);
          if opacity > 0.005 {
            evaluated_lines.push(EvaluatedLineNumber {
              label: if p < 0.5 {
                from_label.clone()
              } else {
                to_label.clone()
              },
              baseline_y: lerp(*from_y, *to_y, move_t),
              opacity,
            });
          }
        }
        LineNumberTrajectory::Removed { label, y, opacity } => {
          let alpha = *opacity * exit_alpha;
          if alpha > 0.005 {
            evaluated_lines.push(EvaluatedLineNumber {
              label: label.clone(),
              baseline_y: *y + exit_drift_y,
              opacity: alpha,
            });
          }
        }
        LineNumberTrajectory::Inserted { label, y, opacity } => {
          let alpha = *opacity * enter_alpha;
          if alpha > 0.005 {
            evaluated_lines.push(EvaluatedLineNumber {
              label: label.clone(),
              baseline_y: *y + enter_drift_y,
              opacity: alpha,
            });
          }
        }
      }
    }

    EvaluatedMagicMove {
      progress: p,
      eased_move: move_t,
      card_rect: lerp_rect(self.from_card_rect, self.to_card_rect, move_t),
      tokens: evaluated_tokens,
      line_numbers: evaluated_lines,
    }
  }
}

/// Renders a single Magic Move transition frame SVG at `progress ∈ [0.0, 1.0]` using an
/// identity camera and auto-computed focus band trajectories.
#[must_use]
pub fn render_magic_move_svg(
  storyboard: &Storyboard,
  plan: &MagicMovePlan,
  progress: f32,
  text_mode: TextRenderMode,
  target: SvgTarget,
) -> String {
  let from_pane = storyboard.steps[plan.from_step_index].layout.panes.first();
  let to_pane = storyboard.steps[plan.to_step_index].layout.panes.first();
  let focus_bands = build_focus_band_trajectories(from_pane, to_pane);
  render_magic_move_svg_with_effects(
    storyboard,
    plan,
    &focus_bands,
    progress,
    CameraTransform::identity(),
    text_mode,
    target,
  )
}

/// Renders a single Magic Move transition frame SVG with precomputed spotlight gliding bands,
/// callout pop-in animations, terminal slide-in, and vector camera framing.
#[must_use]
pub fn render_magic_move_svg_with_effects(
  storyboard: &Storyboard,
  plan: &MagicMovePlan,
  focus_bands: &[FocusBandTrajectory],
  progress: f32,
  camera: CameraTransform,
  text_mode: TextRenderMode,
  target: SvgTarget,
) -> String {
  let p = progress.clamp(0.0, 1.0);
  if p <= 0.0001 {
    let base = storyboard
      .render_step_svg(plan.from_step_index, text_mode, target)
      .unwrap_or_default();
    let transparent = storyboard.steps[plan.from_step_index].layout.transparent;
    return apply_camera_to_svg(&base, camera, transparent);
  }
  if p >= 0.9999 {
    let base = storyboard
      .render_step_svg(plan.to_step_index, text_mode, target)
      .unwrap_or_default();
    let transparent = storyboard.steps[plan.to_step_index].layout.transparent;
    return apply_camera_to_svg(&base, camera, transparent);
  }

  let from_layout = &storyboard.steps[plan.from_step_index].layout;
  let to_layout = &storyboard.steps[plan.to_step_index].layout;
  let eval = plan.evaluate(p);
  let theme = &to_layout.theme;
  let w = storyboard.canvas_width;
  let h = storyboard.canvas_height;
  let card = eval.card_rect;
  let radius = 12.0f32;
  let fade_t = ease_in_out_cubic(p);

  let effective_shadow = match (to_layout.theme_config.shadow, target) {
    (ShadowStyle::Blur, SvgTarget::Pdf) => ShadowStyle::Layered,
    (other, _) => other,
  };

  let mut svg = String::with_capacity(16 * 1024);
  let title = storyboard.step_title(plan.to_step_index);
  let alt = storyboard.step_alt(plan.to_step_index);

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
  emit_backdrop_defs(&mut svg, to_layout.backdrop.as_ref());
  if effective_shadow == ShadowStyle::Blur {
    let blur_op = if theme.is_light && to_layout.backdrop.is_none() {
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
    to_layout.transparent,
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

  // Outer header when canvas is opaque.
  if let Some(ref hdr) = to_layout.header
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
    emit_crossfaded_subtitle(&mut svg, from_layout, to_layout, fade_t, text_mode);
    emit_header_badges(&mut svg, &hdr.badges, theme, 1.0, text_mode);
    emit_crossfaded_progress_badge(&mut svg, from_layout, to_layout, false, fade_t, text_mode);
    svg.push_str("  </g>\n");
  } else {
    emit_crossfaded_progress_badge(&mut svg, from_layout, to_layout, false, fade_t, text_mode);
  }

  if effective_shadow == ShadowStyle::Layered {
    emit_layered_shadow(&mut svg, card, radius, theme, to_layout.backdrop.is_some());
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

  // Clipped inner card frame.
  svg.push_str("  <g clip-path=\"url(#card-clip)\">\n");
  let gutter_font_raw = to_layout.gutter_font_family(text_mode);
  let gutter_font = escape_xml(gutter_font_raw);
  emit_transition_chrome(
    &mut svg,
    &from_layout.chrome,
    &to_layout.chrome,
    theme,
    gutter_font_raw,
    eval.eased_move,
    text_mode,
  );

  // Embedded title banner (crossfade step subtitle smoothly).
  if let Some(ref hdr) = to_layout.header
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
    emit_crossfaded_subtitle(&mut svg, from_layout, to_layout, fade_t, text_mode);
    emit_header_badges(&mut svg, &hdr.badges, theme, 1.0, text_mode);
  }

  emit_crossfaded_progress_badge(&mut svg, from_layout, to_layout, true, fade_t, text_mode);

  // Smoothly crossfaded diff row tints behind focus bands & tokens.
  emit_transition_diff_tints(&mut svg, from_layout, to_layout, fade_t);

  // Smoothly gliding spotlight / box / popout focus bands behind code tokens.
  let band_states = evaluate_focus_bands(focus_bands, theme, p);
  emit_animated_focus_bands(&mut svg, &band_states);

  // Smoothly gliding debugger-style `▶` execution cursor (`cursor`).
  emit_animated_execution_cursor(
    &mut svg,
    from_layout.panes.first(),
    to_layout.panes.first(),
    theme,
    p,
  );

  // Smoothly crossfade line numbers.
  if plan.show_line_numbers {
    let g_color = theme.gutter_fg.to_hex();
    let g_sz = plan.gutter_font_size;
    let gx = plan.gutter_num_right;
    for ln in &eval.line_numbers {
      let _ = writeln!(
        svg,
        r##"    <text x="{gx:.1}" y="{:.1}" text-anchor="end" font-family="{gutter_font}" font-size="{g_sz:.1}" fill="{g_color}" fill-opacity="{:.3}">{}</text>"##,
        ln.baseline_y,
        ln.opacity,
        escape_xml(&ln.label)
      );
    }
  }

  // Emit smoothly gliding / fading tokens.
  svg.push_str("    <g id=\"magic-move-tokens\">\n");
  for tok in &eval.tokens {
    let weight_attr = if tok.style.bold {
      r##" font-weight="700""##
    } else {
      ""
    };
    let style_attr = if tok.style.italic {
      r##" font-style="italic""##
    } else {
      ""
    };
    let deco_attr = if tok.style.underline {
      r##" text-decoration="underline""##
    } else {
      ""
    };
    let _ = writeln!(
      svg,
      r##"      <text x="{:.2}" y="{:.2}" font-family="{}" font-size="{:.2}" fill="{}" fill-opacity="{:.3}" xml:space="preserve"{weight_attr}{style_attr}{deco_attr}>{}</text>"##,
      tok.x,
      tok.baseline_y,
      escape_xml(&tok.font_family),
      tok.font_size,
      tok.color.to_hex(),
      tok.opacity,
      escape_xml(&tok.text)
    );
  }
  svg.push_str("    </g>\n");

  // Animated execution-trace value lenses (`values`) with `changed: true` pulse highlight.
  emit_animated_value_lenses(
    &mut svg,
    from_layout.panes.first(),
    to_layout.panes.first(),
    theme,
    p,
    text_mode,
  );

  // Animated inline & side callout pop-in / fade-out.
  emit_animated_callouts(
    &mut svg,
    from_layout.panes.first(),
    to_layout.panes.first(),
    theme,
    p,
    text_mode,
  );

  // Animated declarative algorithm data-structure visual dock (gliding pointers, ranges, pulses).
  crate::visual::emit_animated_visual_panel(
    &mut svg,
    from_layout.visual.as_ref(),
    to_layout.visual.as_ref(),
    theme,
    p,
    text_mode,
  );

  // Optional terminal dock fade/slide transition.
  emit_transition_terminal(
    &mut svg,
    from_layout,
    to_layout,
    fade_t,
    eval.eased_move,
    text_mode,
  );

  svg.push_str("  </g>\n");

  // Crisp outer 1px card border.
  let _ = writeln!(
    svg,
    r##"  <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{radius:.1}" ry="{radius:.1}" fill="none" stroke="{}" stroke-width="1.2"/>"##,
    card.x,
    card.y,
    card.w,
    card.h,
    theme.border.to_hex()
  );

  if let Some(ref cap) = to_layout.caption {
    svg.push_str("  <g id=\"caption\">\n");
    emit_text_runs(
      &mut svg, &cap.runs, cap.x, cap.y, 1.0, true, text_mode, "    ",
    );
    svg.push_str("  </g>\n");
  }

  if let Some(ref wm) = to_layout.watermark {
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

fn emit_transition_diff_tints(
  svg: &mut String,
  from_layout: &CardLayout,
  to_layout: &CardLayout,
  fade_t: f32,
) {
  use crate::diff::DiffLineKind;
  let emit_pane_diffs = |svg: &mut String, layout: &CardLayout, op: f32| {
    if op <= 0.01 {
      return;
    }
    let Some(pane) = layout.panes.first() else {
      return;
    };
    let theme = &layout.theme;
    for row in &pane.rows {
      if let PaneRow::Code(c) = row
        && let Some(dk) = c.diff_kind
      {
        let bg = match dk {
          DiffLineKind::Added => theme.diff_added_bg,
          DiffLineKind::Removed => theme.diff_removed_bg,
          DiffLineKind::Modified => theme.diff_modified_bg,
          DiffLineKind::Context => continue,
        };
        let _ = writeln!(
          svg,
          r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}" fill-opacity="{op:.3}"/>"##,
          pane.rect.x,
          c.y,
          pane.rect.w,
          c.height,
          bg.to_hex()
        );
      }
    }
  };
  emit_pane_diffs(svg, from_layout, 1.0 - fade_t);
  emit_pane_diffs(svg, to_layout, fade_t);
}

/// Precompiled storyboard with cached [`MagicMovePlan`]s, focus band trajectories, and
/// vector camera transforms for lock-free O(tokens) frame evaluation.
#[derive(Debug, Clone)]
pub struct CompiledStoryboard {
  pub storyboard: Storyboard,
  /// `transitions[i]` is the plan from step `i - 1` to step `i` (`transitions[0]` is `None`).
  pub transitions: Vec<Option<MagicMovePlan>>,
  /// `focus_bands[i]` is the gliding spotlight trajectory list for step `i - 1` -> `i`.
  pub focus_bands: Vec<Vec<FocusBandTrajectory>>,
  /// Target vector camera framing for every step (`Fit` = identity, `FocusZoom` = tight zoom).
  pub cameras: Vec<CameraTransform>,
  /// Optional pre-shaped pure-vector subtitles (`--burn-subtitles`) rendered in bottom safe zone.
  pub subtitles: Vec<PreparedSubtitle>,
}

impl CompiledStoryboard {
  /// Precomputes all adjacent-step Magic Move plans, focus bands, and camera transforms once
  /// so frame rendering is lock-free & `Sync`.
  #[must_use]
  pub fn compile(storyboard: Storyboard) -> Self {
    let mut transitions = Vec::with_capacity(storyboard.steps.len());
    let mut focus_bands = Vec::with_capacity(storyboard.steps.len());
    let mut cameras = Vec::with_capacity(storyboard.steps.len());

    for (idx, step) in storyboard.steps.iter().enumerate() {
      cameras.push(compute_step_camera(
        step,
        storyboard.canvas_width,
        storyboard.canvas_height,
      ));
      if idx == 0 {
        transitions.push(None);
        focus_bands.push(Vec::new());
      } else {
        let from_layout = &storyboard.steps[idx - 1].layout;
        let to_layout = &step.layout;
        transitions.push(Some(build_magic_move_plan(
          idx - 1,
          idx,
          from_layout,
          to_layout,
        )));
        focus_bands.push(build_focus_band_trajectories(
          from_layout.panes.first(),
          to_layout.panes.first(),
        ));
      }
    }
    Self {
      storyboard,
      transitions,
      focus_bands,
      cameras,
      subtitles: Vec::new(),
    }
  }

  /// Attaches pre-shaped pure-vector subtitles for bottom safe-zone burn-in.
  #[must_use]
  pub fn with_subtitles(mut self, subtitles: Vec<PreparedSubtitle>) -> Self {
    self.subtitles = subtitles;
    self
  }

  /// Returns the index of the active burned-in subtitle at `t_ms`, if any.
  #[must_use]
  pub fn subtitle_index_at(&self, t_ms: u64) -> Option<usize> {
    self
      .subtitles
      .iter()
      .position(|sub| t_ms >= sub.start_ms && t_ms < sub.end_ms)
  }

  /// Resolves which step (or transition) is active at `t_ms` on the storyboard timeline.
  #[must_use]
  pub fn sample_at(&self, t_ms: u64) -> TimelineSample {
    if self.storyboard.steps.is_empty() {
      return TimelineSample::Hold { step_index: 0 };
    }
    let mut active_idx = self.storyboard.steps.len() - 1;
    for (idx, step) in self.storyboard.steps.iter().enumerate() {
      if t_ms < step.end_ms() {
        active_idx = idx;
        break;
      }
    }
    let step = &self.storyboard.steps[active_idx];
    let local_ms = t_ms.saturating_sub(step.start_ms);
    let trans_ms = u64::from(step.transition_ms);
    if trans_ms > 0
      && local_ms < trans_ms
      && (active_idx > 0 || step.transition == TransitionKind::Typewriter)
    {
      let progress = (local_ms as f32) / (trans_ms as f32);
      TimelineSample::Transition {
        from_step: active_idx.saturating_sub(1),
        to_step: active_idx,
        progress: progress.clamp(0.0, 1.0),
      }
    } else {
      TimelineSample::Hold {
        step_index: active_idx,
      }
    }
  }

  /// Returns the smoothly interpolated vector [`CameraTransform`] at timestamp `t_ms`.
  #[must_use]
  pub fn camera_at(&self, t_ms: u64) -> CameraTransform {
    match self.sample_at(t_ms) {
      TimelineSample::Hold { step_index } => self
        .cameras
        .get(step_index)
        .copied()
        .unwrap_or_else(CameraTransform::identity),
      TimelineSample::Transition {
        from_step,
        to_step,
        progress,
      } => {
        let from_cam = if to_step == 0 {
          CameraTransform::identity()
        } else {
          self
            .cameras
            .get(from_step)
            .copied()
            .unwrap_or_else(CameraTransform::identity)
        };
        let to_cam = self
          .cameras
          .get(to_step)
          .copied()
          .unwrap_or_else(CameraTransform::identity);
        from_cam.lerp(to_cam, ease_magic_move(progress))
      }
    }
  }

  /// Evaluates a complete zero-`<foreignObject>` SVG frame at timestamp `t_ms`, including
  /// vector camera framing, spotlight gliding, typewriter reveal, callout pop-in, terminal slide,
  /// and optional pure-vector bottom safe-zone subtitles.
  #[must_use]
  pub fn render_svg_at(&self, t_ms: u64, text_mode: TextRenderMode, target: SvgTarget) -> String {
    let frame_svg = self.render_base_svg_at(t_ms, text_mode, target);
    if let Some(sub_idx) = self.subtitle_index_at(t_ms)
      && let Some(sub) = self.subtitles.get(sub_idx)
    {
      inject_subtitle_into_svg(&frame_svg, sub, text_mode)
    } else {
      frame_svg
    }
  }

  fn render_base_svg_at(&self, t_ms: u64, text_mode: TextRenderMode, target: SvgTarget) -> String {
    let camera = self.camera_at(t_ms);
    match self.sample_at(t_ms) {
      TimelineSample::Hold { step_index } => {
        let base = self
          .storyboard
          .render_step_svg(step_index, text_mode, target)
          .unwrap_or_default();
        let transparent = self
          .storyboard
          .steps
          .get(step_index)
          .is_none_or(|s| s.layout.transparent);
        apply_camera_to_svg(&base, camera, transparent)
      }
      TimelineSample::Transition {
        from_step,
        to_step,
        progress,
      } => {
        let kind = self
          .storyboard
          .steps
          .get(to_step)
          .map_or(TransitionKind::MagicMove, |s| s.transition);
        let involves_cover = self
          .storyboard
          .steps
          .get(from_step)
          .is_some_and(|s| s.layout.cover.is_some())
          || self
            .storyboard
            .steps
            .get(to_step)
            .is_some_and(|s| s.layout.cover.is_some());
        if involves_cover && kind != TransitionKind::Cut {
          return render_fade_svg(
            &self.storyboard,
            from_step,
            to_step,
            progress,
            camera,
            text_mode,
            target,
          );
        }
        match kind {
          TransitionKind::MagicMove => {
            if let Some(Some(plan)) = self.transitions.get(to_step) {
              let bands = self.focus_bands.get(to_step).map_or(&[][..], Vec::as_slice);
              render_magic_move_svg_with_effects(
                &self.storyboard,
                plan,
                bands,
                progress,
                camera,
                text_mode,
                target,
              )
            } else {
              let base = self
                .storyboard
                .render_step_svg(to_step, text_mode, target)
                .unwrap_or_default();
              let transparent = self.storyboard.steps[to_step].layout.transparent;
              apply_camera_to_svg(&base, camera, transparent)
            }
          }
          TransitionKind::Typewriter => render_typewriter_svg(
            &self.storyboard,
            to_step,
            progress,
            camera,
            text_mode,
            target,
          ),
          TransitionKind::Fade => render_fade_svg(
            &self.storyboard,
            from_step,
            to_step,
            progress,
            camera,
            text_mode,
            target,
          ),
          TransitionKind::Cut => {
            let base = self
              .storyboard
              .render_step_svg(to_step, text_mode, target)
              .unwrap_or_default();
            let transparent = self.storyboard.steps[to_step].layout.transparent;
            apply_camera_to_svg(&base, camera, transparent)
          }
        }
      }
    }
  }
}

/// Active timeline state at a concrete millisecond timestamp.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimelineSample {
  Hold {
    step_index: usize,
  },
  Transition {
    from_step: usize,
    to_step: usize,
    progress: f32,
  },
}

// ---------------------------------------------------------------------------
// Internal Tokenization & Two-Stage Hierarchical LCS
// ---------------------------------------------------------------------------

struct TokenizedRow {
  normalized_text: String,
  line_no: Option<u32>,
  baseline_y: f32,
  opacity: f32,
  tokens: Vec<TokenPose>,
}

fn pane_gutter_geometry(pane: &PaneLayout) -> (bool, f32, f32) {
  let g_font_size = (pane.font_size * 0.85).clamp(10.0, pane.font_size);
  let num_right = pane.gutter_x + pane.gutter_width
    - if pane.code_x - (pane.gutter_x + pane.gutter_width) <= 8.0 {
      8.0
    } else {
      18.0
    };
  (pane.show_line_numbers, num_right, g_font_size)
}

fn extract_tokenized_rows(pane: &PaneLayout) -> Vec<TokenizedRow> {
  let mut rows = Vec::new();
  for row in &pane.rows {
    if let PaneRow::Code(c) = row {
      let row_idx = rows.len();
      let tokens = tokenize_code_row(pane.code_x, c, row_idx);
      let full_text: String = c.runs.iter().map(|r| r.text.as_str()).collect();
      rows.push(TokenizedRow {
        normalized_text: full_text.trim().to_string(),
        line_no: if c.is_continuation {
          None
        } else {
          c.display_line_no
        },
        baseline_y: c.baseline_y,
        opacity: c.opacity,
        tokens,
      });
    }
  }
  rows
}

/// Splits each `ShapedRun` in a code row into lexical tokens with proportional pixel coordinates.
fn tokenize_code_row(code_x: f32, row: &CodeRowLayout, row_idx: usize) -> Vec<TokenPose> {
  let mut out = Vec::new();
  for run in &row.runs {
    split_run_into_tokens(code_x, row.baseline_y, row.opacity, row_idx, run, &mut out);
  }
  out
}

fn split_run_into_tokens(
  code_x: f32,
  baseline_y: f32,
  opacity: f32,
  row_idx: usize,
  run: &ShapedRun,
  out: &mut Vec<TokenPose>,
) {
  if run.text.is_empty() {
    return;
  }

  let chars: Vec<(usize, char)> = run.text.char_indices().collect();
  let weights: Vec<f32> = chars.iter().map(|(_, ch)| char_width_weight(*ch)).collect();
  let total_weight: f32 = weights.iter().sum::<f32>().max(1.0);
  let mut prefix_w = Vec::with_capacity(chars.len() + 1);
  let mut acc = 0.0f32;
  prefix_w.push(0.0);
  for &w in &weights {
    acc += w;
    prefix_w.push(acc);
  }

  let mut i = 0usize;
  while i < chars.len() {
    let (_, ch) = chars[i];
    if ch.is_whitespace() {
      i += 1;
      continue;
    }

    let start_i = i;
    if is_ident_char(ch) {
      i += 1;
      while i < chars.len() && is_ident_char(chars[i].1) {
        i += 1;
      }
    } else if !ch.is_ascii() {
      // Group contiguous non-ASCII / CJK word characters cleanly.
      i += 1;
      while i < chars.len() && !chars[i].1.is_ascii() && !chars[i].1.is_whitespace() {
        i += 1;
      }
    } else if i + 1 < chars.len() && is_two_char_operator(ch, chars[i + 1].1) {
      i += 2;
    } else {
      i += 1;
    }

    let byte_start = chars[start_i].0;
    let byte_end = if i < chars.len() {
      chars[i].0
    } else {
      run.text.len()
    };
    let slice = &run.text[byte_start..byte_end];
    let x_frac = prefix_w[start_i] / total_weight;
    let w_frac = (prefix_w[i] - prefix_w[start_i]) / total_weight;

    out.push(TokenPose {
      text: slice.to_string(),
      x: code_x + run.x + run.width * x_frac,
      baseline_y,
      width: run.width * w_frac,
      font_family: run.font_family.clone(),
      font_size: run.font_size,
      color: run.color,
      style: run.style,
      opacity,
      row_index: row_idx,
    });
  }
}

fn is_ident_char(ch: char) -> bool {
  ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_two_char_operator(a: char, b: char) -> bool {
  matches!(
    (a, b),
    ('=', '=')
      | ('!', '=')
      | ('<', '=')
      | ('>', '=')
      | ('-', '>')
      | ('=', '>')
      | (':', ':')
      | ('&', '&')
      | ('|', '|')
      | ('.', '.')
      | ('+', '=')
      | ('-', '=')
  )
}

fn char_width_weight(ch: char) -> f32 {
  if !ch.is_ascii() && (ch as u32) >= 0x2E80 {
    2.0
  } else {
    1.0
  }
}

fn is_cross_line_matchable(text: &str) -> bool {
  text.chars().count() >= 2
    && text
      .chars()
      .any(|c| c.is_alphanumeric() || c == '_' || !c.is_ascii())
}

/// Two-tier row matcher: exact normalized-text LCS anchors identical rows first, then
/// pairs remaining lines inside each unmatched gap using token-overlap similarity.
fn match_rows(from: &[TokenizedRow], to: &[TokenizedRow]) -> Vec<(usize, usize)> {
  let m = from.len();
  let n = to.len();
  let mut dp = vec![vec![0usize; n + 1]; m + 1];
  for i in (0..m).rev() {
    for j in (0..n).rev() {
      dp[i][j] = if from[i].normalized_text == to[j].normalized_text
        && !from[i].normalized_text.is_empty()
      {
        dp[i + 1][j + 1] + 1
      } else {
        dp[i + 1][j].max(dp[i][j + 1])
      };
    }
  }

  let mut exact_pairs = Vec::new();
  let (mut i, mut j) = (0usize, 0usize);
  while i < m && j < n {
    if from[i].normalized_text == to[j].normalized_text && !from[i].normalized_text.is_empty() {
      exact_pairs.push((i, j));
      i += 1;
      j += 1;
    } else if dp[i + 1][j] >= dp[i][j + 1] {
      i += 1;
    } else {
      j += 1;
    }
  }

  // Pair modified rows inside each gap between exact anchors.
  let mut all_pairs = Vec::new();
  let mut prev_f = 0usize;
  let mut prev_t = 0usize;

  for &(ef, et) in &exact_pairs {
    pair_gap_rows(from, to, prev_f..ef, prev_t..et, &mut all_pairs);
    all_pairs.push((ef, et));
    prev_f = ef + 1;
    prev_t = et + 1;
  }
  pair_gap_rows(from, to, prev_f..m, prev_t..n, &mut all_pairs);

  all_pairs
}

fn pair_gap_rows(
  from: &[TokenizedRow],
  to: &[TokenizedRow],
  f_range: std::ops::Range<usize>,
  t_range: std::ops::Range<usize>,
  out: &mut Vec<(usize, usize)>,
) {
  if f_range.is_empty() || t_range.is_empty() {
    return;
  }
  let mut used_to = vec![false; t_range.len()];
  for fi in f_range {
    if from[fi].tokens.is_empty() {
      continue;
    }
    let mut best_ti: Option<(usize, f32)> = None;
    for (offset, ti) in t_range.clone().enumerate() {
      if used_to[offset] || to[ti].tokens.is_empty() {
        continue;
      }
      let score = row_token_similarity(&from[fi].tokens, &to[ti].tokens);
      if score >= 0.25 && best_ti.is_none_or(|(_, best)| score > best) {
        best_ti = Some((offset, score));
      }
    }
    if let Some((offset, _)) = best_ti {
      used_to[offset] = true;
      out.push((fi, t_range.start + offset));
    }
  }
}

fn row_token_similarity(a: &[TokenPose], b: &[TokenPose]) -> f32 {
  let matched = lcs_match_tokens(a, b);
  if matched.is_empty() {
    return 0.0;
  }
  let weighted_match: f32 = matched
    .iter()
    .map(|&(i, _)| {
      if is_cross_line_matchable(&a[i].text) {
        2.0
      } else {
        0.5
      }
    })
    .sum();
  let denom = (a.len().min(b.len()) as f32).max(1.0) * 1.5;
  (weighted_match / denom).min(1.0)
}

/// Optimal token-level LCS returning ordered `(from_idx, to_idx)` matched pairs.
fn lcs_match_tokens(from: &[TokenPose], to: &[TokenPose]) -> Vec<(usize, usize)> {
  let m = from.len();
  let n = to.len();
  if m == 0 || n == 0 {
    return Vec::new();
  }
  let mut dp = vec![vec![0usize; n + 1]; m + 1];
  for i in (0..m).rev() {
    for j in (0..n).rev() {
      dp[i][j] = if from[i].text == to[j].text {
        dp[i + 1][j + 1] + 1
      } else {
        dp[i + 1][j].max(dp[i][j + 1])
      };
    }
  }

  let mut pairs = Vec::with_capacity(dp[0][0]);
  let (mut i, mut j) = (0usize, 0usize);
  while i < m && j < n {
    if from[i].text == to[j].text {
      pairs.push((i, j));
      i += 1;
      j += 1;
    } else if dp[i + 1][j] >= dp[i][j + 1] {
      i += 1;
    } else {
      j += 1;
    }
  }
  pairs
}

fn emit_transition_chrome(
  svg: &mut String,
  from_chrome: &crate::layout::ChromeLayout,
  to_chrome: &crate::layout::ChromeLayout,
  theme: &crate::theme::ResolvedTheme,
  code_font: &str,
  move_t: f32,
  text_mode: TextRenderMode,
) {
  let from_active = from_chrome.tabs.iter().find(|t| t.active);
  let to_active = to_chrome.tabs.iter().find(|t| t.active);
  let Some((fa, ta)) = from_active.zip(to_active) else {
    emit_chrome(svg, to_chrome, theme, code_font, text_mode);
    return;
  };
  if (fa.rect.x - ta.rect.x).abs() < 0.5 && (fa.rect.w - ta.rect.w).abs() < 0.5 {
    emit_chrome(svg, to_chrome, theme, code_font, text_mode);
    return;
  }

  let r = to_chrome.rect;
  if to_chrome.style == ChromeStyle::None || r.h <= 0.0 {
    return;
  }
  let _ = writeln!(
    svg,
    r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}"/>"##,
    r.x,
    r.y,
    r.w,
    r.h,
    theme.chrome_bg.to_hex()
  );
  let _ = writeln!(
    svg,
    r##"    <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{}" stroke-width="1"/>"##,
    r.x,
    r.bottom(),
    r.right(),
    r.bottom(),
    theme.border.to_hex()
  );
  if matches!(to_chrome.style, ChromeStyle::Macos | ChromeStyle::Tabs) {
    let cy = r.y + r.h * 0.5;
    for (cx, fill) in [
      (r.x + 20.0, "#ff5f56"),
      (r.x + 38.0, "#ffbd2e"),
      (r.x + 56.0, "#27c93f"),
    ] {
      let _ = writeln!(
        svg,
        r##"    <circle cx="{cx:.1}" cy="{cy:.1}" r="5.5" fill="{fill}"/>"##
      );
    }
  } else if to_chrome.style == ChromeStyle::Terminal {
    let cy = r.y + r.h * 0.5 + 4.5;
    let _ = writeln!(
      svg,
      r##"    <text x="{:.1}" y="{cy:.1}" font-family="{}" font-size="13" font-weight="700" fill="{}">&gt;_</text>"##,
      r.x + 14.0,
      escape_xml(code_font),
      theme.tone(Tone::Success).stroke.to_hex()
    );
  }

  let sliding = lerp_rect(fa.rect, ta.rect, move_t);
  emit_chrome_tabs(svg, &to_chrome.tabs, theme, Some(sliding), text_mode);

  if let Some(lr) = to_chrome.language_rect {
    let pill_fill = if theme.is_light {
      theme.fold_bg.to_hex()
    } else {
      theme.card_bg.to_hex()
    };
    let _ = writeln!(
      svg,
      r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="5" fill="{pill_fill}" stroke="{}" stroke-width="0.9"/>"##,
      lr.x,
      lr.y,
      lr.w,
      lr.h,
      theme.border.to_hex()
    );
    emit_text_runs(
      svg,
      &to_chrome.language_runs,
      lr.x + 8.0,
      to_chrome.language_y,
      1.0,
      true,
      text_mode,
      "    ",
    );
  }
}

fn emit_crossfaded_progress_badge(
  svg: &mut String,
  from_layout: &CardLayout,
  to_layout: &CardLayout,
  in_card: bool,
  fade_t: f32,
  text_mode: TextRenderMode,
) {
  let from_badge = from_layout
    .progress_badge
    .as_ref()
    .filter(|b| b.in_card == in_card);
  let to_badge = to_layout
    .progress_badge
    .as_ref()
    .filter(|b| b.in_card == in_card);
  match (from_badge, to_badge) {
    (Some(fb), Some(tb)) if fb.text == tb.text => {
      emit_progress_badge(svg, tb, &to_layout.theme, 1.0, text_mode);
    }
    (Some(fb), Some(tb)) => {
      // Keep the pill capsule rock-solid while crossfading the page label inside it.
      let theme = &to_layout.theme;
      let r = lerp_rect(fb.rect, tb.rect, fade_t);
      let rx = (r.h * 0.5).min(14.0);
      let pal = theme.tone(tb.tone);
      svg.push_str("    <g id=\"progress-badge\">\n");
      if tb.in_card {
        let _ = writeln!(
          svg,
          r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{rx:.1}" ry="{rx:.1}" fill="{}" fill-opacity="{:.3}" stroke="{}" stroke-opacity="0.55" stroke-width="1.1"/>"##,
          r.x,
          r.y,
          r.w,
          r.h,
          pal.fill.to_hex(),
          (pal.fill_opacity * 1.15).clamp(0.12, 0.22),
          pal.stroke.to_hex()
        );
      } else {
        let _ = writeln!(
          svg,
          r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{rx:.1}" ry="{rx:.1}" fill="{}" stroke="{}" stroke-width="1.1"/>"##,
          r.x,
          r.y,
          r.w,
          r.h,
          theme.card_bg.to_hex(),
          theme.border.to_hex()
        );
      }
      let out_op = (1.0 - fade_t * 1.8).clamp(0.0, 1.0);
      if out_op > 0.01 {
        emit_text_runs(
          svg,
          &fb.runs,
          r.x + 10.0,
          fb.text_y,
          out_op,
          true,
          text_mode,
          "      ",
        );
      }
      let in_op = ((fade_t - 0.35) / 0.65).clamp(0.0, 1.0);
      if in_op > 0.01 {
        emit_text_runs(
          svg,
          &tb.runs,
          r.x + 10.0,
          tb.text_y,
          in_op,
          true,
          text_mode,
          "      ",
        );
      }
      svg.push_str("    </g>\n");
    }
    (Some(fb), None) => {
      emit_progress_badge(svg, fb, &from_layout.theme, 1.0 - fade_t, text_mode);
    }
    (None, Some(tb)) => {
      emit_progress_badge(svg, tb, &to_layout.theme, fade_t, text_mode);
    }
    (None, None) => {}
  }
}

fn emit_crossfaded_subtitle(
  svg: &mut String,
  from_layout: &CardLayout,
  to_layout: &CardLayout,
  fade_t: f32,
  text_mode: TextRenderMode,
) {
  let same_sub = match (&from_layout.header, &to_layout.header) {
    (Some(a), Some(b)) => {
      a.subtitle_lines.len() == b.subtitle_lines.len()
        && a
          .subtitle_lines
          .iter()
          .zip(&b.subtitle_lines)
          .all(|((_, ar), (_, br))| {
            ar.len() == br.len() && ar.iter().zip(br).all(|(x, y)| x.text == y.text)
          })
    }
    _ => false,
  };

  if same_sub {
    if let Some(ref hdr) = to_layout.header {
      for (sy, runs) in &hdr.subtitle_lines {
        emit_text_runs(svg, runs, hdr.title_x, *sy, 1.0, true, text_mode, "    ");
      }
    }
    return;
  }

  // Stagger subtitle fade-out [0.0..0.40] and fade-in [0.45..1.0] so two subtitles never collide.
  if fade_t < 0.42
    && let Some(ref hdr) = from_layout.header
    && !hdr.subtitle_lines.is_empty()
  {
    let u = (fade_t / 0.42).clamp(0.0, 1.0);
    let op = 1.0 - ease_in_out_cubic(u);
    if op > 0.01 {
      for (sy, runs) in &hdr.subtitle_lines {
        emit_text_runs(
          svg,
          runs,
          hdr.title_x,
          *sy - 2.0 * u,
          op,
          true,
          text_mode,
          "    ",
        );
      }
    }
  }
  if fade_t > 0.46
    && let Some(ref hdr) = to_layout.header
    && !hdr.subtitle_lines.is_empty()
  {
    let u = ((fade_t - 0.46) / 0.54).clamp(0.0, 1.0);
    let op = ease_in_out_cubic(u);
    if op > 0.01 {
      for (sy, runs) in &hdr.subtitle_lines {
        emit_text_runs(
          svg,
          runs,
          hdr.title_x,
          *sy + 2.0 * (1.0 - u),
          op,
          true,
          text_mode,
          "    ",
        );
      }
    }
  }
}

fn emit_animated_execution_cursor(
  svg: &mut String,
  from_pane: Option<&PaneLayout>,
  to_pane: Option<&PaneLayout>,
  theme: &crate::theme::ResolvedTheme,
  p: f32,
) {
  fn cursor_row(pane: Option<&PaneLayout>) -> Option<(&PaneLayout, &CodeRowLayout)> {
    let pane = pane?;
    let idx = pane.cursor_line?;
    pane.rows.iter().find_map(|r| match r {
      PaneRow::Code(c) if c.source_line_idx == idx && !c.is_continuation => Some((pane, c)),
      _ => None,
    })
  }

  let move_t = ease_magic_move(p);
  let fade_t = ease_in_out_cubic(p);

  match (cursor_row(from_pane), cursor_row(to_pane)) {
    (Some((fp, fr)), Some((tp, tr))) => {
      let x = lerp(fp.rect.x, tp.rect.x, move_t);
      let w = lerp(fp.rect.w, tp.rect.w, move_t);
      let y = lerp(fr.y, tr.y, move_t);
      let h = lerp(fr.height, tr.height, move_t);
      let has_focus = fr.focus_group_idx.is_some() || tr.focus_group_idx.is_some();
      emit_execution_cursor(svg, x, w, y, h, has_focus, theme, 1.0);
    }
    (None, Some((tp, tr))) => {
      emit_execution_cursor(
        svg,
        tp.rect.x,
        tp.rect.w,
        tr.y,
        tr.height,
        tr.focus_group_idx.is_some(),
        theme,
        fade_t,
      );
    }
    (Some((fp, fr)), None) => {
      emit_execution_cursor(
        svg,
        fp.rect.x,
        fp.rect.w,
        fr.y,
        fr.height,
        fr.focus_group_idx.is_some(),
        theme,
        1.0 - fade_t,
      );
    }
    (None, None) => {}
  }
}

fn emit_transition_terminal(
  svg: &mut String,
  from_layout: &CardLayout,
  to_layout: &CardLayout,
  fade_t: f32,
  move_t: f32,
  text_mode: TextRenderMode,
) {
  match (&from_layout.terminal, &to_layout.terminal) {
    (None, Some(term)) => {
      let slide_y = (1.0 - move_t) * term.rect.h.min(48.0);
      let _ = writeln!(
        svg,
        r##"    <g opacity="{fade_t:.3}" transform="translate(0 {slide_y:.2})">"##
      );
      emit_terminal(
        svg,
        term,
        &to_layout.theme,
        to_layout.theme_config.ligatures,
        text_mode,
      );
      svg.push_str("    </g>\n");
    }
    (Some(term), None) => {
      let op = 1.0 - fade_t;
      if op > 0.01 {
        let slide_y = move_t * term.rect.h.min(48.0);
        let _ = writeln!(
          svg,
          r##"    <g opacity="{op:.3}" transform="translate(0 {slide_y:.2})">"##
        );
        emit_terminal(
          svg,
          term,
          &from_layout.theme,
          from_layout.theme_config.ligatures,
          text_mode,
        );
        svg.push_str("    </g>\n");
      }
    }
    (Some(_), Some(term)) => {
      emit_terminal(
        svg,
        term,
        &to_layout.theme,
        to_layout.theme_config.ligatures,
        text_mode,
      );
    }
    (None, None) => {}
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::animate::build_storyboard;
  use crate::ir::Document;
  use crate::text::TextEngine;

  const FIXTURE_VIDEO: &str =
    include_str!("../../../../fixtures/video-auth-refactor.codecard.json");

  #[test]
  fn easing_curves_are_monotonic_and_hit_endpoints() {
    assert_eq!(ease_magic_move(0.0), 0.0);
    assert_eq!(ease_magic_move(1.0), 1.0);
    assert_eq!(ease_in_out_cubic(0.0), 0.0);
    assert_eq!(ease_in_out_cubic(0.5), 0.5);
    assert_eq!(ease_in_out_cubic(1.0), 1.0);

    let mut prev = 0.0f32;
    for i in 1..=20 {
      let t = (i as f32) / 20.0;
      let y = ease_magic_move(t);
      assert!(
        y >= prev - 1e-5 && y <= 1.0001,
        "non-monotonic at t={t}: {y} < {prev}"
      );
      prev = y;
    }
    // Apple/Keynote Magic Move curve accelerates rapidly early: y(0.5) > 0.7.
    assert!(ease_magic_move(0.5) > 0.7);
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn magic_move_matches_persisting_tokens_and_evaluates_deterministically() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse video fixture");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");

    // Step 0 -> Step 1: `pub fn verify(...)`, `sig`, `expected`, `}` persist;
    // `==` is removed; `use subtle::ConstantTimeEq;` & `bool::from(.ct_eq())` are inserted.
    let plan = build_magic_move_plan(0, 1, &sb.steps[0].layout, &sb.steps[1].layout);
    assert!(
      plan.stats.matched_rows >= 3,
      "expected signature + modified body + closing brace matched, got {}",
      plan.stats.matched_rows
    );
    assert!(
      plan.stats.matched_tokens >= 10,
      "expected >= 10 matched tokens, got {:?}",
      plan.stats
    );
    assert!(
      plan.stats.removed_tokens >= 1,
      "expected `==` to be removed, got {:?}",
      plan.stats
    );
    assert!(
      plan.stats.inserted_tokens >= 6,
      "expected new use/ct_eq tokens inserted, got {:?}",
      plan.stats
    );

    // Verify `verify`, `sig`, and `expected` are matched trajectories that move smoothly.
    let find_matched = |needle: &str| {
      plan.tokens.iter().find_map(|t| match t {
        TokenTrajectory::Matched { from, to } if to.text == needle => Some((from, to)),
        _ => None,
      })
    };
    let (v_from, v_to) = find_matched("verify").expect("`verify` must match across step 0->1");
    assert!(
      v_to.baseline_y > v_from.baseline_y + 20.0,
      "`verify` should glide downward when `use subtle::ConstantTimeEq;` is inserted above"
    );
    let (sig_from, sig_to) = find_matched("sig").expect("`sig` must match");
    assert!(sig_from.x > 0.0 && sig_to.x > 0.0);

    // Deterministic evaluation at t = 0.0, 0.25, 0.5, 0.75, 1.0:
    // card height and matched token y must progress monotonically between endpoints.
    let mut prev_h = 0.0f32;
    let mut prev_verify_y = 0.0f32;
    for p in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
      let ev = plan.evaluate(p);
      assert!(
        ev.card_rect.h >= prev_h - 0.01,
        "card height should morph monotonically at p={p}: {} vs {prev_h}",
        ev.card_rect.h
      );
      prev_h = ev.card_rect.h;

      let vy = ev
        .tokens
        .iter()
        .find(|t| t.text == "verify")
        .expect("verify present")
        .baseline_y;
      assert!(
        vy >= prev_verify_y - 0.01,
        "`verify` y should glide monotonically at p={p}: {vy} vs {prev_verify_y}"
      );
      prev_verify_y = vy;

      // Also assert deterministic repeatability for identical `p`.
      assert_eq!(ev, plan.evaluate(p));
    }

    // At p=0.5, removed `==` is already gone (exited by 0.40) and inserted `ct_eq` is fading in.
    let mid = plan.evaluate(0.5);
    assert!(
      !mid.tokens.iter().any(|t| t.text == "=="),
      "removed `==` should finish fading out by p=0.40"
    );
    let ct_eq_mid = mid
      .tokens
      .iter()
      .find(|t| t.text == "ct_eq")
      .expect("inserted `ct_eq` should be fading in at p=0.5");
    assert!(
      ct_eq_mid.opacity > 0.15 && ct_eq_mid.opacity < 0.85,
      "unexpected ct_eq mid opacity: {}",
      ct_eq_mid.opacity
    );
    let ct_eq_late = plan
      .evaluate(0.75)
      .tokens
      .into_iter()
      .find(|t| t.text == "ct_eq")
      .expect("ct_eq present at p=0.75");
    assert!(ct_eq_late.opacity > 0.65);
  }

  #[cfg(all(feature = "bundled-fonts", feature = "export-raster"))]
  #[test]
  fn compiled_storyboard_renders_valid_svg_and_raster_frames_across_timeline() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse video fixture");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    let compiled = CompiledStoryboard::compile(sb);

    // Hold step 0 at 1000ms, Magic Move transition 0->1 at 3825ms (p=0.5), hold step 2 at 8500ms.
    assert!(matches!(
      compiled.sample_at(1_000),
      TimelineSample::Hold { step_index: 0 }
    ));
    assert!(matches!(
      compiled.sample_at(3_825),
      TimelineSample::Transition {
        from_step: 0,
        to_step: 1,
        ..
      }
    ));
    assert!(matches!(
      compiled.sample_at(8_500),
      TimelineSample::Hold { step_index: 2 }
    ));

    let fontdb = engine.usvg_fontdb();
    for t_ms in [0u64, 3_500, 3_660, 3_825, 4_000, 4_150, 7_225, 9_500] {
      let svg = compiled.render_svg_at(t_ms, TextRenderMode::UsvgExact, SvgTarget::Raster);
      assert!(svg.starts_with("<svg ") && !svg.contains("foreignObject"));
      let pix = crate::render::export::render_svg_to_pixmap_with_fontdb(&svg, fontdb.clone(), 0.5)
        .unwrap_or_else(|e| panic!("failed to rasterize frame at {t_ms}ms: {e}"));
      assert_eq!(pix.width, 960);
      assert_eq!(pix.height, 540);
    }
  }
}
