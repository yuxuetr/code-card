//! Pure-Rust zero-`<foreignObject>` SVG renderer plus optional PNG (`resvg`) and
//! pure-vector PDF (`svg2pdf`) export pipelines.

#[cfg(feature = "export-raster")]
pub mod export;

use std::fmt::Write as _;

use crate::diff::DiffLineKind;
use crate::ir::{ChromeStyle, Document, FocusMode, ShadowStyle, SplitLayout, Tone};
use crate::layout::{
  CardLayout, CodeRowLayout, CoverLayout, FocusGroupLayout, FoldRowLayout, HeaderBadgeLayout,
  InlineCalloutRowLayout, PaneLayout, PaneRow, ProgressBadgeLayout, Rect, SideCalloutLayout,
  TerminalLayout, ValueLensLayout, layout_document_step,
};
use crate::text::{ShapedRun, TextEngine, TextRenderMode};
use crate::theme::{Color, ResolvedBackdrop, ResolvedTheme};

#[cfg(feature = "export-raster")]
pub use export::{
  RenderedPixmap, render_document_png, render_document_step_png, render_svg_to_pixmap,
  render_svg_to_png, unpremultiply_rgba,
};
#[cfg(feature = "export-pdf")]
pub use export::{
  render_document_all_steps_pdf, render_document_pdf, render_document_step_pdf, render_svg_to_pdf,
};

/// Downstream delivery target controlling shadow strategy and print-safe dimming floors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SvgTarget {
  /// Standalone SVG for browsers / `WKWebView` / Markdown docs (`BrowserClean` text).
  #[default]
  Web,
  /// Intermediate SVG fed to `resvg` for PNG / PPTX / video frames (`UsvgExact` text).
  Raster,
  /// Intermediate SVG fed to `svg2pdf` (auto-degrades `blur` shadow to pure-vector `layered`
  /// and enforces light-theme print contrast floors so PDF has 0 raster XObjects).
  Pdf,
}

/// Errors produced during layout, SVG emission, PNG rasterization, or PDF generation.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
  #[error("layout failed: {0}")]
  Layout(#[from] crate::layout::LayoutError),
  #[cfg(feature = "export-raster")]
  #[error("SVG parse failed in usvg: {0}")]
  Usvg(String),
  #[cfg(feature = "export-raster")]
  #[error("failed to allocate {width}x{height} raster pixmap")]
  PixmapAlloc { width: u32, height: u32 },
  #[cfg(feature = "export-raster")]
  #[error("PNG encoding failed: {0}")]
  PngEncode(String),
  #[cfg(feature = "export-pdf")]
  #[error("PDF conversion failed: {0}")]
  PdfConvert(String),
}

/// Renders a [`Document`] directly to a standalone, zero-`<foreignObject>` SVG string.
pub fn render_document_svg(
  doc: &Document,
  text_engine: &mut TextEngine,
  target: SvgTarget,
) -> Result<String, RenderError> {
  render_document_step_svg(doc, 0, text_engine, target)
}

/// Renders a specific `step_index` of a [`Document`] to a zero-`<foreignObject>` SVG string.
pub fn render_document_step_svg(
  doc: &Document,
  step_index: usize,
  text_engine: &mut TextEngine,
  target: SvgTarget,
) -> Result<String, RenderError> {
  let text_mode = match target {
    SvgTarget::Web => TextRenderMode::BrowserClean,
    SvgTarget::Raster | SvgTarget::Pdf => TextRenderMode::UsvgExact,
  };
  let layout = layout_document_step(doc, step_index, text_engine, text_mode)?;
  Ok(render_layout_svg(
    &layout,
    &doc.meta.title,
    &doc.effective_alt(),
    text_mode,
    target,
  ))
}

/// Emits a pure-vector, zero-`<foreignObject>` SVG string from a precomputed [`CardLayout`].
#[must_use]
pub fn render_layout_svg(
  layout: &CardLayout,
  title: &str,
  alt: &str,
  text_mode: TextRenderMode,
  target: SvgTarget,
) -> String {
  let mut svg = String::with_capacity(16 * 1024);
  let w = layout.canvas_width;
  let h = layout.canvas_height;
  let theme = &layout.theme;
  let card = layout.card_rect;
  let radius = 12.0f32;

  // Enforce pure-vector shadow degradation on PDF targets (0 raster XObjects).
  let effective_shadow = match (layout.theme_config.shadow, target) {
    (ShadowStyle::Blur, SvgTarget::Pdf) => ShadowStyle::Layered,
    (other, _) => other,
  };

  let _ = write!(
    svg,
    r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.0}" height="{h:.0}" viewBox="0 0 {w:.1} {h:.1}" role="img" aria-label="{}">"##,
    escape_xml(title)
  );
  svg.push('\n');
  let _ = writeln!(svg, "  <title>{}</title>", escape_xml(title));
  let _ = writeln!(svg, "  <desc>{}</desc>", escape_xml(alt));

  // <defs>: card clipPath + optional gradient backdrop + optional blur filter (non-PDF only).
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

  // Optional outer wallpaper (`canvas.backdrop` linearGradient or solid `canvas_bg`).
  emit_canvas_background(
    &mut svg,
    w,
    h,
    layout.transparent,
    layout.backdrop.as_ref(),
    theme,
  );

  // Optional outer title + subtitle header (when canvas is opaque).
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

  // Pure-vector layered shadow (default & PDF-safe) behind card frame.
  if effective_shadow == ShadowStyle::Layered {
    emit_layered_shadow(&mut svg, card, radius, theme, layout.backdrop.is_some());
  }

  // Card surface container.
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

  let gutter_font = layout.gutter_font_family(text_mode);

  // Clipped inner card content (cover slide OR chrome + embedded header + panes + terminal).
  svg.push_str("  <g clip-path=\"url(#card-clip)\">\n");
  if let Some(ref cov) = layout.cover {
    emit_cover(&mut svg, cov, theme, text_mode);
    if let Some(ref pb) = layout.progress_badge
      && pb.in_card
    {
      emit_progress_badge(&mut svg, pb, theme, 1.0, text_mode);
    }
  } else {
    emit_chrome(&mut svg, &layout.chrome, theme, gutter_font, text_mode);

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

    for (idx, pane) in layout.panes.iter().enumerate() {
      emit_pane(
        &mut svg,
        pane,
        theme,
        gutter_font,
        layout.theme_config.ligatures,
        text_mode,
        target,
      );
      // Split divider line between panes.
      if idx == 0 && layout.panes.len() == 2 {
        match layout.split_layout {
          Some(SplitLayout::Horizontal) => {
            let dx = pane.rect.right();
            let _ = writeln!(
              svg,
              r##"    <line x1="{dx:.1}" y1="{:.1}" x2="{dx:.1}" y2="{:.1}" stroke="{}" stroke-width="1"/>"##,
              pane.rect.y,
              pane.rect.bottom(),
              theme.border.to_hex()
            );
          }
          Some(SplitLayout::Vertical) => {
            let dy = pane.rect.bottom();
            let _ = writeln!(
              svg,
              r##"    <line x1="{:.1}" y1="{dy:.1}" x2="{:.1}" y2="{dy:.1}" stroke="{}" stroke-width="1"/>"##,
              pane.rect.x,
              pane.rect.right(),
              theme.border.to_hex()
            );
          }
          None => {}
        }
      }
    }

    if let Some(ref vis) = layout.visual {
      crate::visual::emit_visual_panel(&mut svg, vis, theme, 1.0, None, text_mode);
    }

    if let Some(ref term) = layout.terminal {
      emit_terminal(
        &mut svg,
        term,
        theme,
        layout.theme_config.ligatures,
        text_mode,
      );
    }
  }
  svg.push_str("  </g>\n");

  // Popout focus overlays rendered above clipped card surface so their elevated shadow stands out cleanly.
  for pane in &layout.panes {
    for fg in &pane.focus_groups {
      if fg.mode == FocusMode::Popout {
        emit_popout_overlay(
          &mut svg,
          pane,
          fg,
          theme,
          gutter_font,
          layout.theme_config.ligatures,
          text_mode,
        );
      }
    }
  }

  // Crisp outer 1px card border above inner content.
  let _ = writeln!(
    svg,
    r##"  <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{radius:.1}" ry="{radius:.1}" fill="none" stroke="{}" stroke-width="1.2"/>"##,
    card.x,
    card.y,
    card.w,
    card.h,
    theme.border.to_hex()
  );

  // Optional bottom caption.
  if let Some(ref cap) = layout.caption {
    svg.push_str("  <g id=\"caption\">\n");
    emit_text_runs(
      &mut svg, &cap.runs, cap.x, cap.y, 1.0, true, text_mode, "    ",
    );
    svg.push_str("  </g>\n");
  }

  // Optional creator attribution watermark (right-aligned footer).
  if let Some(ref wm) = layout.watermark {
    svg.push_str("  <g id=\"watermark\" opacity=\"0.88\">\n");
    emit_text_runs(&mut svg, &wm.runs, wm.x, wm.y, 1.0, true, text_mode, "    ");
    svg.push_str("  </g>\n");
  }

  svg.push_str("</svg>\n");
  svg
}

