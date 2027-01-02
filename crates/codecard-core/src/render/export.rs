//! Pure-Rust PNG rasterization (`resvg 0.45`) and pure-vector PDF conversion (`svg2pdf 0.13`)
//! sharing the exact same `usvg 0.45.1` tree and sandboxed [`FontBundle`].

use std::sync::Arc;

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

use crate::ir::Document;
use crate::render::{RenderError, SvgTarget, render_document_step_svg};
use crate::text::{FontBundle, TextEngine};

/// Rasterized RGBA surface produced by `resvg` (premultiplied alpha, ready for PNG or video).
#[derive(Debug, Clone)]
pub struct RenderedPixmap {
  pub width: u32,
  pub height: u32,
  /// Premultiplied RGBA8 pixels (`width * height * 4` bytes).
  pub rgba_premultiplied: Vec<u8>,
}

impl RenderedPixmap {
  /// Encodes this pixmap into PNG bytes without external dependencies.
  pub fn encode_png(&self) -> Result<Vec<u8>, RenderError> {
    let pixmap = Pixmap::from_vec(
      self.rgba_premultiplied.clone(),
      resvg::tiny_skia::IntSize::from_wh(self.width, self.height).ok_or(
        RenderError::PixmapAlloc {
          width: self.width,
          height: self.height,
        },
      )?,
    )
    .ok_or(RenderError::PixmapAlloc {
      width: self.width,
      height: self.height,
    })?;
    pixmap
      .encode_png()
      .map_err(|err| RenderError::PngEncode(err.to_string()))
  }

  /// Returns straight (unpremultiplied) RGBA8 bytes suitable for `ffmpeg -pix_fmt rgba`.
  #[must_use]
  pub fn to_straight_rgba(&self) -> Vec<u8> {
    let mut out = self.rgba_premultiplied.clone();
    unpremultiply_rgba(&mut out);
    out
  }
}

/// Converts premultiplied RGBA8 pixels (from `tiny_skia::Pixmap`) in-place to straight RGBA8
/// so transparent video compositing has zero dark edge halos.
pub fn unpremultiply_rgba(pixels: &mut [u8]) {
  for px in pixels.as_chunks_mut::<4>().0 {
    let a = px[3];
    if a == 0 {
      px[0] = 0;
      px[1] = 0;
      px[2] = 0;
    } else if a < 255 {
      let a32 = u32::from(a);
      px[0] = ((u32::from(px[0]) * 255 + a32 / 2) / a32).min(255) as u8;
      px[1] = ((u32::from(px[1]) * 255 + a32 / 2) / a32).min(255) as u8;
      px[2] = ((u32::from(px[2]) * 255 + a32 / 2) / a32).min(255) as u8;
    }
  }
}

/// Builds a sandboxed `usvg::fontdb::Database` containing ONLY fonts from `bundle`.
#[must_use]
pub fn build_usvg_fontdb(bundle: &FontBundle) -> Arc<usvg::fontdb::Database> {
  let mut db = usvg::fontdb::Database::new();
  for face in bundle.faces() {
    let cloned = Arc::clone(face);
    let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = cloned;
    db.load_font_source(usvg::fontdb::Source::Binary(shared));
  }
  db.set_monospace_family(crate::text::DEFAULT_CODE_FONT_FAMILY);
  db.set_sans_serif_family(crate::text::DEFAULT_UI_FONT_FAMILY);
  Arc::new(db)
}

/// Parses an SVG string into a `usvg::Tree` using a sandboxed font database.
pub fn parse_usvg_tree(
  svg: &str,
  fontdb: Arc<usvg::fontdb::Database>,
) -> Result<usvg::Tree, RenderError> {
  let opts = usvg::Options {
    fontdb,
    ..usvg::Options::default()
  };
  usvg::Tree::from_str(svg, &opts).map_err(|err| RenderError::Usvg(err.to_string()))
}

/// Rasterizes an SVG string at `scale` (e.g. `2.0` for Retina, `3.0` for 300 DPI PPTX).
pub fn render_svg_to_pixmap(
  svg: &str,
  bundle: &FontBundle,
  scale: f32,
) -> Result<RenderedPixmap, RenderError> {
  let fontdb = build_usvg_fontdb(bundle);
  render_svg_to_pixmap_with_fontdb(svg, fontdb, scale)
}

