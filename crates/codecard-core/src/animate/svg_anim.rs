//! Pure-vector, self-contained animated SVG exporter (`--format svg-anim`).
//!
//! Emits a lightweight standalone `.svg` powered exclusively by standard SVG groups and
//! CSS `@keyframes` — zero `<script>`, zero `<foreignObject>`, zero external dependencies,
//! and 100% `wasm32-unknown-unknown` compatible. Safe to embed directly in GitHub READMEs,
//! technical docs, blogs, and static web pages.

use std::fmt::Write as _;

use crate::ir::TransitionKind;
use crate::render::{SvgTarget, emit_backdrop_defs, emit_canvas_background, escape_xml};
use crate::text::TextRenderMode;

use super::effects::{compute_step_camera, extract_svg_body};
use super::storyboard::Storyboard;
use super::subtitles::{PreparedSubtitle, emit_subtitle_group, inject_subtitle_into_svg};

/// Exports a [`Storyboard`] as a self-contained, zero-JS, zero-`<foreignObject>` animated SVG.
///
/// For 1-step storyboards, returns a crisp static standalone SVG. For multi-step `sequence`
/// storyboards, composites every step once with uniquely scoped `<defs>` IDs and drives
/// exact timeline pacing via pure CSS `@keyframes` (respecting `prefers-reduced-motion`).
#[must_use]
pub fn export_animated_svg(storyboard: &Storyboard) -> String {
  export_animated_svg_with_subtitles(storyboard, &[])
}