pub(crate) fn emit_backdrop_defs(svg: &mut String, backdrop: Option<&ResolvedBackdrop>) {
  let Some(bd) = backdrop else {
    return;
  };
  let (x1, y1, x2, y2) = bd.svg_endpoints();
  let _ = writeln!(
    svg,
    r##"    <linearGradient id="canvas-backdrop-grad" x1="{x1:.1}%" y1="{y1:.1}%" x2="{x2:.1}%" y2="{y2:.1}%">"##
  );
  for stop in &bd.stops {
    let _ = writeln!(
      svg,
      r##"      <stop offset="{:.1}%" stop-color="{}"/>"##,
      stop.offset_pct,
      stop.color.to_hex()
    );
  }
  svg.push_str("    </linearGradient>\n");
}

pub(crate) fn emit_canvas_background(
  svg: &mut String,
  w: f32,
  h: f32,
  transparent: bool,
  backdrop: Option<&ResolvedBackdrop>,
  theme: &ResolvedTheme,
) {
  if let Some(bd) = backdrop {
    if bd.radius > 0.05 {
      let _ = writeln!(
        svg,
        r##"  <rect id="canvas-backdrop" x="0" y="0" width="{w:.1}" height="{h:.1}" rx="{:.1}" ry="{:.1}" fill="url(#canvas-backdrop-grad)"/>"##,
        bd.radius, bd.radius
      );
    } else {
      let _ = writeln!(
        svg,
        r##"  <rect id="canvas-backdrop" x="0" y="0" width="{w:.1}" height="{h:.1}" fill="url(#canvas-backdrop-grad)"/>"##
      );
    }
  } else if !transparent {
    let _ = writeln!(
      svg,
      r##"  <rect id="canvas-backdrop" x="0" y="0" width="{w:.1}" height="{h:.1}" fill="{}"/>"##,
      theme.canvas_bg.to_hex()
    );
  }
}

pub(crate) fn emit_layered_shadow(
  svg: &mut String,
  rect: Rect,
  radius: f32,
  theme: &ResolvedTheme,
  on_backdrop: bool,
) {
  let layers: &[(f32, f32, f32, f32)] = if theme.is_light && !on_backdrop {
    // (dx, dy, expand, opacity)
    &[
      (0.0, 2.0, 1.0, 0.05),
      (0.0, 7.0, 3.0, 0.04),
      (0.0, 14.0, 6.0, 0.025),
    ]
  } else if theme.is_light {
    &[
      (0.0, 4.0, 2.0, 0.14),
      (0.0, 12.0, 5.0, 0.10),
      (0.0, 22.0, 9.0, 0.055),
    ]
  } else {
    &[
      (0.0, 3.0, 1.5, 0.16),
      (0.0, 9.0, 4.0, 0.11),
      (0.0, 18.0, 8.0, 0.06),
    ]
  };
  let color = if on_backdrop {
    "#090d16".to_string()
  } else {
    theme.shadow_color.to_hex()
  };
  svg.push_str("  <g id=\"shadow\">\n");
  for &(dx, dy, expand, opacity) in layers {
    let r = radius + expand * 0.5;
    let _ = writeln!(
      svg,
      r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{r:.1}" ry="{r:.1}" fill="{color}" fill-opacity="{opacity:.3}"/>"##,
      rect.x + dx - expand,
      rect.y + dy - expand * 0.3,
      rect.w + expand * 2.0,
      rect.h + expand * 1.4
    );
  }
  svg.push_str("  </g>\n");
}

pub(crate) fn emit_header_badges(
  svg: &mut String,
  badges: &[HeaderBadgeLayout],
  theme: &ResolvedTheme,
  opacity: f32,
  text_mode: TextRenderMode,
) {
  if badges.is_empty() || opacity <= 0.01 {
    return;
  }
  let _ = writeln!(
    svg,
    r##"    <g id="header-badges" opacity="{opacity:.3}">"##
  );
  for badge in badges {
    let r = badge.rect;
    let rx = (r.h * 0.5).min(12.0);
    let pal = theme.tone(badge.tone);
    let pill_bg = theme.callout_pill_bg(badge.tone);
    let _ = writeln!(
      svg,
      r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{rx:.1}" ry="{rx:.1}" fill="{}" stroke="{}" stroke-opacity="0.52" stroke-width="1"/>"##,
      r.x,
      r.y,
      r.w,
      r.h,
      pill_bg.to_hex(),
      pal.stroke.to_hex()
    );
    emit_text_runs(
      svg,
      &badge.runs,
      badge.text_x,
      badge.text_y,
      1.0,
      true,
      text_mode,
      "      ",
    );
  }
  svg.push_str("    </g>\n");
}