/// Rasterizes an SVG string using a pre-built shared `usvg::fontdb::Database` (fast path).
pub fn render_svg_to_pixmap_with_fontdb(
  svg: &str,
  fontdb: Arc<usvg::fontdb::Database>,
  scale: f32,
) -> Result<RenderedPixmap, RenderError> {
  let tree = parse_usvg_tree(svg, fontdb)?;
  let clamped_scale = scale.clamp(0.25, 8.0);
  let width = ((tree.size().width() * clamped_scale).ceil() as u32).max(1);
  let height = ((tree.size().height() * clamped_scale).ceil() as u32).max(1);

  let mut pixmap = Pixmap::new(width, height).ok_or(RenderError::PixmapAlloc { width, height })?;
  let transform = Transform::from_scale(clamped_scale, clamped_scale);
  resvg::render(&tree, transform, &mut pixmap.as_mut());

  Ok(RenderedPixmap {
    width,
    height,
    rgba_premultiplied: pixmap.take(),
  })
}

/// Rasterizes an SVG string directly to PNG bytes at `scale`.
pub fn render_svg_to_png(
  svg: &str,
  bundle: &FontBundle,
  scale: f32,
) -> Result<Vec<u8>, RenderError> {
  render_svg_to_pixmap(svg, bundle, scale)?.encode_png()
}

/// Renders a [`Document`] (or step 0 of a sequence) directly to high-DPI transparent PNG bytes.
pub fn render_document_png(
  doc: &Document,
  text_engine: &mut TextEngine,
  scale: f32,
) -> Result<Vec<u8>, RenderError> {
  render_document_step_png(doc, 0, text_engine, scale)
}

/// Renders a specific `step_index` of a [`Document`] directly to PNG bytes.
pub fn render_document_step_png(
  doc: &Document,
  step_index: usize,
  text_engine: &mut TextEngine,
  scale: f32,
) -> Result<Vec<u8>, RenderError> {
  let svg = render_document_step_svg(doc, step_index, text_engine, SvgTarget::Raster)?;
  let fontdb = text_engine.usvg_fontdb();
  render_svg_to_pixmap_with_fontdb(&svg, fontdb, scale)?.encode_png()
}

/// Converts a `UsvgExact` SVG string directly into pure-vector PDF bytes (0 raster XObjects).
#[cfg(feature = "export-pdf")]
pub fn render_svg_to_pdf(svg: &str, bundle: &FontBundle) -> Result<Vec<u8>, RenderError> {
  let fontdb = build_usvg_fontdb(bundle);
  render_svg_to_pdf_with_fontdb(svg, fontdb)
}

/// Converts a `UsvgExact` SVG string into pure-vector PDF using a cached `usvg::fontdb`.
#[cfg(feature = "export-pdf")]
pub fn render_svg_to_pdf_with_fontdb(
  svg: &str,
  fontdb: Arc<usvg::fontdb::Database>,
) -> Result<Vec<u8>, RenderError> {
  let tree = parse_usvg_tree(svg, fontdb)?;
  svg2pdf::to_pdf(
    &tree,
    svg2pdf::ConversionOptions::default(),
    svg2pdf::PageOptions::default(),
  )
  .map_err(|err| RenderError::PdfConvert(err.to_string()))
}

/// Renders a [`Document`] (or step 0 of a `sequence`) directly to pure-vector PDF bytes
/// (auto-degrading `blur` shadows to `layered` and clamping light-theme dim opacity for crisp print).
#[cfg(feature = "export-pdf")]
pub fn render_document_pdf(
  doc: &Document,
  text_engine: &mut TextEngine,
) -> Result<Vec<u8>, RenderError> {
  render_document_step_pdf(doc, 0, text_engine)
}

