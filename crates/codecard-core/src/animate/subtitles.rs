//! Pure-vector bottom safe-zone subtitle burner (`--burn-subtitles`) shaped via `cosmic-text`.
//!
//! Renders `.srt` or TTS JSON cues directly into high-contrast, bilingual-safe pure-SVG
//! subtitle pills (zero `<foreignObject>`, zero `libass` / fontconfig drift, > 14:1 contrast
//! against dark translucent backdrop) outside any camera zoom transform so captions stay
//! rock-steady in the bottom safe zone across landscape 16:9 and portrait 9:16 videos.

use std::fmt::Write as _;

use crate::highlight::{FontStyle, StyledSpan};
use crate::layout::Rect;
use crate::render::emit_text_runs;
use crate::text::{FontRole, ShapedLine, TextEngine, TextRenderMode};
use crate::theme::Color;

use super::timeline::TimelineCue;

/// Pre-shaped, collision-free bottom safe-zone subtitle cue ready for lock-free frame injection.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedSubtitle {
  pub start_ms: u64,
  pub end_ms: u64,
  pub text: String,
  pub pill_rect: Rect,
  pub line_xs: Vec<f32>,
  pub first_baseline_y: f32,
  pub line_height: f32,
  pub lines: Vec<ShapedLine>,
}

/// Pre-shapes all [`TimelineCue`]s for a canvas `(canvas_w, canvas_h)` using `cosmic-text`
/// so per-frame SVG injection during parallel batch rendering is lock-free and O(1).
#[must_use]
pub fn prepare_subtitles(
  cues: &[TimelineCue],
  canvas_w: f32,
  canvas_h: f32,
  mode: TextRenderMode,
  text_engine: &mut TextEngine,
) -> Vec<PreparedSubtitle> {
  let is_portrait = canvas_h > canvas_w * 1.15;
  let safe_bottom = if is_portrait {
    (canvas_h * 0.055).clamp(56.0, 110.0)
  } else {
    (canvas_h * 0.042).clamp(24.0, 56.0)
  };
  let font_size = (canvas_w.min(canvas_h) * 0.028).clamp(16.0, 30.0);
  let line_height = (font_size * 1.38).round().max(font_size + 6.0);
  let pad_x = (font_size * 0.95).clamp(14.0, 26.0);
  let pad_y = (font_size * 0.48).clamp(8.0, 14.0);
  let max_pill_w = (canvas_w * 0.86).clamp(240.0, (canvas_w - 40.0).max(240.0));
  let max_text_w = (max_pill_w - pad_x * 2.0).max(160.0);
  let fg = Color::rgb(248, 250, 252);

  let mut out = Vec::with_capacity(cues.len());
  for cue in cues {
    let clean_text = cue
      .text
      .lines()
      .map(str::trim)
      .filter(|l| !l.is_empty())
      .collect::<Vec<_>>()
      .join(" ");
    if clean_text.is_empty() {
      continue;
    }

    let span = StyledSpan {
      text: clean_text.clone(),
      color: fg,
      bg: None,
      style: FontStyle {
        bold: true,
        italic: false,
        underline: false,
      },
      byte_start: 0,
      byte_end: clean_text.len(),
    };
    let wrapped = text_engine.wrap_spans(&[span], FontRole::Ui, font_size, None, max_text_w, false);
    let mut shaped_lines = Vec::with_capacity(wrapped.len());
    let mut max_line_w = 0.0f32;
    for chunk in &wrapped {
      let shaped = text_engine.shape_spans(chunk, FontRole::Ui, font_size, None, true, mode);
      max_line_w = max_line_w.max(shaped.width);
      shaped_lines.push(shaped);
    }
    if shaped_lines.is_empty() {
      continue;
    }

    let pill_w = (max_line_w + pad_x * 2.0).min(max_pill_w);
    let pill_h = (shaped_lines.len() as f32) * line_height + pad_y * 2.0;
    let pill_x = ((canvas_w - pill_w) * 0.5).max(16.0);
    let pill_y = (canvas_h - safe_bottom - pill_h).max(16.0);

    let line_xs: Vec<f32> = shaped_lines
      .iter()
      .map(|sl| pill_x + ((pill_w - sl.width) * 0.5).max(pad_x))
      .collect();
    let first_baseline_y = pill_y + pad_y + font_size * 0.88;

    out.push(PreparedSubtitle {
      start_ms: cue.start_ms,
      end_ms: cue.end_ms,
      text: clean_text,
      pill_rect: Rect::new(pill_x, pill_y, pill_w, pill_h),
      line_xs,
      first_baseline_y,
      line_height,
      lines: shaped_lines,
    });
  }

  out
}