/// Emits a debugger-style pure-vector `▶` execution pointer on the active row (`cursor`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_execution_cursor(
  svg: &mut String,
  pane_x: f32,
  pane_w: f32,
  row_y: f32,
  row_h: f32,
  has_focus_bar: bool,
  theme: &ResolvedTheme,
  opacity: f32,
) {
  if opacity <= 0.01 {
    return;
  }
  let accent = crate::visual::cursor_accent_color(theme);
  let fill_hex = accent.to_hex();
  let _ = writeln!(
    svg,
    r##"    <g class="execution-cursor" opacity="{opacity:.3}">"##
  );
  // Subtle full-row active tint when not already inside a focus group.
  if !has_focus_bar {
    let _ = writeln!(
      svg,
      r##"      <rect x="{:.1}" y="{row_y:.1}" width="{:.1}" height="{row_h:.1}" fill="{fill_hex}" fill-opacity="{:.3}"/>"##,
      pane_x + 4.0,
      (pane_w - 8.0).max(20.0),
      if theme.is_light { 0.08 } else { 0.12 }
    );
  }
  // Crisp pure-vector right-pointing triangle (`▶`) centered vertically in the cursor gutter slot.
  let cy = row_y + row_h * 0.5;
  let left_x = pane_x + 12.5;
  let tip_x = left_x + 8.5;
  let half_h = (row_h * 0.22).clamp(4.2, 6.2);
  let _ = writeln!(
    svg,
    r##"      <polygon points="{left_x:.1},{:.1} {tip_x:.1},{cy:.1} {left_x:.1},{:.1}" fill="{fill_hex}"/>"##,
    cy - half_h,
    cy + half_h
  );
  svg.push_str("    </g>\n");
}

pub(crate) fn emit_progress_badge(
  svg: &mut String,
  badge: &ProgressBadgeLayout,
  theme: &ResolvedTheme,
  opacity: f32,
  text_mode: TextRenderMode,
) {
  if opacity <= 0.01 {
    return;
  }
  let r = badge.rect;
  let rx = (r.h * 0.5).min(14.0);
  let pal = theme.tone(badge.tone);
  let _ = writeln!(
    svg,
    r##"    <g id="progress-badge" opacity="{opacity:.3}">"##
  );
  if badge.in_card {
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
  emit_text_runs(
    svg,
    &badge.runs,
    badge.text_x,
    badge.text_y,
    1.0,
    true,
    text_mode,
    "      ",
  );
  svg.push_str("    </g>\n");
}

pub(crate) fn emit_cover(
  svg: &mut String,
  cover: &CoverLayout,
  theme: &ResolvedTheme,
  text_mode: TextRenderMode,
) {
  let pal = theme.tone(cover.tone);
  svg.push_str("    <g id=\"cover-slide\">\n");
  // Crisp top accent bar spanning the cover card edge.
  let bar = cover.accent_bar_rect;
  let _ = writeln!(
    svg,
    r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}"/>"##,
    bar.x,
    bar.y,
    bar.w,
    bar.h,
    pal.stroke.to_hex()
  );

  // Optional eyebrow series badge.
  if let Some(er) = cover.eyebrow_rect {
    let rx = (er.h * 0.5).min(16.0);
    let _ = writeln!(
      svg,
      r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{rx:.1}" ry="{rx:.1}" fill="{}" fill-opacity="{:.3}" stroke="{}" stroke-opacity="0.55" stroke-width="1.1"/>"##,
      er.x,
      er.y,
      er.w,
      er.h,
      pal.fill.to_hex(),
      (pal.fill_opacity * 1.15).clamp(0.12, 0.22),
      pal.stroke.to_hex()
    );
    emit_text_runs(
      svg,
      &cover.eyebrow_runs,
      cover.eyebrow_x,
      cover.eyebrow_y,
      1.0,
      true,
      text_mode,
      "      ",
    );
  }

  // Hero display headline lines.
  for (ty, runs) in &cover.title_lines {
    emit_text_runs(
      svg,
      runs,
      cover.title_x,
      *ty,
      1.0,
      true,
      text_mode,
      "      ",
    );
  }

  // Short accent divider bar.
  let div = cover.divider_rect;
  let _ = writeln!(
    svg,
    r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="2" fill="{}"/>"##,
    div.x,
    div.y,
    div.w,
    div.h,
    pal.stroke.to_hex()
  );

  // Optional supporting subtitle lines.
  for (sy, runs) in &cover.subtitle_lines {
    emit_text_runs(
      svg,
      runs,
      cover.subtitle_x,
      *sy,
      1.0,
      true,
      text_mode,
      "      ",
    );
  }

  // Optional wrapped topic tag pills.
  let tag_fill = if theme.is_light {
    theme.fold_bg.to_hex()
  } else {
    theme.chrome_bg.to_hex()
  };
  for tag in &cover.tags {
    let tr = tag.rect;
    let _ = writeln!(
      svg,
      r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="8" ry="8" fill="{tag_fill}" stroke="{}" stroke-width="1"/>"##,
      tr.x,
      tr.y,
      tr.w,
      tr.h,
      theme.border.to_hex()
    );
    emit_text_runs(
      svg, &tag.runs, tag.text_x, tag.text_y, 1.0, true, text_mode, "      ",
    );
  }
  svg.push_str("    </g>\n");
}

pub(crate) fn emit_chrome(
  svg: &mut String,
  chrome: &crate::layout::ChromeLayout,
  theme: &ResolvedTheme,
  code_font: &str,
  text_mode: TextRenderMode,
) {
  if chrome.style == ChromeStyle::None || chrome.rect.h <= 0.0 {
    return;
  }
  let r = chrome.rect;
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

  match chrome.style {
    ChromeStyle::Macos | ChromeStyle::Tabs => {
      let cy = r.y + r.h * 0.5;
      let dots = [
        (r.x + 20.0, "#ff5f56"),
        (r.x + 38.0, "#ffbd2e"),
        (r.x + 56.0, "#27c93f"),
      ];
      for (cx, fill) in dots {
        let _ = writeln!(
          svg,
          r##"    <circle cx="{cx:.1}" cy="{cy:.1}" r="5.5" fill="{fill}"/>"##
        );
      }
    }
    ChromeStyle::Terminal => {
      let cy = r.y + r.h * 0.5 + 4.5;
      let _ = writeln!(
        svg,
        r##"    <text x="{:.1}" y="{cy:.1}" font-family="{}" font-size="13" font-weight="700" fill="{}">&gt;_</text>"##,
        r.x + 14.0,
        escape_xml(code_font),
        theme.tone(Tone::Success).stroke.to_hex()
      );
    }
    ChromeStyle::Minimal | ChromeStyle::None => {}
  }

  if !chrome.tabs.is_empty() {
    emit_chrome_tabs(svg, &chrome.tabs, theme, None, text_mode);
  } else if !chrome.filename_runs.is_empty() {
    emit_text_runs(
      svg,
      &chrome.filename_runs,
      chrome.filename_x,
      chrome.filename_y,
      1.0,
      true,
      text_mode,
      "    ",
    );
  }

  if let Some(lr) = chrome.language_rect {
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
      &chrome.language_runs,
      lr.x + 8.0,
      chrome.language_y,
      1.0,
      true,
      text_mode,
      "    ",
    );
  }
}