/// Exports a [`Storyboard`] as a zero-JS animated SVG with optional CSS-keyframed bottom
/// safe-zone subtitles (`--burn-subtitles`).
#[must_use]
pub fn export_animated_svg_with_subtitles(
  storyboard: &Storyboard,
  subtitles: &[PreparedSubtitle],
) -> String {
  if storyboard.steps.is_empty() {
    return String::new();
  }
  if storyboard.steps.len() == 1 && subtitles.is_empty() {
    return storyboard
      .render_step_svg(0, TextRenderMode::BrowserClean, SvgTarget::Web)
      .unwrap_or_default();
  }
  if storyboard.steps.len() == 1 && subtitles.len() == 1 {
    let base = storyboard
      .render_step_svg(0, TextRenderMode::BrowserClean, SvgTarget::Web)
      .unwrap_or_default();
    return inject_subtitle_into_svg(&base, &subtitles[0], TextRenderMode::BrowserClean);
  }

  let w = storyboard.canvas_width;
  let h = storyboard.canvas_height;
  let total_ms = storyboard.total_duration_ms.max(1000);
  let total_sec = (total_ms as f64) / 1000.0;
  let first_layout = &storyboard.steps[0].layout;
  let theme = &first_layout.theme;
  let step_count = storyboard.steps.len();

  let mut svg = String::with_capacity(step_count * 12 * 1024);
  let _ = write!(
    svg,
    r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.0}" height="{h:.0}" viewBox="0 0 {w:.1} {h:.1}" role="img" aria-label="{}">"##,
    escape_xml(&storyboard.title)
  );
  svg.push('\n');
  let _ = writeln!(svg, "  <title>{}</title>", escape_xml(&storyboard.title));
  let _ = writeln!(svg, "  <desc>{}</desc>", escape_xml(&storyboard.alt));

  // Pure CSS keyframe choreography (zero JS, GitHub README & browser safe).
  svg.push_str("  <style>\n");
  svg.push_str("    .cc-step { opacity: 0; will-change: opacity, transform; }\n");
  for idx in 0..step_count {
    let _ = writeln!(
      svg,
      "    .cc-step-{idx} {{ animation: cc-step-{idx} {total_sec:.3}s linear infinite; }}"
    );
  }
  emit_step_keyframes(&mut svg, storyboard, total_ms);
  if !subtitles.is_empty() {
    svg.push_str("    .cc-sub { opacity: 0; will-change: opacity; }\n");
    for idx in 0..subtitles.len() {
      let _ = writeln!(
        svg,
        "    .cc-sub-{idx} {{ animation: cc-sub-{idx} {total_sec:.3}s linear infinite; }}"
      );
    }
    emit_subtitle_keyframes(&mut svg, subtitles, total_ms);
  }
  svg.push_str("    @media (prefers-reduced-motion: reduce) {\n");
  svg.push_str("      .cc-step { animation: none !important; opacity: 0 !important; transform: none !important; }\n");
  svg.push_str("      .cc-step-0 { opacity: 1 !important; }\n");
  if !subtitles.is_empty() {
    svg.push_str("      .cc-sub { animation: none !important; opacity: 0 !important; }\n");
    svg.push_str("      .cc-sub-0 { opacity: 1 !important; }\n");
  }
  svg.push_str("    }\n");
  svg.push_str("  </style>\n");

  if first_layout.backdrop.is_some() {
    svg.push_str("  <defs>\n");
    emit_backdrop_defs(&mut svg, first_layout.backdrop.as_ref());
    svg.push_str("  </defs>\n");
  }

  // Stationary outer canvas backdrop shared across all steps.
  emit_canvas_background(
    &mut svg,
    w,
    h,
    first_layout.transparent,
    first_layout.backdrop.as_ref(),
    theme,
  );

  // Emit each step body once with uniquely prefixed clipPath / filter IDs.
  for (idx, step) in storyboard.steps.iter().enumerate() {
    let raw_step_svg = storyboard
      .render_step_svg(idx, TextRenderMode::BrowserClean, SvgTarget::Web)
      .unwrap_or_default();
    let body = extract_svg_body(&raw_step_svg, &format!("anim-s{idx}"));
    let cam = compute_step_camera(step, w, h);

    let _ = writeln!(svg, r##"  <g class="cc-step cc-step-{idx}">"##);
    if !cam.is_identity() {
      let _ = writeln!(svg, r##"    <g transform="{}">"##, cam.to_svg_transform());
      svg.push_str(&body);
      svg.push_str("    </g>\n");
    } else {
      svg.push_str(&body);
    }
    svg.push_str("  </g>\n");
  }

  for (idx, sub) in subtitles.iter().enumerate() {
    let _ = writeln!(svg, r##"  <g class="cc-sub cc-sub-{idx}">"##);
    emit_subtitle_group(&mut svg, sub, TextRenderMode::BrowserClean);
    svg.push_str("  </g>\n");
  }

  svg.push_str("</svg>\n");
  svg
}

fn emit_subtitle_keyframes(svg: &mut String, subtitles: &[PreparedSubtitle], total_ms: u64) {
  let total_f = total_ms.max(1) as f64;
  let pct = |ms: u64| -> f64 { ((ms as f64) / total_f * 100.0).clamp(0.0, 100.0) };

  for (idx, sub) in subtitles.iter().enumerate() {
    let s_p = pct(sub.start_ms);
    let e_p = pct(sub.end_ms.min(total_ms));
    let _ = writeln!(svg, "    @keyframes cc-sub-{idx} {{");
    if s_p <= 0.01 {
      svg.push_str("      0% { opacity: 1; }\n");
    } else {
      let pre = (s_p - 0.05).max(0.0);
      svg.push_str("      0% { opacity: 0; }\n");
      let _ = writeln!(svg, "      {pre:.3}% {{ opacity: 0; }}");
      let _ = writeln!(svg, "      {s_p:.3}% {{ opacity: 1; }}");
    }
    if e_p >= 99.95 {
      svg.push_str("      100% { opacity: 1; }\n");
    } else {
      let hold_end = (e_p - 0.05).max(s_p);
      let _ = writeln!(svg, "      {hold_end:.3}% {{ opacity: 1; }}");
      let _ = writeln!(svg, "      {e_p:.3}% {{ opacity: 0; }}");
      svg.push_str("      100% { opacity: 0; }\n");
    }
    svg.push_str("    }\n");
  }
}

fn emit_step_keyframes(svg: &mut String, storyboard: &Storyboard, total_ms: u64) {
  let n = storyboard.steps.len();
  let total_f = total_ms as f64;
  let pct = |ms: u64| -> f64 { ((ms as f64) / total_f * 100.0).clamp(0.0, 100.0) };

  // Precompute bounded entry transition window (ms) for every step.
  let entry_ms: Vec<u64> = storyboard
    .steps
    .iter()
    .enumerate()
    .map(|(i, s)| {
      if i == 0 || s.transition == TransitionKind::Cut {
        0
      } else {
        let cap = (s.duration_ms / 2).max(120);
        u64::from(s.transition_ms).clamp(160, cap)
      }
    })
    .collect();

  // Gentle loop-wrap crossfade back to step 0 during the final 320 ms (capped to 25% of last step).
  let last_dur = storyboard.steps[n - 1].duration_ms;
  let wrap_ms = if storyboard.steps[0].transition == TransitionKind::Cut && n == 1 {
    0
  } else {
    320u64.min((last_dur / 4).max(120))
  };

  for (idx, step) in storyboard.steps.iter().enumerate() {
    let start = step.start_ms;
    let enter = entry_ms[idx];
    let enter_end = start.saturating_add(enter).min(step.end_ms());
    let subtle_slide = !matches!(step.transition, TransitionKind::Cut) && idx > 0;
    let exit_start = if idx + 1 < n {
      storyboard.steps[idx + 1].start_ms
    } else {
      total_ms.saturating_sub(wrap_ms)
    };
    let exit_len = if idx + 1 < n {
      entry_ms[idx + 1]
    } else {
      wrap_ms
    };
    let exit_end = exit_start.saturating_add(exit_len).min(total_ms);

    let _ = writeln!(svg, "    @keyframes cc-step-{idx} {{");
    if idx == 0 {
      let wrap_start_p = pct(total_ms.saturating_sub(wrap_ms));
      let exit_s_p = pct(exit_start);
      let exit_e_p = pct(exit_end);
      svg.push_str("      0% { opacity: 1; transform: translateY(0); }\n");
      if exit_len == 0 {
        let pre = (exit_s_p - 0.01).max(0.01);
        let _ = writeln!(svg, "      {pre:.3}% {{ opacity: 1; }}");
        let _ = writeln!(svg, "      {exit_s_p:.3}% {{ opacity: 0; }}");
      } else {
        let _ = writeln!(
          svg,
          "      {exit_s_p:.3}% {{ opacity: 1; transform: translateY(0); }}"
        );
        let _ = writeln!(
          svg,
          "      {exit_e_p:.3}% {{ opacity: 0; transform: translateY(0); }}"
        );
      }
      if wrap_start_p > exit_e_p + 0.05 && wrap_start_p < 99.95 {
        let _ = writeln!(svg, "      {wrap_start_p:.3}% {{ opacity: 0; }}");
      }
      svg.push_str("      100% { opacity: 1; transform: translateY(0); }\n");
    } else {
      let s_p = pct(start);
      let ee_p = pct(enter_end);
      let xs_p = pct(exit_start);
      let xe_p = pct(exit_end);
      let hidden_tf = if subtle_slide {
        " transform: translateY(4px);"
      } else {
        ""
      };

      let _ = writeln!(svg, "      0% {{ opacity: 0;{hidden_tf} }}");
      if enter == 0 {
        let pre = (s_p - 0.01).max(0.01);
        let _ = writeln!(svg, "      {pre:.3}% {{ opacity: 0; }}");
        let _ = writeln!(
          svg,
          "      {s_p:.3}% {{ opacity: 1; transform: translateY(0); }}"
        );
      } else {
        let _ = writeln!(svg, "      {s_p:.3}% {{ opacity: 0;{hidden_tf} }}");
        let _ = writeln!(
          svg,
          "      {ee_p:.3}% {{ opacity: 1; transform: translateY(0); }}"
        );
      }

      if exit_len == 0 {
        let pre_x = (xs_p - 0.01).max(ee_p + 0.01);
        let _ = writeln!(
          svg,
          "      {pre_x:.3}% {{ opacity: 1; transform: translateY(0); }}"
        );
        let _ = writeln!(svg, "      {xs_p:.3}% {{ opacity: 0; }}");
      } else {
        let hold_x = xs_p.max(ee_p + 0.01);
        let _ = writeln!(
          svg,
          "      {hold_x:.3}% {{ opacity: 1; transform: translateY(0); }}"
        );
        let _ = writeln!(
          svg,
          "      {xe_p:.3}% {{ opacity: 0; transform: translateY(0); }}"
        );
      }
      if xe_p < 99.99 {
        svg.push_str("      100% { opacity: 0; }\n");
      }
    }
    svg.push_str("    }\n");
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
  const FIXTURE_PPT: &str = include_str!("../../../../fixtures/ppt-tokio-mutex.codecard.yaml");

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn exports_self_contained_zero_js_zero_foreign_object_animated_svg() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse video fixture");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::BrowserClean).expect("storyboard");

    let svg = export_animated_svg(&sb);
    assert!(svg.starts_with("<svg "));
    assert!(svg.ends_with("</svg>\n"));
    assert!(!svg.contains("<script"), "animated SVG must have 0 JS");
    assert!(
      !svg.contains("<foreignObject"),
      "animated SVG must have 0 foreignObject"
    );
    assert!(svg.contains("@keyframes cc-step-0"));
    assert!(svg.contains("@keyframes cc-step-1"));
    assert!(svg.contains("@keyframes cc-step-2"));
    assert!(svg.contains("prefers-reduced-motion"));
    assert!(svg.contains("id=\"anim-s0-card-clip\""));
    assert!(svg.contains("id=\"anim-s1-card-clip\""));
    assert!(svg.contains("id=\"anim-s2-card-clip\""));
    // File stays lightweight (< 256 KB for a 3-step sequence).
    assert!(
      svg.len() < 256 * 1024,
      "animated SVG unexpectedly large: {} bytes",
      svg.len()
    );
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn single_step_storyboard_returns_clean_static_svg_without_keyframes() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_PPT).expect("parse ppt fixture");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::BrowserClean).expect("storyboard");
    let svg = export_animated_svg(&sb);
    assert!(svg.starts_with("<svg "));
    assert!(!svg.contains("@keyframes"));
    assert!(!svg.contains("<foreignObject"));
  }
}