/// Injects one [`PreparedSubtitle`] pill right before `</svg>` (outside any camera transform).
#[must_use]
pub fn inject_subtitle_into_svg(
  svg: &str,
  subtitle: &PreparedSubtitle,
  text_mode: TextRenderMode,
) -> String {
  let Some(close_pos) = svg.rfind("</svg>") else {
    return svg.to_string();
  };
  let mut overlay = String::with_capacity(1024);
  emit_subtitle_group(&mut overlay, subtitle, text_mode);

  let mut out = String::with_capacity(svg.len() + overlay.len());
  out.push_str(&svg[..close_pos]);
  out.push_str(&overlay);
  out.push_str(&svg[close_pos..]);
  out
}

/// Emits a pure-vector `<g id="burned-subtitle">` pill with WCAG-AAA contrast (> 14:1).
pub(crate) fn emit_subtitle_group(
  svg: &mut String,
  sub: &PreparedSubtitle,
  text_mode: TextRenderMode,
) {
  let r = sub.pill_rect;
  svg.push_str("  <g id=\"burned-subtitle\">\n");
  // Subtle pure-vector drop layer beneath the pill for separation over busy backgrounds.
  let _ = writeln!(
    svg,
    r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="12" ry="12" fill="#020617" fill-opacity="0.32"/>"##,
    r.x - 1.5,
    r.y + 3.0,
    r.w + 3.0,
    r.h + 1.5
  );
  let _ = writeln!(
    svg,
    r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="11" ry="11" fill="#0b1020" fill-opacity="0.88" stroke="#94a3b8" stroke-opacity="0.42" stroke-width="1.2"/>"##,
    r.x, r.y, r.w, r.h
  );
  for (idx, line) in sub.lines.iter().enumerate() {
    let lx = sub.line_xs.get(idx).copied().unwrap_or(r.x + 16.0);
    let ly = sub.first_baseline_y + (idx as f32) * sub.line_height;
    emit_text_runs(svg, &line.runs, lx, ly, 1.0, true, text_mode, "    ");
  }
  svg.push_str("  </g>\n");
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::animate::{CompiledStoryboard, build_storyboard, parse_srt};
  use crate::ir::Document;
  use crate::render::SvgTarget;

  const FIXTURE_VIDEO: &str =
    include_str!("../../../../fixtures/video-auth-refactor.codecard.json");

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn burns_bilingual_pure_vector_subtitles_outside_camera_and_switches_cues_accurately() {
    let srt = "\
1
00:00:00,000 --> 00:00:02,000
第一句：字节直接比较会暴露计时侧信道

2
00:00:02,000 --> 00:00:05,000
Switch to subtle::ConstantTimeEq for constant-time comparison
";
    let cues = parse_srt(srt).expect("parse srt");
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse video");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    let prepared = prepare_subtitles(
      &cues,
      sb.canvas_width,
      sb.canvas_height,
      TextRenderMode::BrowserClean,
      &mut engine,
    );
    assert_eq!(prepared.len(), 2);

    let compiled = CompiledStoryboard::compile(sb).with_subtitles(prepared);
    let svg_t1 = compiled.render_svg_at(500, TextRenderMode::BrowserClean, SvgTarget::Web);
    let svg_t2 = compiled.render_svg_at(3_000, TextRenderMode::BrowserClean, SvgTarget::Web);
    let svg_t3 = compiled.render_svg_at(6_000, TextRenderMode::BrowserClean, SvgTarget::Web);

    assert!(svg_t1.contains("id=\"burned-subtitle\""));
    assert!(svg_t1.contains("第一句：字节直接比较会暴露计时侧信道"));
    assert!(svg_t2.contains("ConstantTimeEq"));
    assert!(!svg_t3.contains("id=\"burned-subtitle\""));
    assert!(!svg_t1.contains("<foreignObject"));
  }
}