/// Emits multi-file IDE tabs inside the chrome bar. When `sliding_active` is `Some(rect)`,
/// draws the active tab surface & accent bar at that interpolated rect (for Magic Move tab glides).
pub(crate) fn emit_chrome_tabs(
  svg: &mut String,
  tabs: &[crate::layout::ChromeTabLayout],
  theme: &ResolvedTheme,
  sliding_active: Option<Rect>,
  text_mode: TextRenderMode,
) {
  let active_bg = theme.card_bg.to_hex();
  let accent = theme.tone(Tone::Accent).stroke.to_hex();
  let border = theme.border.to_hex();

  svg.push_str("    <g id=\"chrome-tabs\">\n");
  if let Some(tr) = sliding_active {
    let _ = writeln!(
      svg,
      r##"      <rect class="chrome-tab-active" x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" ry="6" fill="{active_bg}" stroke="{border}" stroke-width="0.9"/>"##,
      tr.x, tr.y, tr.w, tr.h
    );
    let _ = writeln!(
      svg,
      r##"      <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{active_bg}" stroke-width="2.0"/>"##,
      tr.x + 1.0,
      tr.bottom(),
      tr.right() - 1.0,
      tr.bottom()
    );
    let _ = writeln!(
      svg,
      r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="2.5" rx="1.2" fill="{accent}"/>"##,
      tr.x + 4.0,
      tr.y + 0.5,
      (tr.w - 8.0).max(8.0)
    );
  }

  for tab in tabs {
    let tr = tab.rect;
    if sliding_active.is_none() && tab.active {
      let _ = writeln!(
        svg,
        r##"      <rect class="chrome-tab-active" x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" ry="6" fill="{active_bg}" stroke="{border}" stroke-width="0.9"/>"##,
        tr.x, tr.y, tr.w, tr.h
      );
      let _ = writeln!(
        svg,
        r##"      <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{active_bg}" stroke-width="2.0"/>"##,
        tr.x + 1.0,
        tr.bottom(),
        tr.right() - 1.0,
        tr.bottom()
      );
      let _ = writeln!(
        svg,
        r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="2.5" rx="1.2" fill="{accent}"/>"##,
        tr.x + 4.0,
        tr.y + 0.5,
        (tr.w - 8.0).max(8.0)
      );
    }
    let op = if tab.active || sliding_active.is_some() {
      1.0
    } else {
      0.82
    };
    emit_text_runs(
      svg, &tab.runs, tab.text_x, tab.text_y, op, true, text_mode, "      ",
    );
  }
  svg.push_str("    </g>\n");
}

fn emit_pane(
  svg: &mut String,
  pane: &PaneLayout,
  theme: &ResolvedTheme,
  code_font: &str,
  ligatures: bool,
  text_mode: TextRenderMode,
  target: SvgTarget,
) {
  // Optional split pane header strip.
  if let Some(ref ph) = pane.header {
    let pal = theme.tone(ph.tone);
    let _ = writeln!(
      svg,
      r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}" fill-opacity="{:.3}"/>"##,
      ph.rect.x,
      ph.rect.y,
      ph.rect.w,
      ph.rect.h,
      pal.fill.to_hex(),
      (pal.fill_opacity * 0.9).min(0.18)
    );
    let _ = writeln!(
      svg,
      r##"    <rect x="{:.1}" y="{:.1}" width="3.5" height="{:.1}" fill="{}"/>"##,
      ph.rect.x,
      ph.rect.y,
      ph.rect.h,
      pal.stroke.to_hex()
    );
    let _ = writeln!(
      svg,
      r##"    <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{}" stroke-width="1"/>"##,
      ph.rect.x,
      ph.rect.bottom(),
      ph.rect.right(),
      ph.rect.bottom(),
      theme.border.to_hex()
    );
    emit_text_runs(
      svg, &ph.runs, ph.text_x, ph.text_y, 1.0, true, text_mode, "    ",
    );
    if !ph.filename_runs.is_empty() {
      emit_text_runs(
        svg,
        &ph.filename_runs,
        ph.filename_x,
        ph.text_y,
        0.85,
        true,
        text_mode,
        "    ",
      );
    }
  }

  // Pass 1: Row backgrounds (diff full-row tint + intraline word-diff highlight pills).
  for row in &pane.rows {
    if let PaneRow::Code(c) = row {
      emit_code_row_backgrounds(svg, pane, c, theme);
    }
  }

  // Pass 2: Focus group bands / boxes (behind text).
  for fg in &pane.focus_groups {
    if fg.mode != FocusMode::Popout {
      emit_focus_group_chrome(svg, fg, theme, text_mode);
    }
  }

  // Pass 2b: Debugger-style `▶` execution cursor (`cursor`).
  if let Some(cursor_idx) = pane.cursor_line
    && let Some(PaneRow::Code(row)) = pane.rows.iter().find(
      |r| matches!(r, PaneRow::Code(c) if c.source_line_idx == cursor_idx && !c.is_continuation),
    )
  {
    let is_popout = row.focus_group_idx.is_some_and(|gi| {
      pane
        .focus_groups
        .get(gi)
        .is_some_and(|fg| fg.mode == FocusMode::Popout)
    });
    if !is_popout {
      emit_execution_cursor(
        svg,
        pane.rect.x,
        pane.rect.w,
        row.y,
        row.height,
        row.focus_group_idx.is_some(),
        theme,
        1.0,
      );
    }
  }

  // Pass 3: Code text, line numbers, fold bands, and inline callout rows.
  for row in &pane.rows {
    match row {
      PaneRow::Code(c) => {
        let is_popout = c.focus_group_idx.is_some_and(|gi| {
          pane
            .focus_groups
            .get(gi)
            .is_some_and(|fg| fg.mode == FocusMode::Popout)
        });
        if !is_popout {
          emit_code_row_text(svg, pane, c, theme, code_font, ligatures, text_mode, target);
        }
      }
      PaneRow::Fold(f) => emit_fold_row(svg, pane, f, theme, text_mode),
      PaneRow::InlineCallout(ic) => emit_inline_callout(svg, ic, theme, text_mode),
    }
  }

  // Pass 3b: Execution-trace value lenses (`values` / Live Value Lens).
  for vl in &pane.value_lenses {
    let is_popout = pane.rows.iter().any(|r| {
      matches!(
        r,
        PaneRow::Code(c)
          if c.source_line_idx == vl.source_line_idx
            && c.focus_group_idx.is_some_and(|gi| {
              pane
                .focus_groups
                .get(gi)
                .is_some_and(|fg| fg.mode == FocusMode::Popout)
            })
      )
    });
    if !is_popout {
      emit_value_lens(svg, vl, theme, 1.0, None, text_mode);
    }
  }

  // Pass 4: Right-margin side callouts with orthogonal connector lines.
  for sc in &pane.side_callouts {
    emit_side_callout(svg, sc, theme, text_mode);
  }
}