/// Renders a specific 0-based `step_index` of a [`Document`] directly to a single-page
/// pure-vector PDF (0 raster XObjects).
#[cfg(feature = "export-pdf")]
pub fn render_document_step_pdf(
  doc: &Document,
  step_index: usize,
  text_engine: &mut TextEngine,
) -> Result<Vec<u8>, RenderError> {
  let svg = render_document_step_svg(doc, step_index, text_engine, SvgTarget::Pdf)?;
  let fontdb = text_engine.usvg_fontdb();
  render_svg_to_pdf_with_fontdb(&svg, fontdb)
}

/// Renders every step of a `sequence` [`Document`] into one unified multi-page pure-vector PDF
/// (sharing locked font size, canvas dimensions, and gutter alignment across all pages, with
/// strictly 0 raster XObjects). Non-sequence cards return a single-page vector PDF.
#[cfg(feature = "export-pdf")]
pub fn render_document_all_steps_pdf(
  doc: &Document,
  text_engine: &mut TextEngine,
) -> Result<Vec<u8>, RenderError> {
  let step_count = match &doc.card {
    crate::ir::Card::Sequence(seq) => seq.steps.len(),
    _ => 1,
  };
  if step_count <= 1 {
    return render_document_step_pdf(doc, 0, text_engine);
  }

  let sb =
    crate::animate::build_storyboard(doc, text_engine, crate::text::TextRenderMode::UsvgExact)?;
  let fontdb = text_engine.usvg_fontdb();
  let mut page_pdfs = Vec::with_capacity(sb.steps.len());
  for idx in 0..sb.steps.len() {
    let svg = sb.render_step_svg(idx, crate::text::TextRenderMode::UsvgExact, SvgTarget::Pdf)?;
    let page_pdf = render_svg_to_pdf_with_fontdb(&svg, Arc::clone(&fontdb))?;
    page_pdfs.push(page_pdf);
  }
  crate::export::pdf::merge_vector_pdf_pages(&page_pdfs)
    .map_err(|err| RenderError::PdfConvert(err.to_string()))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ir::ShadowStyle;
  use crate::render::render_document_svg;

  const FIXTURE_PPT: &str = include_str!("../../tests/fixtures/ppt-tokio-mutex.codecard.yaml");
  const FIXTURE_PDF: &str = include_str!("../../tests/fixtures/pdf-lock-comparison.codecard.yaml");
  const FIXTURE_DIFF: &str =
    include_str!("../../tests/fixtures/diff-auth-constant-time.codecard.yaml");
  const FIXTURE_VIDEO: &str =
    include_str!("../../tests/fixtures/video-auth-refactor.codecard.json");

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn renders_all_four_golden_fixtures_to_svg_png_and_vector_pdf() {
    let mut engine = TextEngine::with_default_fonts();
    for (name, raw) in [
      ("ppt", FIXTURE_PPT),
      ("pdf", FIXTURE_PDF),
      ("diff", FIXTURE_DIFF),
      ("video", FIXTURE_VIDEO),
    ] {
      let doc = Document::parse(raw).expect("parse fixture");

      // Web SVG: zero <foreignObject>, valid root <svg>, includes <title> and <desc>.
      let web_svg = render_document_svg(&doc, &mut engine, SvgTarget::Web).expect("web svg");
      assert!(web_svg.starts_with("<svg "));
      assert!(!web_svg.contains("foreignObject"));
      assert!(web_svg.contains("<title>"));
      assert!(web_svg.contains("<desc>"));

      // 2x PNG rasterization via resvg.
      let png = render_document_png(&doc, &mut engine, 2.0).expect("2x png");
      assert!(
        png.starts_with(&[0x89, b'P', b'N', b'G']),
        "{name} invalid PNG header"
      );
      assert!(
        png.len() > 8_000,
        "{name} PNG suspiciously small: {}",
        png.len()
      );

      // Pure-vector PDF via svg2pdf: 0 raster /Subtype /Image XObjects!
      #[cfg(feature = "export-pdf")]
      let pdf = {
        let pdf = render_document_pdf(&doc, &mut engine).expect("vector pdf");
        assert!(pdf.starts_with(b"%PDF-"), "{name} invalid PDF header");
        let has_raster_image = pdf
          .windows(b"/Subtype /Image".len())
          .any(|w| w == b"/Subtype /Image");
        assert!(
          !has_raster_image,
          "{name} PDF must contain 0 raster /Subtype /Image XObjects"
        );
        pdf
      };

      if let Ok(dump_dir) = std::env::var("CODECARD_DUMP_DIR") {
        let _ = std::fs::create_dir_all(&dump_dir);
        let t0 = std::time::Instant::now();
        let _ = render_document_svg(&doc, &mut engine, SvgTarget::Web).expect("bench svg");
        let svg_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let t1 = std::time::Instant::now();
        let _ = render_document_png(&doc, &mut engine, 2.0).expect("bench png");
        let png_ms = t1.elapsed().as_secs_f64() * 1000.0;
        #[cfg(feature = "export-pdf")]
        let pdf_ms = {
          let t2 = std::time::Instant::now();
          let _ = render_document_pdf(&doc, &mut engine).expect("bench pdf");
          t2.elapsed().as_secs_f64() * 1000.0
        };
        #[cfg(not(feature = "export-pdf"))]
        let pdf_ms = 0.0;
        eprintln!(
          "[bench] {name}: svg={svg_ms:.2}ms png2x={png_ms:.2}ms pdf={pdf_ms:.2}ms total={:.2}ms",
          svg_ms + png_ms + pdf_ms
        );
        let _ = std::fs::write(format!("{dump_dir}/{name}.svg"), &web_svg);
        let _ = std::fs::write(format!("{dump_dir}/{name}.png"), &png);
        #[cfg(feature = "export-pdf")]
        let _ = std::fs::write(format!("{dump_dir}/{name}.pdf"), &pdf);
        if name == "video" {
          let step1_png = render_document_step_png(&doc, 1, &mut engine, 2.0).expect("step1 png");
          let _ = std::fs::write(format!("{dump_dir}/video-step1-popout.png"), &step1_png);
        }
      }
    }
  }

  #[cfg(all(feature = "bundled-fonts", feature = "export-pdf"))]
  #[test]
  fn blur_shadow_auto_degrades_to_zero_raster_vector_pdf() {
    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse");
    doc.theme.shadow = ShadowStyle::Blur;

    let raster_svg = render_document_svg(&doc, &mut engine, SvgTarget::Raster).expect("raster svg");
    assert!(raster_svg.contains("feDropShadow"));

    let pdf_svg = render_document_svg(&doc, &mut engine, SvgTarget::Pdf).expect("pdf svg");
    assert!(
      !pdf_svg.contains("feDropShadow"),
      "PDF target must auto-degrade blur shadow to pure-vector layered shadow"
    );

    let pdf = render_document_pdf(&doc, &mut engine).expect("vector pdf");
    let has_raster = pdf
      .windows(b"/Subtype /Image".len())
      .any(|w| w == b"/Subtype /Image");
    assert!(
      !has_raster,
      "PDF must remain 100% vector even when theme.shadow == blur"
    );
  }

  #[cfg(all(feature = "bundled-fonts", feature = "export-pdf"))]
  #[test]
  fn gradient_backdrop_renders_opaque_png_and_zero_raster_vector_pdf() {
    use crate::ir::{Backdrop, BackdropPreset, GradientStop, LinearGradientBackdrop, ThemePreset};

    let mut engine = TextEngine::with_default_fonts();
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse");
    doc.canvas.transparent = true;
    doc.canvas.backdrop = Some(Backdrop::Preset(BackdropPreset::Sunset));

    let svg = render_document_svg(&doc, &mut engine, SvgTarget::Web).expect("web svg");
    assert!(svg.contains("<linearGradient id=\"canvas-backdrop-grad\""));
    assert!(svg.contains("fill=\"url(#canvas-backdrop-grad)\""));

    // Corner pixel of rasterized PNG must be opaque (alpha == 255) matching sunset start (#f97316).
    let raster_svg = render_document_svg(&doc, &mut engine, SvgTarget::Raster).expect("raster svg");
    let pix = render_svg_to_pixmap(&raster_svg, engine.bundle(), 1.0).expect("pixmap");
    let corner_alpha = pix.rgba_premultiplied[3];
    assert_eq!(corner_alpha, 255, "backdrop corner must be fully opaque");
    assert!(
      pix.rgba_premultiplied[0] > 200,
      "sunset top-left corner should have strong orange red channel, got {:?}",
      &pix.rgba_premultiplied[0..4]
    );

    // Pure-vector PDF must contain 0 /Subtype /Image raster XObjects even with linearGradient!
    let pdf = render_document_pdf(&doc, &mut engine).expect("backdrop pdf");
    assert!(pdf.starts_with(b"%PDF-"));
    let has_raster = pdf
      .windows(b"/Subtype /Image".len())
      .any(|w| w == b"/Subtype /Image");
    assert!(
      !has_raster,
      "gradient backdrop PDF must contain 0 raster /Subtype /Image XObjects"
    );

    // Also verify a custom 3-stop linear gradient on a light theme.
    doc.theme.preset = ThemePreset::CatppuccinLatte;
    doc.canvas.backdrop = Some(Backdrop::Linear(LinearGradientBackdrop {
      angle: 120.0,
      stops: vec![
        GradientStop {
          color: "#a78bfa".to_string(),
          offset: Some(0.0),
        },
        GradientStop {
          color: "#38bdf8".to_string(),
          offset: Some(50.0),
        },
        GradientStop {
          color: "#34d399".to_string(),
          offset: Some(100.0),
        },
      ],
      radius: Some(24.0),
    }));
    let custom_pdf = render_document_pdf(&doc, &mut engine).expect("custom backdrop pdf");
    let custom_has_raster = custom_pdf
      .windows(b"/Subtype /Image".len())
      .any(|w| w == b"/Subtype /Image");
    assert!(!custom_has_raster, "custom gradient PDF must stay 0 raster");
  }

  #[test]
  fn unpremultiply_rgba_restores_straight_channels_cleanly() {
    let mut px = [128u8, 64, 32, 128, 0, 0, 0, 0, 200, 100, 50, 255];
    unpremultiply_rgba(&mut px);
    assert_eq!(px[0], 255);
    assert_eq!(px[1], 128);
    assert_eq!(px[2], 64);
    assert_eq!(px[3], 128);
    assert_eq!(&px[4..8], &[0, 0, 0, 0]);
    assert_eq!(&px[8..12], &[200, 100, 50, 255]);
  }

  #[cfg(all(feature = "bundled-fonts", feature = "export-pdf"))]
  #[test]
  fn exports_specific_step_and_multipage_sequence_vector_pdf_with_zero_rasters() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse sequence fixture");

    let step0 = render_document_step_pdf(&doc, 0, &mut engine).expect("step 0 pdf");
    let step1 = render_document_step_pdf(&doc, 1, &mut engine).expect("step 1 pdf");
    assert_ne!(
      step0, step1,
      "distinct sequence steps must produce distinct PDFs"
    );

    let step1_pages = crate::export::pdf::inspect_pdf_pages(&step1).expect("inspect step 1");
    assert_eq!(step1_pages.len(), 1);

    let multi = render_document_all_steps_pdf(&doc, &mut engine).expect("multi-page pdf");
    assert!(multi.starts_with(b"%PDF-"));
    let multi_pages = crate::export::pdf::inspect_pdf_pages(&multi).expect("inspect multi-page");
    assert_eq!(
      multi_pages.len(),
      3,
      "3-step sequence must emit a 3-page vector PDF"
    );
    assert!(
      (multi_pages[0].width_pt - multi_pages[2].width_pt).abs() < 0.1
        && (multi_pages[0].height_pt - multi_pages[2].height_pt).abs() < 0.1,
      "all pages in sequence PDF must share locked storyboard dimensions"
    );

    let has_raster = multi
      .windows(b"/Subtype /Image".len())
      .any(|w| w == b"/Subtype /Image")
      || multi
        .windows(b"/Subtype/Image".len())
        .any(|w| w == b"/Subtype/Image");
    assert!(
      !has_raster,
      "multi-page sequence PDF must contain 0 raster /Subtype /Image XObjects"
    );
  }
}