/// Emits one execution-trace value capsule (`Live Value Lens`), with optional pure-vector
/// `pulse_ring` (`0.0..=1.0`) halo animation when `changed: true`.
pub(crate) fn emit_value_lens(
  svg: &mut String,
  vl: &ValueLensLayout,
  theme: &ResolvedTheme,
  opacity: f32,
  pulse_ring: Option<f32>,
  text_mode: TextRenderMode,
) {
  if opacity <= 0.01 {
    return;
  }
  let pal = theme.tone(vl.tone);
  let r = vl.rect;
  let fill_op = if vl.changed {
    (pal.fill_opacity * 1.45).clamp(0.14, 0.28)
  } else {
    (pal.fill_opacity * 0.95).clamp(0.09, 0.20)
  };
  let stroke_op = if vl.changed { 0.92 } else { 0.45 };
  let stroke_w = if vl.changed { 1.4 } else { 1.0 };

  let _ = writeln!(
    svg,
    r##"    <g class="value-lens" opacity="{opacity:.3}">"##
  );
  if let Some((x1, cy, x2)) = vl.connector {
    let _ = writeln!(
      svg,
      r##"      <line x1="{x1:.1}" y1="{cy:.1}" x2="{x2:.1}" y2="{cy:.1}" stroke="{}" stroke-opacity="0.38" stroke-width="1" stroke-dasharray="2,2"/>"##,
      pal.stroke.to_hex()
    );
  }
  if let Some(u) = pulse_ring
    && vl.changed
  {
    let clamped = u.clamp(0.0, 1.0);
    let expand = 1.5 + clamped * 6.5;
    let ring_op = ((1.0 - clamped) * 0.82).max(0.0);
    if ring_op > 0.01 {
      let _ = writeln!(
        svg,
        r##"      <rect class="value-lens-pulse" x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" ry="{:.1}" fill="none" stroke="{}" stroke-opacity="{ring_op:.3}" stroke-width="1.6"/>"##,
        r.x - expand,
        r.y - expand * 0.65,
        r.w + expand * 2.0,
        r.h + expand * 1.3,
        6.0 + expand * 0.4,
        6.0 + expand * 0.4,
        pal.stroke.to_hex()
      );
    }
  }
  let _ = writeln!(
    svg,
    r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" ry="6" fill="{}" fill-opacity="{fill_op:.3}" stroke="{}" stroke-opacity="{stroke_op:.2}" stroke-width="{stroke_w:.1}"/>"##,
    r.x,
    r.y,
    r.w,
    r.h,
    pal.fill.to_hex(),
    pal.stroke.to_hex()
  );
  if vl.changed {
    let cx = r.x + 11.0;
    let cy = r.y + r.h * 0.5;
    let _ = writeln!(
      svg,
      r##"      <circle cx="{cx:.1}" cy="{cy:.1}" r="3.2" fill="{}"/>"##,
      pal.stroke.to_hex()
    );
  }
  emit_text_runs(
    svg, &vl.runs, vl.text_x, vl.text_y, 1.0, false, text_mode, "      ",
  );
  svg.push_str("    </g>\n");
}

fn emit_code_row_backgrounds(
  svg: &mut String,
  pane: &PaneLayout,
  row: &CodeRowLayout,
  theme: &ResolvedTheme,
) {
  if let Some(dk) = row.diff_kind {
    let (row_bg, word_bg) = match dk {
      DiffLineKind::Added => (theme.diff_added_bg, theme.diff_added_word_bg),
      DiffLineKind::Removed => (theme.diff_removed_bg, theme.diff_removed_word_bg),
      DiffLineKind::Modified => (theme.diff_modified_bg, theme.diff_modified_bg),
      DiffLineKind::Context => return,
    };
    let _ = writeln!(
      svg,
      r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}"/>"##,
      pane.rect.x,
      row.y,
      pane.rect.w,
      row.height,
      row_bg.to_hex()
    );
    for &(wx, ww) in &row.word_highlights {
      let _ = writeln!(
        svg,
        r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="3" fill="{}"/>"##,
        wx - 1.5,
        row.y + 2.0,
        ww + 3.0,
        (row.height - 4.0).max(10.0),
        word_bg.to_hex()
      );
    }
  }
}

pub(crate) fn emit_focus_group_chrome(
  svg: &mut String,
  fg: &FocusGroupLayout,
  theme: &ResolvedTheme,
  text_mode: TextRenderMode,
) {
  let pal = theme.tone(fg.tone);
  let r = fg.rect;
  match fg.mode {
    FocusMode::Spotlight | FocusMode::Band => {
      let _ = writeln!(
        svg,
        r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="4" fill="{}" fill-opacity="{:.3}"/>"##,
        r.x,
        r.y,
        r.w,
        r.h,
        pal.fill.to_hex(),
        pal.fill_opacity
      );
      let _ = writeln!(
        svg,
        r##"    <rect x="{:.1}" y="{:.1}" width="4" height="{:.1}" rx="2" fill="{}"/>"##,
        r.x,
        r.y,
        r.h,
        pal.stroke.to_hex()
      );
    }
    FocusMode::Box => {
      let _ = writeln!(
        svg,
        r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="7" fill="{}" fill-opacity="{:.3}" stroke="{}" stroke-width="1.6"/>"##,
        r.x + 2.0,
        r.y,
        (r.w - 4.0).max(20.0),
        r.h,
        pal.fill.to_hex(),
        pal.fill_opacity * 0.75,
        pal.stroke.to_hex()
      );
    }
    FocusMode::Popout => {}
  }

  emit_focus_badge(svg, fg, theme, text_mode);
}

pub(crate) fn emit_focus_badge(
  svg: &mut String,
  fg: &FocusGroupLayout,
  theme: &ResolvedTheme,
  text_mode: TextRenderMode,
) {
  if let Some(br) = fg.badge_rect {
    let pal = theme.tone(fg.tone);
    let _ = writeln!(
      svg,
      r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{}"/>"##,
      br.x,
      br.y,
      br.w,
      br.h,
      br.h * 0.5,
      pal.badge_bg.to_hex()
    );
    let text_w: f32 = fg.badge_runs.iter().map(|r| r.width).sum();
    let tx = br.x + (br.w - text_w) * 0.5;
    emit_text_runs(
      svg,
      &fg.badge_runs,
      tx,
      fg.badge_y,
      1.0,
      true,
      text_mode,
      "    ",
    );
  }
}

#[allow(clippy::too_many_arguments)]
fn emit_popout_overlay(
  svg: &mut String,
  pane: &PaneLayout,
  fg: &FocusGroupLayout,
  theme: &ResolvedTheme,
  code_font: &str,
  ligatures: bool,
  text_mode: TextRenderMode,
) {
  let pal = theme.tone(fg.tone);
  let base = fg.rect;
  let expand_x = 10.0;
  let expand_y = 4.0;
  let pr = Rect::new(
    base.x - expand_x,
    base.y - expand_y,
    base.w + expand_x * 2.0,
    base.h + expand_y * 2.0,
  );

  // Elevated pure-vector soft shadow under the popped-out code block.
  let shadow_hex = theme.shadow_color.to_hex();
  for &(dy, spread, op) in &[(4.0, 2.0, 0.22), (10.0, 5.0, 0.14)] {
    let _ = writeln!(
      svg,
      r##"  <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="10" fill="{shadow_hex}" fill-opacity="{op:.2}"/>"##,
      pr.x - spread,
      pr.y + dy,
      pr.w + spread * 2.0,
      pr.h + spread * 0.8
    );
  }

  // Popout card body with crisp luminous tone border.
  let _ = writeln!(
    svg,
    r##"  <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="8" fill="{}"/>"##,
    pr.x,
    pr.y,
    pr.w,
    pr.h,
    theme.card_bg.to_hex()
  );
  let _ = writeln!(
    svg,
    r##"  <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="8" fill="{}" fill-opacity="{:.3}" stroke="{}" stroke-width="2"/>"##,
    pr.x,
    pr.y,
    pr.w,
    pr.h,
    pal.fill.to_hex(),
    pal.fill_opacity * 1.15,
    pal.stroke.to_hex()
  );
  let _ = writeln!(
    svg,
    r##"  <rect x="{:.1}" y="{:.1}" width="5" height="{:.1}" rx="2.5" fill="{}"/>"##,
    pr.x + 1.0,
    pr.y + 1.0,
    (pr.h - 2.0).max(10.0),
    pal.stroke.to_hex()
  );

  // Re-emit the popped-out code rows cleanly on top at full 1.0 opacity.
  for row in &pane.rows {
    if let PaneRow::Code(c) = row
      && c.focus_group_idx == Some(fg.item_index)
    {
      if pane.cursor_line == Some(c.source_line_idx) && !c.is_continuation {
        emit_execution_cursor(
          svg,
          pane.rect.x,
          pane.rect.w,
          c.y,
          c.height,
          true,
          theme,
          1.0,
        );
      }
      emit_code_row_text(
        svg,
        pane,
        c,
        theme,
        code_font,
        ligatures,
        text_mode,
        SvgTarget::Raster,
      );
    }
  }
  for vl in &pane.value_lenses {
    if pane.rows.iter().any(|r| {
      matches!(
        r,
        PaneRow::Code(c)
          if c.source_line_idx == vl.source_line_idx && c.focus_group_idx == Some(fg.item_index)
      )
    }) {
      emit_value_lens(svg, vl, theme, 1.0, None, text_mode);
    }
  }
  emit_focus_badge(svg, fg, theme, text_mode);
}

#[allow(clippy::too_many_arguments)]
fn emit_code_row_text(
  svg: &mut String,
  pane: &PaneLayout,
  row: &CodeRowLayout,
  theme: &ResolvedTheme,
  code_font: &str,
  ligatures: bool,
  text_mode: TextRenderMode,
  target: SvgTarget,
) {
  let escaped_font = escape_xml(code_font);
  // On light-theme PDF targets, clamp dimmed opacity floor to >= 0.55 for clean printing.
  let opacity = if target == SvgTarget::Pdf && theme.is_light && row.opacity < 0.99 {
    row.opacity.max(0.55)
  } else {
    row.opacity
  };

  // Gutter line numbers & diff sign.
  if pane.show_line_numbers && !row.is_continuation {
    let g_font_size = (pane.font_size * 0.85).clamp(10.0, pane.font_size);
    let g_color = theme.gutter_fg.to_hex();
    let op_attr = if opacity < 0.99 {
      format!(r##" fill-opacity="{opacity:.2}""##)
    } else {
      String::new()
    };

    if pane.is_diff_pane {
      let col_w = (pane.gutter_width - 32.0) * 0.5;
      if let Some(old_n) = row.old_line_no {
        let _ = writeln!(
          svg,
          r##"    <text x="{:.1}" y="{:.1}" text-anchor="end" font-family="{escaped_font}" font-size="{g_font_size:.1}" fill="{g_color}"{op_attr}>{old_n}</text>"##,
          pane.gutter_x + col_w,
          row.baseline_y
        );
      }
      if let Some(new_n) = row.display_line_no {
        let _ = writeln!(
          svg,
          r##"    <text x="{:.1}" y="{:.1}" text-anchor="end" font-family="{escaped_font}" font-size="{g_font_size:.1}" fill="{g_color}"{op_attr}>{new_n}</text>"##,
          pane.gutter_x + col_w * 2.0 + 8.0,
          row.baseline_y
        );
      }
    } else if let Some(line_n) = row.display_line_no {
      let num_right = pane.gutter_x + pane.gutter_width
        - if pane.code_x - (pane.gutter_x + pane.gutter_width) <= 8.0 {
          8.0
        } else {
          18.0
        };
      let _ = writeln!(
        svg,
        r##"    <text x="{num_right:.1}" y="{:.1}" text-anchor="end" font-family="{escaped_font}" font-size="{g_font_size:.1}" fill="{g_color}"{op_attr}>{line_n}</text>"##,
        row.baseline_y
      );
    }
  }

  // Diff gutter marker (+ / - / ~).
  if !row.is_continuation
    && let Some(dk) = row.diff_kind
  {
    let (sym, col) = match dk {
      DiffLineKind::Added => ("+", theme.diff_added_fg),
      DiffLineKind::Removed => ("-", theme.diff_removed_fg),
      DiffLineKind::Modified => ("~", theme.diff_modified_fg),
      DiffLineKind::Context => ("", theme.gutter_fg),
    };
    if !sym.is_empty() {
      let sx = pane.code_x - 19.0;
      let _ = writeln!(
        svg,
        r##"    <text x="{sx:.1}" y="{:.1}" font-family="{escaped_font}" font-size="{:.1}" font-weight="700" fill="{}">{sym}</text>"##,
        row.baseline_y,
        pane.font_size * 0.92,
        col.to_hex()
      );
    }
  }

  // Highlighted code spans.
  emit_text_runs(
    svg,
    &row.runs,
    pane.code_x,
    row.baseline_y,
    opacity,
    ligatures,
    text_mode,
    "    ",
  );
}

fn emit_fold_row(
  svg: &mut String,
  pane: &PaneLayout,
  fold: &FoldRowLayout,
  theme: &ResolvedTheme,
  text_mode: TextRenderMode,
) {
  let mid_y = fold.y + fold.height * 0.5;
  let _ = writeln!(
    svg,
    r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}" fill-opacity="0.65"/>"##,
    pane.rect.x,
    fold.y,
    pane.rect.w,
    fold.height,
    theme.fold_bg.to_hex()
  );
  let _ = writeln!(
    svg,
    r##"    <line x1="{:.1}" y1="{mid_y:.1}" x2="{:.1}" y2="{mid_y:.1}" stroke="{}" stroke-width="1" stroke-dasharray="4 4" stroke-opacity="0.5"/>"##,
    pane.rect.x + 12.0,
    pane.rect.right() - 12.0,
    theme.border.to_hex()
  );
  let text_w: f32 = fold.runs.iter().map(|r| r.width).sum();
  let pill_w = text_w + 18.0;
  let pill_h = (fold.height - 4.0).max(16.0);
  let pill_x = fold.text_x - 6.0;
  let pill_y = fold.y + (fold.height - pill_h) * 0.5;
  let _ = writeln!(
    svg,
    r##"    <rect x="{pill_x:.1}" y="{pill_y:.1}" width="{pill_w:.1}" height="{pill_h:.1}" rx="6" fill="{}"/>"##,
    theme.fold_bg.to_hex()
  );
  emit_text_runs(
    svg,
    &fold.runs,
    pill_x + 9.0,
    fold.baseline_y,
    1.0,
    true,
    text_mode,
    "    ",
  );
}

pub(crate) fn emit_inline_callout(
  svg: &mut String,
  ic: &InlineCalloutRowLayout,
  theme: &ResolvedTheme,
  text_mode: TextRenderMode,
) {
  let pal = theme.tone(ic.tone);
  let stroke = pal.stroke.to_hex();
  let pill = ic.pill_rect;
  let entity_kind = if ic.is_annotation {
    "annotation"
  } else {
    "focus-label"
  };

  // Underline matched token on the code row directly above for annotations (stays anchored to code).
  if ic.is_annotation {
    let uy = ic.anchor_row_y + ic.anchor_row_h - 3.0;
    let _ = writeln!(
      svg,
      r##"    <line x1="{:.1}" y1="{uy:.1}" x2="{:.1}" y2="{uy:.1}" stroke="{stroke}" stroke-width="2" stroke-linecap="round"/>"##,
      ic.anchor_x,
      ic.anchor_x + ic.anchor_w
    );
  }

  let _ = writeln!(
    svg,
    r##"    <g class="codecard-callout" data-entity-kind="{entity_kind}" data-entity-id="{}" data-callout-placement="inline" data-base-x="{:.1}" data-base-y="{:.1}">"##,
    escape_xml(&ic.key),
    pill.x,
    pill.y
  );

  // Subtle upward pointer triangle connecting code target into pill top edge.
  let ptr_x = (ic.anchor_x + (ic.anchor_w * 0.5).min(24.0))
    .clamp(pill.x + 14.0, (pill.right() - 14.0).max(pill.x + 14.0));
  let ptr_y = pill.y;
  let _ = writeln!(
    svg,
    r##"      <path d="M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} Z" fill="{stroke}" fill-opacity="0.9"/>"##,
    ptr_x - 4.8,
    ptr_y + 0.5,
    ptr_x,
    ptr_y - 5.0,
    ptr_x + 4.8,
    ptr_y + 0.5
  );

  // Callout pill background & crisp border.
  let pill_bg = theme.callout_pill_bg(ic.tone);
  let _ = writeln!(
    svg,
    r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" fill="{}" stroke="{stroke}" stroke-opacity="0.78" stroke-width="1.2"/>"##,
    pill.x,
    pill.y,
    pill.w,
    pill.h,
    pill_bg.to_hex()
  );

  // Optional circled badge inside pill.
  if let Some(br) = ic.badge_rect {
    let _ = writeln!(
      svg,
      r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{}"/>"##,
      br.x,
      br.y,
      br.w,
      br.h,
      br.h * 0.5,
      pal.badge_bg.to_hex()
    );
    let bw: f32 = ic.badge_runs.iter().map(|r| r.width).sum();
    emit_text_runs(
      svg,
      &ic.badge_runs,
      br.x + (br.w - bw) * 0.5,
      ic.badge_y,
      1.0,
      true,
      text_mode,
      "      ",
    );
  }

  for (idx, line) in ic.text_lines.iter().enumerate() {
    let ly = ic.text_y + (idx as f32) * ic.line_height;
    emit_text_runs(
      svg, &line.runs, ic.text_x, ly, 1.0, true, text_mode, "      ",
    );
  }
  svg.push_str("    </g>\n");
}

pub(crate) fn emit_side_callout(
  svg: &mut String,
  sc: &SideCalloutLayout,
  theme: &ResolvedTheme,
  text_mode: TextRenderMode,
) {
  let pal = theme.tone(sc.tone);
  let stroke = pal.stroke.to_hex();
  let r = sc.box_rect;
  let entity_kind = if sc.is_annotation {
    "annotation"
  } else {
    "focus-label"
  };

  // Orthogonal leader line from code right edge to side callout box.
  let start_x = sc.code_end_x + 8.0;
  let start_y = sc.anchor_y + 12.0;
  let end_y = r.y + r.h * 0.5;
  let mid_x = (start_x + r.x) * 0.5;
  let _ = writeln!(
    svg,
    r##"    <path class="codecard-callout-leader" data-leader-for="{}" d="M {start_x:.1} {start_y:.1} L {mid_x:.1} {start_y:.1} L {mid_x:.1} {end_y:.1} L {:.1} {end_y:.1}" fill="none" stroke="{stroke}" stroke-width="1.3" stroke-opacity="0.8"/>"##,
    escape_xml(&sc.key),
    r.x
  );
  let _ = writeln!(
    svg,
    r##"    <circle cx="{start_x:.1}" cy="{start_y:.1}" r="3" fill="{stroke}"/>"##
  );

  let _ = writeln!(
    svg,
    r##"    <g class="codecard-callout" data-entity-kind="{entity_kind}" data-entity-id="{}" data-callout-placement="side" data-base-x="{:.1}" data-base-y="{:.1}">"##,
    escape_xml(&sc.key),
    r.x,
    r.y
  );

  let pill_bg = theme.callout_pill_bg(sc.tone);
  let _ = writeln!(
    svg,
    r##"      <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="6" fill="{}" stroke="{stroke}" stroke-opacity="0.8" stroke-width="1.2"/>"##,
    r.x,
    r.y,
    r.w,
    r.h,
    pill_bg.to_hex()
  );

  for (idx, line) in sc.text_lines.iter().enumerate() {
    let ly = sc.text_y + (idx as f32) * sc.line_height;
    emit_text_runs(
      svg, &line.runs, sc.text_x, ly, 1.0, true, text_mode, "      ",
    );
  }
  svg.push_str("    </g>\n");
}

pub(crate) fn emit_terminal(
  svg: &mut String,
  term: &TerminalLayout,
  theme: &ResolvedTheme,
  ligatures: bool,
  text_mode: TextRenderMode,
) {
  let r = term.rect;
  let _ = writeln!(
    svg,
    r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}"/>"##,
    r.x,
    r.y,
    r.w,
    r.h,
    theme.terminal_bg.to_hex()
  );
  let _ = writeln!(
    svg,
    r##"    <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{}" stroke-width="1"/>"##,
    r.x,
    r.y,
    r.right(),
    r.y,
    theme.border.to_hex()
  );

  if let Some(cy) = term.command_y {
    emit_text_runs(
      svg,
      &term.command_runs,
      term.command_x,
      cy,
      1.0,
      ligatures,
      text_mode,
      "    ",
    );
  }

  if let Some(eb) = term.exit_badge_rect {
    let tone = if term.exit_code == Some(0) {
      Tone::Success
    } else {
      Tone::Danger
    };
    let pal = theme.tone(tone);
    let _ = writeln!(
      svg,
      r##"    <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="10" fill="{}"/>"##,
      eb.x,
      eb.y,
      eb.w,
      eb.h,
      pal.badge_bg.to_hex()
    );
    emit_text_runs(
      svg,
      &term.exit_badge_runs,
      eb.x + 7.0,
      term.exit_badge_y,
      1.0,
      true,
      text_mode,
      "    ",
    );
  }

  for (ly, runs) in &term.output_lines {
    emit_text_runs(
      svg,
      runs,
      term.output_x,
      *ly,
      1.0,
      ligatures,
      text_mode,
      "    ",
    );
  }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_text_runs(
  svg: &mut String,
  runs: &[ShapedRun],
  origin_x: f32,
  baseline_y: f32,
  opacity: f32,
  ligatures: bool,
  text_mode: TextRenderMode,
  indent: &str,
) {
  if runs.is_empty() {
    return;
  }

  // Optional inline ANSI background rectangles behind text runs.
  for run in runs {
    if let Some(bg) = run.bg {
      let _ = writeln!(
        svg,
        r##"{indent}<rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" fill="{}"/>"##,
        origin_x + run.x,
        baseline_y - run.font_size * 0.85,
        run.width,
        run.font_size * 1.2,
        bg.to_hex()
      );
    }
  }

  let lig_attr = if !ligatures && text_mode == TextRenderMode::BrowserClean {
    r##" font-variant-ligatures="none""##
  } else {
    ""
  };
  let op_attr = if opacity < 0.99 {
    format!(r##" fill-opacity="{opacity:.2}""##)
  } else {
    String::new()
  };

  let first = &runs[0];
  let _ = write!(
    svg,
    r##"{indent}<text x="{origin_x:.2}" y="{baseline_y:.2}" font-size="{:.2}" xml:space="preserve"{lig_attr}{op_attr}>"##,
    first.font_size
  );

  for run in runs {
    let rx = origin_x + run.x;
    let x_attr = match text_mode {
      TextRenderMode::UsvgExact => format!(r##" x="{rx:.2}""##),
      TextRenderMode::BrowserClean => String::new(),
    };
    let weight_attr = if run.style.bold {
      r##" font-weight="700""##
    } else {
      ""
    };
    let style_attr = if run.style.italic {
      r##" font-style="italic""##
    } else {
      ""
    };
    let deco_attr = if run.style.underline {
      r##" text-decoration="underline""##
    } else {
      ""
    };
    let _ = write!(
      svg,
      r##"<tspan{x_attr} font-family="{}" fill="{}"{weight_attr}{style_attr}{deco_attr}>{}</tspan>"##,
      escape_xml(&run.font_family),
      run.color.to_hex(),
      escape_xml(&run.text)
    );
  }
  svg.push_str("</text>\n");
}

/// Escapes special XML characters safely for SVG attribute & text nodes.
#[must_use]
pub fn escape_xml(input: &str) -> String {
  let mut out = String::with_capacity(input.len());
  for ch in input.chars() {
    match ch {
      '&' => out.push_str("&amp;"),
      '<' => out.push_str("&lt;"),
      '>' => out.push_str("&gt;"),
      '"' => out.push_str("&quot;"),
      '\'' => out.push_str("&#39;"),
      other => out.push(other),
    }
  }
  out
}

/// Helper for color interpolation during animations (used in Stage 2).
#[must_use]
pub fn lerp_color(a: Color, b: Color, t: f32) -> Color {
  a.lerp(b, t)
}

#[cfg(all(test, feature = "bundled-fonts"))]
mod watermark_tests {
  use super::*;
  use crate::ir::{Backdrop, BackdropPreset, Document};
  use crate::layout::layout_document;

  const FIXTURE_PPT: &str = include_str!("../../tests/fixtures/ppt-tokio-mutex.codecard.yaml");
  const FIXTURE_VIDEO: &str =
    include_str!("../../tests/fixtures/video-auth-refactor.codecard.json");

  #[test]
  fn watermark_avoids_caption_collision_and_renders_zero_raster_pdf() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse ppt");
    doc.canvas.backdrop = Some(Backdrop::Preset(BackdropPreset::Aurora));
    doc.meta.watermark = Some("@codecard · github.com/codecard-rs/codecard".to_string());

    let layout = layout_document(&doc, &mut engine, TextRenderMode::UsvgExact).expect("layout");
    let cap = layout.caption.as_ref().expect("caption present");
    let wm = layout.watermark.as_ref().expect("watermark present");
    assert!(
      wm.y > cap.y || wm.x >= cap.x,
      "watermark must not collide horizontally with caption"
    );

    let svg = render_document_svg(&doc, &mut engine, SvgTarget::Web).expect("render svg");
    assert!(svg.contains(r#"<g id="watermark""#));
    assert!(svg.contains("@codecard"));

    #[cfg(feature = "export-pdf")]
    {
      let pdf = render_document_pdf(&doc, &mut engine).expect("render pdf");
      assert!(pdf.starts_with(b"%PDF-"));
      let pdf_lossy = String::from_utf8_lossy(&pdf);
      assert!(
        !pdf_lossy.contains("/Subtype /Image"),
        "PDF with gradient backdrop + watermark must stay 100% vector (0 raster XObjects)"
      );
    }

    // Also verify animated Magic Move frames preserve watermark without flickering.
    let mut vdoc = Document::parse(FIXTURE_VIDEO).expect("parse video");
    vdoc.meta.watermark = Some("@codecard · 1080p".to_string());
    let sb = crate::animate::build_storyboard(&vdoc, &mut engine, TextRenderMode::UsvgExact)
      .expect("storyboard");
    let compiled = crate::animate::CompiledStoryboard::compile(sb);
    let mid_svg = compiled.render_svg_at(3800, TextRenderMode::BrowserClean, SvgTarget::Web);
    assert!(mid_svg.contains(r#"<g id="watermark""#));
    assert!(mid_svg.contains("@codecard"));
  }
}
