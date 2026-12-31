//! Pure-Rust OOXML `.pptx` generator and existing `.pptx` template placeholder
//! scanner / in-place injector (`{{code:<slug>}}`, `{{diagram:<slug>}}`, `{{asset:<slug>}}`,
//! `descr="codecard:<slug>"`, `descr="specdraw:<slug>"`, `descr="asset:<slug>"`).
//!
//! Zero external tools or C dependencies: uses pure-Rust PKZIP 2.0 (`crc32fast` + `flate2`)
//! and `roxmltree` XML parsing.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};

use crc32fast::Hasher as Crc32Hasher;
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use serde::Serialize;
use thiserror::Error;

use crate::animate::{Storyboard, build_storyboard};
use crate::ir::Document;
use crate::render::export::render_svg_to_pixmap_with_fontdb;
use crate::render::{RenderError, SvgTarget, escape_xml, render_document_step_svg};
use crate::text::{TextEngine, TextRenderMode};
use crate::theme::ResolvedTheme;

/// Standard widescreen 16:9 PowerPoint slide width (13.333 in = 12,192,000 EMU).
pub const SLIDE_WIDTH_EMU: i64 = 12_192_000;
/// Standard widescreen 16:9 PowerPoint slide height (7.5 in = 6,858,000 EMU).
pub const SLIDE_HEIGHT_EMU: i64 = 6_858_000;
/// English Metric Units per inch (OOXML standard).
pub const EMU_PER_INCH: f64 = 914_400.0;

/// Errors produced while reading, scanning, generating, or injecting `.pptx` packages.
#[derive(Debug, Error)]
pub enum PptxError {
  #[error("invalid ZIP/PPTX archive: {0}")]
  InvalidZip(String),
  #[error("XML parse error in '{entry}': {message}")]
  InvalidXml { entry: String, message: String },
  #[error("UTF-8 decode error in '{entry}': {source}")]
  InvalidUtf8 {
    entry: String,
    #[source]
    source: std::string::FromUtf8Error,
  },
  #[error("invalid PNG image payload: {0}")]
  InvalidPng(String),
  #[error("render error while building PPTX media: {0}")]
  Render(#[from] RenderError),
  #[error("cannot export an empty slide list to PPTX")]
  EmptySlides,
}

/// Semantic source namespace of a PPTX placeholder slot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaceholderNamespace {
  /// CodeCard slot (`{{code:<slug>}}` / `descr="codecard:<slug>"`).
  #[default]
  Code,
  /// Diagram / SpecDraw slot (`{{diagram:<slug>}}` / `{{specdraw:<slug>}}` / `descr="specdraw:<slug>"` / `descr="diagram:<slug>"`).
  Diagram,
  /// Generic image asset slot (`{{asset:<slug>}}` / `descr="asset:<slug>"`).
  Asset,
}

impl PlaceholderNamespace {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Code => "code",
      Self::Diagram => "diagram",
      Self::Asset => "asset",
    }
  }

  #[must_use]
  pub const fn alt_prefix(self) -> &'static str {
    match self {
      Self::Code => "codecard",
      Self::Diagram => "specdraw",
      Self::Asset => "asset",
    }
  }

  #[must_use]
  pub const fn display_prefix(self) -> &'static str {
    match self {
      Self::Code => "CodeCard",
      Self::Diagram => "SpecDraw",
      Self::Asset => "Asset",
    }
  }
}

/// How a template placeholder shape was identified in an existing `.pptx` slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaceholderMatchKind {
  /// Matched `{{code:<slug>}}`, `{{diagram:<slug>}}`, `{{specdraw:<slug>}}`, or `{{asset:<slug>}}`.
  TextToken,
  /// Matched `descr="codecard:<slug>"`, `descr="specdraw:<slug>"`, `descr="diagram:<slug>"`, or `descr="asset:<slug>"`.
  AltText,
}

/// One discovered placeholder slot inside an existing `.pptx` template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PptxPlaceholder {
  pub slug: String,
  pub namespace: PlaceholderNamespace,
  pub slide_index: usize,
  pub slide_path: String,
  pub shape_id: u32,
  pub match_kind: PlaceholderMatchKind,
  pub x_emu: i64,
  pub y_emu: i64,
  pub cx_emu: i64,
  pub cy_emu: i64,
  pub target_width_300dpi: u32,
  pub target_height_300dpi: u32,
  #[serde(skip_serializing)]
  byte_range: std::ops::Range<usize>,
}

/// Rendered PNG payload ready to be placed onto a new slide or injected into a placeholder.
#[derive(Debug, Clone)]
pub struct PptxImagePayload {
  pub png_bytes: Vec<u8>,
  pub width_px: u32,
  pub height_px: u32,
  pub alt_text: String,
}

impl PptxImagePayload {
  /// Constructs a [`PptxImagePayload`] from raw PNG bytes by validating the PNG signature
  /// and extracting exact `(width_px, height_px)` directly from the `IHDR` chunk.
  pub fn from_png_bytes(
    png_bytes: Vec<u8>,
    alt_text: impl Into<String>,
  ) -> Result<Self, PptxError> {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if png_bytes.len() < 24 || &png_bytes[0..8] != PNG_SIG {
      return Err(PptxError::InvalidPng(
        "missing standard 8-byte PNG signature".to_string(),
      ));
    }
    if &png_bytes[12..16] != b"IHDR" {
      return Err(PptxError::InvalidPng(
        "first PNG chunk is not IHDR".to_string(),
      ));
    }
    let width_px = u32::from_be_bytes([png_bytes[16], png_bytes[17], png_bytes[18], png_bytes[19]]);
    let height_px =
      u32::from_be_bytes([png_bytes[20], png_bytes[21], png_bytes[22], png_bytes[23]]);
    if width_px == 0 || height_px == 0 {
      return Err(PptxError::InvalidPng(format!(
        "invalid zero PNG dimensions ({width_px}x{height_px})"
      )));
    }
    Ok(Self {
      png_bytes,
      width_px,
      height_px,
      alt_text: alt_text.into(),
    })
  }
}

/// Input specification for one generated 16:9 slide in [`export_pptx_slides`].
#[derive(Debug, Clone)]
pub struct PptxSlideInput {
  pub image: PptxImagePayload,
  /// Optional `#RRGGBB` slide background fill (defaults to clean dark or light card backdrop).
  pub slide_bg_hex: Option<String>,
  /// Optional speaker notes / slide title metadata.
  pub title: String,
}

/// Summary record for one placeholder successfully replaced with a rendered image asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InjectedSlot {
  pub slug: String,
  pub namespace: PlaceholderNamespace,
  pub slide_index: usize,
  pub media_path: String,
  pub x_emu: i64,
  pub y_emu: i64,
  pub cx_emu: i64,
  pub cy_emu: i64,
}

/// Result of injecting rendered cards into an existing `.pptx` template.
#[derive(Debug, Clone)]
pub struct PptxInjectResult {
  pub pptx_bytes: Vec<u8>,
  pub injected: Vec<InjectedSlot>,
  pub unmatched_placeholders: Vec<String>,
  pub unused_cards: Vec<String>,
}

/// Renders a single [`Document`] (or all steps of a `sequence` document, 1 step per slide
/// with cross-step locked font, canvas, gutter, and top-edge alignment) directly into a
/// standalone 16:9 `.pptx` byte vector.
pub fn export_document_pptx(
  doc: &Document,
  text_engine: &mut TextEngine,
  scale: f32,
) -> Result<Vec<u8>, PptxError> {
  let slides = render_document_slides(doc, text_engine, scale)?;
  export_pptx_slides(&slides)
}

/// Renders all slides for a [`Document`] (1 slide for static cards; 1 cross-step-aligned
/// slide per step for `sequence` cards) ready for [`export_pptx_slides`].
pub fn render_document_slides(
  doc: &Document,
  text_engine: &mut TextEngine,
  scale: f32,
) -> Result<Vec<PptxSlideInput>, PptxError> {
  let theme = ResolvedTheme::resolve(&doc.theme)
    .unwrap_or_else(|_| ResolvedTheme::from_preset(doc.theme.preset));
  let bg_hex = Some(theme.canvas_bg.to_hex());
  let storyboard =
    build_storyboard(doc, text_engine, TextRenderMode::UsvgExact).map_err(RenderError::Layout)?;
  let fontdb = text_engine.usvg_fontdb();
  render_storyboard_slides(&storyboard, fontdb, bg_hex, scale)
}

/// Converts a precomputed [`Storyboard`] into 1-step-per-slide [`PptxSlideInput`] entries.
pub fn render_storyboard_slides(
  storyboard: &Storyboard,
  fontdb: std::sync::Arc<resvg::usvg::fontdb::Database>,
  slide_bg_hex: Option<String>,
  scale: f32,
) -> Result<Vec<PptxSlideInput>, PptxError> {
  let mut slides = Vec::with_capacity(storyboard.len());
  for idx in 0..storyboard.len() {
    let svg = storyboard.render_step_svg(idx, TextRenderMode::UsvgExact, SvgTarget::Raster)?;
    let pixmap = render_svg_to_pixmap_with_fontdb(&svg, std::sync::Arc::clone(&fontdb), scale)?;
    let png_bytes = pixmap.encode_png()?;
    slides.push(PptxSlideInput {
      image: PptxImagePayload {
        png_bytes,
        width_px: pixmap.width,
        height_px: pixmap.height,
        alt_text: storyboard.step_alt(idx),
      },
      slide_bg_hex: slide_bg_hex.clone(),
      title: storyboard.step_title(idx),
    });
  }
  Ok(slides)
}

/// Renders a specific step of a [`Document`] into a [`PptxImagePayload`] at `scale`.
pub fn render_document_step_payload(
  doc: &Document,
  step_index: usize,
  text_engine: &mut TextEngine,
  scale: f32,
) -> Result<PptxImagePayload, PptxError> {
  let svg = render_document_step_svg(doc, step_index, text_engine, SvgTarget::Raster)?;
  let fontdb = text_engine.usvg_fontdb();
  let pixmap = render_svg_to_pixmap_with_fontdb(&svg, fontdb, scale)?;
  let png_bytes = pixmap.encode_png()?;
  Ok(PptxImagePayload {
    png_bytes,
    width_px: pixmap.width,
    height_px: pixmap.height,
    alt_text: doc.effective_alt(),
  })
}

/// Exports one or more rendered code card slides into a standalone widescreen 16:9 `.pptx`.
pub fn export_pptx_slides(slides: &[PptxSlideInput]) -> Result<Vec<u8>, PptxError> {
  if slides.is_empty() {
    return Err(PptxError::EmptySlides);
  }

  let mut entries: Vec<ZipEntry> = Vec::new();

  // 1. [Content_Types].xml
  let mut content_types = String::from(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="png" ContentType="image/png"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/>
  <Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/>
  <Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>
"#,
  );
  for i in 1..=slides.len() {
    content_types.push_str(&format!(
      "  <Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>\n"
    ));
  }
  content_types.push_str("</Types>\n");
  entries.push(ZipEntry::deflated(
    "[Content_Types].xml",
    content_types.into_bytes(),
  ));

  // 2. _rels/.rels
  let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>
"#;
  entries.push(ZipEntry::deflated(
    "_rels/.rels",
    root_rels.as_bytes().to_vec(),
  ));

  // 3. ppt/presentation.xml & ppt/_rels/presentation.xml.rels
  let mut sld_id_lst = String::new();
  let mut pres_rels = String::from(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/>
"#,
  );
  for i in 1..=slides.len() {
    let rid = i + 1;
    let sld_id = 255 + i;
    sld_id_lst.push_str(&format!(
      "    <p:sldId id=\"{sld_id}\" r:id=\"rId{rid}\"/>\n"
    ));
    pres_rels.push_str(&format!(
      "  <Relationship Id=\"rId{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{i}.xml\"/>\n"
    ));
  }
  pres_rels.push_str("</Relationships>\n");

  let presentation_xml = format!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>
  <p:sldIdLst>
{sld_id_lst}  </p:sldIdLst>
  <p:sldSz cx="{SLIDE_WIDTH_EMU}" cy="{SLIDE_HEIGHT_EMU}"/>
  <p:notesSz cx="6858000" cy="9144000"/>
</p:presentation>
"#
  );
  entries.push(ZipEntry::deflated(
    "ppt/presentation.xml",
    presentation_xml.into_bytes(),
  ));
  entries.push(ZipEntry::deflated(
    "ppt/_rels/presentation.xml.rels",
    pres_rels.into_bytes(),
  ));

  // 4. Minimal slideMaster, slideLayout, and theme.
  entries.push(ZipEntry::deflated(
    "ppt/slideMasters/slideMaster1.xml",
    SLIDE_MASTER_XML.as_bytes().to_vec(),
  ));
  entries.push(ZipEntry::deflated(
    "ppt/slideMasters/_rels/slideMaster1.xml.rels",
    SLIDE_MASTER_RELS_XML.as_bytes().to_vec(),
  ));
  entries.push(ZipEntry::deflated(
    "ppt/slideLayouts/slideLayout1.xml",
    SLIDE_LAYOUT_XML.as_bytes().to_vec(),
  ));
  entries.push(ZipEntry::deflated(
    "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
    SLIDE_LAYOUT_RELS_XML.as_bytes().to_vec(),
  ));
  entries.push(ZipEntry::deflated(
    "ppt/theme/theme1.xml",
    THEME_XML.as_bytes().to_vec(),
  ));

  // 5. Slides + slide rels + stored PNG media.
  let safe_margin_x = 304_800i64; // 0.33 in
  let safe_margin_y = 228_600i64; // 0.25 in
  let box_x = safe_margin_x;
  let box_y = safe_margin_y;
  let box_cx = SLIDE_WIDTH_EMU - safe_margin_x * 2;
  let box_cy = SLIDE_HEIGHT_EMU - safe_margin_y * 2;

  for (idx, slide) in slides.iter().enumerate() {
    let n = idx + 1;
    let media_rel_target = format!("../media/codecard_{n}.png");
    let media_zip_path = format!("ppt/media/codecard_{n}.png");

    let (x, y, cx, cy) = contain_fit_emu(
      box_x,
      box_y,
      box_cx,
      box_cy,
      slide.image.width_px,
      slide.image.height_px,
    );

    let bg_xml = slide
      .slide_bg_hex
      .as_deref()
      .and_then(|hex| hex.strip_prefix('#'))
      .filter(|h| h.len() == 6)
      .map(|hex6| {
        format!(
          "    <p:bg><p:bgPr><a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>\n",
          hex6.to_ascii_uppercase()
        )
      })
      .unwrap_or_default();

    let pic_name = if slide.title.trim().is_empty() {
      format!("CodeCard {n}")
    } else {
      slide.title.clone()
    };
    let pic_xml = build_pic_xml(2, &pic_name, &slide.image.alt_text, "rId2", x, y, cx, cy);
    let slide_xml = format!(
      r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
{bg_xml}    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
      {pic_xml}
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sld>
"#
    );

    let slide_rels = format!(
      r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="{media_rel_target}"/>
</Relationships>
"#
    );

    entries.push(ZipEntry::deflated(
      format!("ppt/slides/slide{n}.xml"),
      slide_xml.into_bytes(),
    ));
    entries.push(ZipEntry::deflated(
      format!("ppt/slides/_rels/slide{n}.xml.rels"),
      slide_rels.into_bytes(),
    ));
    // Store PNGs uncompressed (Method 0) for fastest writing and smallest overhead.
    entries.push(ZipEntry::stored(
      media_zip_path,
      slide.image.png_bytes.clone(),
    ));
  }

  write_zip(&entries)
}

/// Scans an existing `.pptx` template for `{{code:<slug>}}` text placeholders and
/// `descr="codecard:<slug>"` alt-text placeholders, returning exact EMU bounds.
pub fn scan_pptx_placeholders(pptx_bytes: &[u8]) -> Result<Vec<PptxPlaceholder>, PptxError> {
  let archive = read_zip(pptx_bytes)?;
  let slide_paths = ordered_slide_paths(&archive);
  let mut placeholders = Vec::new();

  for (slide_index, slide_path) in slide_paths {
    let Some(entry) = archive.get(&slide_path) else {
      continue;
    };
    let xml = String::from_utf8(entry.data.clone()).map_err(|source| PptxError::InvalidUtf8 {
      entry: slide_path.clone(),
      source,
    })?;
    placeholders.extend(parse_slide_placeholders(&xml, slide_index, &slide_path)?);
  }

  Ok(placeholders)
}

/// Injects rendered 300 DPI transparent PNG code cards into matching placeholders inside
/// an existing `.pptx` template, preserving all other slides, themes, and shapes untouched.
pub fn inject_pptx_placeholders(
  template_bytes: &[u8],
  cards: &BTreeMap<String, PptxImagePayload>,
) -> Result<PptxInjectResult, PptxError> {
  let mut archive = read_zip(template_bytes)?;
  let slide_paths = ordered_slide_paths(&archive);

  let mut injected = Vec::new();
  let mut unmatched_placeholders = Vec::new();
  let mut used_slugs: BTreeSet<String> = BTreeSet::new();
  let mut next_media_idx = find_next_media_index(&archive);
  let mut added_any_png = false;

  for (slide_index, slide_path) in slide_paths {
    let Some(slide_entry) = archive.get(&slide_path) else {
      continue;
    };
    let mut slide_xml =
      String::from_utf8(slide_entry.data.clone()).map_err(|source| PptxError::InvalidUtf8 {
        entry: slide_path.clone(),
        source,
      })?;

    let mut slots = parse_slide_placeholders(&slide_xml, slide_index, &slide_path)?;
    if slots.is_empty() {
      continue;
    }

    // Collect matched slots for this slide (prefer explicit `<namespace>:<slug>` key over bare `<slug>`).
    let mut matched: Vec<(PptxPlaceholder, String)> = Vec::new();
    for slot in slots.drain(..) {
      let namespaced_key = format!("{}:{}", slot.namespace.as_str(), slot.slug);
      if cards.contains_key(&namespaced_key) {
        matched.push((slot, namespaced_key));
      } else if cards.contains_key(&slot.slug) {
        let key = slot.slug.clone();
        matched.push((slot, key));
      } else {
        unmatched_placeholders.push(slot.slug);
      }
    }
    if matched.is_empty() {
      continue;
    }

    // Load or initialize slide .rels XML.
    let rels_path = slide_rels_path(&slide_path);
    let mut rels_xml = if let Some(rels_entry) = archive.get(&rels_path) {
      String::from_utf8(rels_entry.data.clone()).map_err(|source| PptxError::InvalidUtf8 {
        entry: rels_path.clone(),
        source,
      })?
    } else {
      r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
</Relationships>
"#
      .to_string()
    };

    let mut next_rid = find_next_rid(&rels_xml);
    // Replace matched <p:sp> elements in reverse byte order so earlier byte offsets stay valid!
    matched.sort_by_key(|(a, _)| std::cmp::Reverse(a.byte_range.start));

    let mut slide_injected = Vec::new();
    for (slot, matched_key) in matched {
      let Some(payload) = cards.get(&matched_key) else {
        continue;
      };
      let rid = format!("rId{next_rid}");
      next_rid += 1;

      let media_name = format!("codecard_{next_media_idx}.png");
      next_media_idx += 1;
      let media_zip_path = format!("ppt/media/{media_name}");
      let media_rel_target = format!("../media/{media_name}");

      let (x, y, cx, cy) = contain_fit_emu(
        slot.x_emu,
        slot.y_emu,
        slot.cx_emu,
        slot.cy_emu,
        payload.width_px,
        payload.height_px,
      );

      let descr = format!("{}:{}", slot.namespace.alt_prefix(), slot.slug);
      let pic_xml = build_pic_xml(
        slot.shape_id,
        &format!("{} {}", slot.namespace.display_prefix(), slot.slug),
        &descr,
        &rid,
        x,
        y,
        cx,
        cy,
      );

      slide_xml.replace_range(slot.byte_range.clone(), &pic_xml);

      let rel_tag = format!(
        "  <Relationship Id=\"{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"{media_rel_target}\"/>\n"
      );
      if let Some(close_pos) = rels_xml.rfind("</Relationships>") {
        rels_xml.insert_str(close_pos, &rel_tag);
      }

      archive.insert(
        media_zip_path.clone(),
        ZipEntry::stored(media_zip_path.clone(), payload.png_bytes.clone()),
      );
      added_any_png = true;
      used_slugs.insert(matched_key);

      slide_injected.push(InjectedSlot {
        slug: slot.slug,
        namespace: slot.namespace,
        slide_index,
        media_path: media_zip_path,
        x_emu: x,
        y_emu: y,
        cx_emu: cx,
        cy_emu: cy,
      });
    }

    slide_injected.reverse();
    injected.extend(slide_injected);

    archive.insert(
      slide_path.clone(),
      ZipEntry::deflated(slide_path, slide_xml.into_bytes()),
    );
    archive.insert(
      rels_path.clone(),
      ZipEntry::deflated(rels_path, rels_xml.into_bytes()),
    );
  }

  // Ensure `[Content_Types].xml` declares the `png` image MIME type.
  if added_any_png && let Some(ct_entry) = archive.get("[Content_Types].xml") {
    let mut ct_xml =
      String::from_utf8(ct_entry.data.clone()).map_err(|source| PptxError::InvalidUtf8 {
        entry: "[Content_Types].xml".to_string(),
        source,
      })?;
    if !ct_xml.contains("Extension=\"png\"") && !ct_xml.contains("Extension=\"PNG\"") {
      let png_decl = "  <Default Extension=\"png\" ContentType=\"image/png\"/>\n";
      if let Some(close_pos) = ct_xml.rfind("</Types>") {
        ct_xml.insert_str(close_pos, png_decl);
      }
      archive.insert(
        "[Content_Types].xml".to_string(),
        ZipEntry::deflated("[Content_Types].xml", ct_xml.into_bytes()),
      );
    }
  }

  let unused_cards = cards
    .keys()
    .filter(|slug| !used_slugs.contains(*slug))
    .cloned()
    .collect();

  let entries: Vec<ZipEntry> = archive.into_values().collect();
  let pptx_bytes = write_zip(&entries)?;

  Ok(PptxInjectResult {
    pptx_bytes,
    injected,
    unmatched_placeholders,
    unused_cards,
  })
}

/// Computes contain-fit `(x, y, cx, cy)` EMU rectangle preserving `img_w : img_h` aspect ratio.
#[must_use]
pub fn contain_fit_emu(
  box_x: i64,
  box_y: i64,
  box_cx: i64,
  box_cy: i64,
  img_w: u32,
  img_h: u32,
) -> (i64, i64, i64, i64) {
  if box_cx <= 0 || box_cy <= 0 || img_w == 0 || img_h == 0 {
    return (box_x, box_y, box_cx.max(1), box_cy.max(1));
  }
  let box_aspect = box_cx as f64 / box_cy as f64;
  let img_aspect = f64::from(img_w) / f64::from(img_h);
  let (cx, cy) = if img_aspect >= box_aspect {
    let w = box_cx;
    let h = ((box_cx as f64) / img_aspect).round() as i64;
    (w, h.clamp(1, box_cy))
  } else {
    let h = box_cy;
    let w = ((box_cy as f64) * img_aspect).round() as i64;
    (w.clamp(1, box_cx), h)
  };
  let x = box_x + (box_cx - cx) / 2;
  let y = box_y + (box_cy - cy) / 2;
  (x, y, cx, cy)
}

fn parse_slide_placeholders(
  xml: &str,
  slide_index: usize,
  slide_path: &str,
) -> Result<Vec<PptxPlaceholder>, PptxError> {
  let doc = roxmltree::Document::parse(xml).map_err(|err| PptxError::InvalidXml {
    entry: slide_path.to_string(),
    message: err.to_string(),
  })?;

  let mut out = Vec::new();
  for node in doc.descendants() {
    if !node.is_element() || node.tag_name().name() != "sp" {
      continue;
    }

    let mut shape_id = 100u32;
    let mut alt_slot: Option<(String, PlaceholderNamespace)> = None;
    let mut text_buf = String::new();
    let mut xfrm: Option<(i64, i64, i64, i64)> = None;

    for desc in node.descendants() {
      if !desc.is_element() {
        continue;
      }
      match desc.tag_name().name() {
        "cNvPr" => {
          if let Some(id_s) = desc.attribute("id")
            && let Ok(id) = id_s.parse::<u32>()
          {
            shape_id = id;
          }
          if let Some(descr) = desc.attribute("descr")
            && let Some(found) = extract_alt_slot(descr)
          {
            alt_slot = Some(found);
          }
        }
        "xfrm" => {
          let mut off = None;
          let mut ext = None;
          for child in desc.children().filter(|c| c.is_element()) {
            match child.tag_name().name() {
              "off" => {
                if let (Some(x), Some(y)) = (
                  child.attribute("x").and_then(|v| v.parse::<i64>().ok()),
                  child.attribute("y").and_then(|v| v.parse::<i64>().ok()),
                ) {
                  off = Some((x, y));
                }
              }
              "ext" => {
                if let (Some(cx), Some(cy)) = (
                  child.attribute("cx").and_then(|v| v.parse::<i64>().ok()),
                  child.attribute("cy").and_then(|v| v.parse::<i64>().ok()),
                ) {
                  ext = Some((cx, cy));
                }
              }
              _ => {}
            }
          }
          if let (Some((x, y)), Some((cx, cy))) = (off, ext) {
            xfrm = Some((x, y, cx, cy));
          }
        }
        "t" => {
          if let Some(t) = desc.text() {
            text_buf.push_str(t);
          }
        }
        _ => {}
      }
    }

    let found = if let Some((slug, namespace)) = extract_text_token_slot(&text_buf) {
      Some((slug, namespace, PlaceholderMatchKind::TextToken))
    } else {
      alt_slot.map(|(slug, namespace)| (slug, namespace, PlaceholderMatchKind::AltText))
    };

    if let (Some((slug, namespace, match_kind)), Some((x_emu, y_emu, cx_emu, cy_emu))) =
      (found, xfrm)
    {
      let target_w = ((cx_emu as f64 / EMU_PER_INCH) * 300.0).round().max(1.0) as u32;
      let target_h = ((cy_emu as f64 / EMU_PER_INCH) * 300.0).round().max(1.0) as u32;
      out.push(PptxPlaceholder {
        slug,
        namespace,
        slide_index,
        slide_path: slide_path.to_string(),
        shape_id,
        match_kind,
        x_emu,
        y_emu,
        cx_emu,
        cy_emu,
        target_width_300dpi: target_w,
        target_height_300dpi: target_h,
        byte_range: node.range(),
      });
    }
  }

  Ok(out)
}

fn extract_text_token_slot(text: &str) -> Option<(String, PlaceholderNamespace)> {
  const TOKENS: &[(&str, PlaceholderNamespace)] = &[
    ("{{code:", PlaceholderNamespace::Code),
    ("{{diagram:", PlaceholderNamespace::Diagram),
    ("{{specdraw:", PlaceholderNamespace::Diagram),
    ("{{asset:", PlaceholderNamespace::Asset),
  ];
  for &(prefix, namespace) in TOKENS {
    if let Some((_, after)) = text.split_once(prefix)
      && let Some((slug, _)) = after.split_once("}}")
    {
      let trimmed = slug.trim();
      if !trimmed.is_empty() {
        return Some((trimmed.to_string(), namespace));
      }
    }
  }
  None
}

fn extract_alt_slot(descr: &str) -> Option<(String, PlaceholderNamespace)> {
  const PREFIXES: &[(&str, PlaceholderNamespace)] = &[
    ("codecard:", PlaceholderNamespace::Code),
    ("specdraw:", PlaceholderNamespace::Diagram),
    ("diagram:", PlaceholderNamespace::Diagram),
    ("asset:", PlaceholderNamespace::Asset),
  ];
  let trimmed = descr.trim();
  for &(prefix, namespace) in PREFIXES {
    if let Some(rest) = trimmed.strip_prefix(prefix) {
      let slug = rest.trim();
      if !slug.is_empty() {
        return Some((slug.to_string(), namespace));
      }
    }
  }
  None
}

#[allow(clippy::too_many_arguments)]
fn build_pic_xml(
  shape_id: u32,
  name: &str,
  descr: &str,
  rid: &str,
  x: i64,
  y: i64,
  cx: i64,
  cy: i64,
) -> String {
  format!(
    r#"<p:pic><p:nvPicPr><p:cNvPr id="{shape_id}" name="{}" descr="{}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
    escape_xml(name),
    escape_xml(descr)
  )
}

fn ordered_slide_paths(archive: &BTreeMap<String, ZipEntry>) -> Vec<(usize, String)> {
  let mut slides: Vec<(usize, String)> = archive
    .keys()
    .filter_map(|path| {
      let rest = path.strip_prefix("ppt/slides/slide")?;
      let num_str = rest.strip_suffix(".xml")?;
      let num = num_str.parse::<usize>().ok()?;
      Some((num, path.clone()))
    })
    .collect();
  slides.sort_by_key(|(num, _)| *num);
  slides
}

fn slide_rels_path(slide_path: &str) -> String {
  let file_name = slide_path.rsplit('/').next().unwrap_or(slide_path);
  format!("ppt/slides/_rels/{file_name}.rels")
}

fn find_next_media_index(archive: &BTreeMap<String, ZipEntry>) -> usize {
  let mut max_idx = 0usize;
  for key in archive.keys() {
    if let Some(rest) = key.strip_prefix("ppt/media/codecard_")
      && let Some(num_str) = rest.strip_suffix(".png")
      && let Ok(n) = num_str.parse::<usize>()
    {
      max_idx = max_idx.max(n);
    }
  }
  max_idx + 1
}

fn find_next_rid(rels_xml: &str) -> usize {
  let mut max_id = 0usize;
  let mut scan = rels_xml;
  while let Some((_, after)) = scan.split_once("Id=\"rId") {
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    if let Ok(n) = digits.parse::<usize>() {
      max_id = max_id.max(n);
    }
    scan = after;
  }
  max_id + 1
}

// ---------------------------------------------------------------------------
// Minimal Pure-Rust PKZIP 2.0 Reader & Writer (Method 0 STORED + Method 8 DEFLATE)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct ZipEntry {
  name: String,
  data: Vec<u8>,
  compress: bool,
}

impl ZipEntry {
  fn deflated(name: impl Into<String>, data: Vec<u8>) -> Self {
    Self {
      name: name.into(),
      data,
      compress: true,
    }
  }

  fn stored(name: impl Into<String>, data: Vec<u8>) -> Self {
    Self {
      name: name.into(),
      data,
      compress: false,
    }
  }
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16, PptxError> {
  let slice = bytes
    .get(offset..offset + 2)
    .ok_or_else(|| PptxError::InvalidZip("unexpected EOF reading u16".to_string()))?;
  Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, PptxError> {
  let slice = bytes
    .get(offset..offset + 4)
    .ok_or_else(|| PptxError::InvalidZip("unexpected EOF reading u32".to_string()))?;
  Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_zip(bytes: &[u8]) -> Result<BTreeMap<String, ZipEntry>, PptxError> {
  if bytes.len() < 22 {
    return Err(PptxError::InvalidZip("archive too short".to_string()));
  }
  let search_start = bytes.len().saturating_sub(65_557);
  let mut eocd_pos = None;
  for pos in (search_start..=bytes.len() - 22).rev() {
    if &bytes[pos..pos + 4] == b"PK\x05\x06" {
      eocd_pos = Some(pos);
      break;
    }
  }
  let eocd =
    eocd_pos.ok_or_else(|| PptxError::InvalidZip("missing ZIP EOCD record".to_string()))?;
  let entry_count = usize::from(read_u16_le(bytes, eocd + 10)?);
  let cd_offset = read_u32_le(bytes, eocd + 16)? as usize;

  let mut map = BTreeMap::new();
  let mut cursor = cd_offset;
  for _ in 0..entry_count {
    if bytes.get(cursor..cursor + 4) != Some(b"PK\x01\x02".as_slice()) {
      return Err(PptxError::InvalidZip(
        "corrupt central directory header".to_string(),
      ));
    }
    let method = read_u16_le(bytes, cursor + 10)?;
    let comp_size = read_u32_le(bytes, cursor + 20)? as usize;
    let name_len = usize::from(read_u16_le(bytes, cursor + 28)?);
    let extra_len = usize::from(read_u16_le(bytes, cursor + 30)?);
    let comment_len = usize::from(read_u16_le(bytes, cursor + 32)?);
    let local_offset = read_u32_le(bytes, cursor + 42)? as usize;

    let name_bytes = bytes
      .get(cursor + 46..cursor + 46 + name_len)
      .ok_or_else(|| PptxError::InvalidZip("truncated entry name".to_string()))?;
    let name = String::from_utf8_lossy(name_bytes).to_string();
    cursor += 46 + name_len + extra_len + comment_len;

    // Parse local file header to find payload bytes.
    if bytes.get(local_offset..local_offset + 4) != Some(b"PK\x03\x04".as_slice()) {
      return Err(PptxError::InvalidZip(format!(
        "corrupt local header for '{name}'"
      )));
    }
    let lh_name_len = usize::from(read_u16_le(bytes, local_offset + 26)?);
    let lh_extra_len = usize::from(read_u16_le(bytes, local_offset + 28)?);
    let data_start = local_offset + 30 + lh_name_len + lh_extra_len;
    let comp_slice = bytes
      .get(data_start..data_start + comp_size)
      .ok_or_else(|| PptxError::InvalidZip(format!("truncated payload for '{name}'")))?;

    let data = match method {
      0 => comp_slice.to_vec(),
      8 => {
        let mut decoder = DeflateDecoder::new(comp_slice);
        let mut out = Vec::new();
        decoder
          .read_to_end(&mut out)
          .map_err(|err| PptxError::InvalidZip(format!("deflate error in '{name}': {err}")))?;
        out
      }
      other => {
        return Err(PptxError::InvalidZip(format!(
          "unsupported ZIP compression method {other} in '{name}'"
        )));
      }
    };

    map.insert(
      name.clone(),
      ZipEntry {
        name,
        data,
        compress: method == 8,
      },
    );
  }

  Ok(map)
}

fn write_zip(entries: &[ZipEntry]) -> Result<Vec<u8>, PptxError> {
  let mut buf = Vec::with_capacity(64 * 1024);
  struct CdRecord {
    name: Vec<u8>,
    method: u16,
    crc: u32,
    comp_size: u32,
    uncomp_size: u32,
    local_offset: u32,
  }
  let mut records = Vec::with_capacity(entries.len());

  for entry in entries {
    let mut crc_hasher = Crc32Hasher::new();
    crc_hasher.update(&entry.data);
    let crc = crc_hasher.finalize();

    let (method, payload): (u16, Vec<u8>) = if entry.compress {
      let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
      enc
        .write_all(&entry.data)
        .map_err(|e| PptxError::InvalidZip(e.to_string()))?;
      let compressed = enc
        .finish()
        .map_err(|e| PptxError::InvalidZip(e.to_string()))?;
      if compressed.len() < entry.data.len() {
        (8, compressed)
      } else {
        (0, entry.data.clone())
      }
    } else {
      (0, entry.data.clone())
    };

    let local_offset = buf.len() as u32;
    let name_bytes = entry.name.as_bytes().to_vec();
    let comp_size = payload.len() as u32;
    let uncomp_size = entry.data.len() as u32;

    // Local File Header (30 bytes + name)
    buf.extend_from_slice(b"PK\x03\x04");
    buf.extend_from_slice(&20u16.to_le_bytes()); // version needed 2.0
    buf.extend_from_slice(&0u16.to_le_bytes()); // flags
    buf.extend_from_slice(&method.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
    buf.extend_from_slice(&0u16.to_le_bytes()); // mod date
    buf.extend_from_slice(&crc.to_le_bytes());
    buf.extend_from_slice(&comp_size.to_le_bytes());
    buf.extend_from_slice(&uncomp_size.to_le_bytes());
    buf.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
    buf.extend_from_slice(&name_bytes);
    buf.extend_from_slice(&payload);

    records.push(CdRecord {
      name: name_bytes,
      method,
      crc,
      comp_size,
      uncomp_size,
      local_offset,
    });
  }

  let cd_offset = buf.len() as u32;
  for rec in &records {
    buf.extend_from_slice(b"PK\x01\x02");
    buf.extend_from_slice(&20u16.to_le_bytes()); // version made by
    buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
    buf.extend_from_slice(&0u16.to_le_bytes()); // flags
    buf.extend_from_slice(&rec.method.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
    buf.extend_from_slice(&0u16.to_le_bytes()); // mod date
    buf.extend_from_slice(&rec.crc.to_le_bytes());
    buf.extend_from_slice(&rec.comp_size.to_le_bytes());
    buf.extend_from_slice(&rec.uncomp_size.to_le_bytes());
    buf.extend_from_slice(&(rec.name.len() as u16).to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
    buf.extend_from_slice(&0u16.to_le_bytes()); // comment len
    buf.extend_from_slice(&0u16.to_le_bytes()); // disk start
    buf.extend_from_slice(&0u16.to_le_bytes()); // internal attr
    buf.extend_from_slice(&0u32.to_le_bytes()); // external attr
    buf.extend_from_slice(&rec.local_offset.to_le_bytes());
    buf.extend_from_slice(&rec.name);
  }
  let cd_size = (buf.len() as u32) - cd_offset;

  // End of Central Directory (22 bytes)
  buf.extend_from_slice(b"PK\x05\x06");
  buf.extend_from_slice(&0u16.to_le_bytes()); // disk number
  buf.extend_from_slice(&0u16.to_le_bytes()); // start disk
  buf.extend_from_slice(&(records.len() as u16).to_le_bytes());
  buf.extend_from_slice(&(records.len() as u16).to_le_bytes());
  buf.extend_from_slice(&cd_size.to_le_bytes());
  buf.extend_from_slice(&cd_offset.to_le_bytes());
  buf.extend_from_slice(&0u16.to_le_bytes()); // comment len

  Ok(buf)
}

const SLIDE_MASTER_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr></p:spTree></p:cSld>
  <p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
  <p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst>
</p:sldMaster>
"#;

const SLIDE_MASTER_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/>
</Relationships>
"#;

const SLIDE_LAYOUT_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" type="blank" preserve="1">
  <p:cSld name="Blank"><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr></p:spTree></p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sldLayout>
"#;

const SLIDE_LAYOUT_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/>
</Relationships>
"#;

const THEME_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="CodeCard">
  <a:themeElements>
    <a:clrScheme name="CodeCard">
      <a:dk1><a:srgbClr val="0F172A"/></a:dk1>
      <a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
      <a:dk2><a:srgbClr val="1E293B"/></a:dk2>
      <a:lt2><a:srgbClr val="F8FAFC"/></a:lt2>
      <a:accent1><a:srgbClr val="7AA2F7"/></a:accent1>
      <a:accent2><a:srgbClr val="9ECE6A"/></a:accent2>
      <a:accent3><a:srgbClr val="E0AF68"/></a:accent3>
      <a:accent4><a:srgbClr val="F7768E"/></a:accent4>
      <a:accent5><a:srgbClr val="BB9AF7"/></a:accent5>
      <a:accent6><a:srgbClr val="7DCFFF"/></a:accent6>
      <a:hlink><a:srgbClr val="7AA2F7"/></a:hlink>
      <a:folHlink><a:srgbClr val="BB9AF7"/></a:folHlink>
    </a:clrScheme>
    <a:fontScheme name="CodeCard">
      <a:majorFont><a:latin typeface="Inter"/><a:ea typeface="Noto Sans SC"/><a:cs typeface="Inter"/></a:majorFont>
      <a:minorFont><a:latin typeface="Inter"/><a:ea typeface="Noto Sans SC"/><a:cs typeface="Inter"/></a:minorFont>
    </a:fontScheme>
    <a:fmtScheme name="CodeCard">
      <a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst>
      <a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst>
      <a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>
      <a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst>
    </a:fmtScheme>
  </a:themeElements>
</a:theme>
"#;

#[cfg(test)]
mod tests {
  use super::*;

  const FIXTURE_PPT: &str = include_str!("../../../../fixtures/ppt-tokio-mutex.codecard.yaml");
  const FIXTURE_DIFF: &str =
    include_str!("../../../../fixtures/diff-auth-constant-time.codecard.yaml");
  const FIXTURE_VIDEO: &str =
    include_str!("../../../../fixtures/video-auth-refactor.codecard.json");

  fn build_mock_template_pptx() -> Vec<u8> {
    let slide1 = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
    <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="10" name="Code Slot 1"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="457200" y="914400"/><a:ext cx="11277600" cy="5486400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{{code:tokio-mutex-guard}}</a:t></a:r></a:p></p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#;
    let slide2 = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
    <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="11" name="Diff Slot" descr="codecard:auth-constant-time-diff"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="457200" y="914400"/><a:ext cx="11277600" cy="5486400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Placeholder box</a:t></a:r></a:p></p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#;
    let ct = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
  <Override PartName="/ppt/slides/slide2.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
</Types>"#;
    let pres = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>
  <p:sldIdLst><p:sldId id="256" r:id="rId2"/><p:sldId id="257" r:id="rId3"/></p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
</p:presentation>"#;
    let pres_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
</Relationships>"#;
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>"#;
    let sld_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
</Relationships>"#;

    write_zip(&[
      ZipEntry::deflated("[Content_Types].xml", ct.as_bytes().to_vec()),
      ZipEntry::deflated("_rels/.rels", root_rels.as_bytes().to_vec()),
      ZipEntry::deflated("ppt/presentation.xml", pres.as_bytes().to_vec()),
      ZipEntry::deflated(
        "ppt/_rels/presentation.xml.rels",
        pres_rels.as_bytes().to_vec(),
      ),
      ZipEntry::deflated(
        "ppt/slideMasters/slideMaster1.xml",
        SLIDE_MASTER_XML.as_bytes().to_vec(),
      ),
      ZipEntry::deflated(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        SLIDE_MASTER_RELS_XML.as_bytes().to_vec(),
      ),
      ZipEntry::deflated(
        "ppt/slideLayouts/slideLayout1.xml",
        SLIDE_LAYOUT_XML.as_bytes().to_vec(),
      ),
      ZipEntry::deflated(
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        SLIDE_LAYOUT_RELS_XML.as_bytes().to_vec(),
      ),
      ZipEntry::deflated("ppt/theme/theme1.xml", THEME_XML.as_bytes().to_vec()),
      ZipEntry::deflated("ppt/slides/slide1.xml", slide1.as_bytes().to_vec()),
      ZipEntry::deflated(
        "ppt/slides/_rels/slide1.xml.rels",
        sld_rels.as_bytes().to_vec(),
      ),
      ZipEntry::deflated("ppt/slides/slide2.xml", slide2.as_bytes().to_vec()),
      ZipEntry::deflated(
        "ppt/slides/_rels/slide2.xml.rels",
        sld_rels.as_bytes().to_vec(),
      ),
    ])
    .expect("build mock template")
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn exports_standalone_single_and_multi_step_sequence_pptx() {
    let mut engine = TextEngine::with_default_fonts();
    let ppt_doc = Document::parse(FIXTURE_PPT).expect("parse ppt");
    let single_pptx = export_document_pptx(&ppt_doc, &mut engine, 2.0).expect("export single pptx");
    let archive = read_zip(&single_pptx).expect("re-read exported pptx");
    assert!(archive.contains_key("ppt/slides/slide1.xml"));
    assert!(archive.contains_key("ppt/media/codecard_1.png"));
    assert!(
      archive["ppt/media/codecard_1.png"]
        .data
        .starts_with(&[0x89, b'P', b'N', b'G'])
    );

    let seq_doc = Document::parse(FIXTURE_VIDEO).expect("parse sequence");
    let seq_pptx = export_document_pptx(&seq_doc, &mut engine, 1.5).expect("export sequence pptx");
    let seq_archive = read_zip(&seq_pptx).expect("re-read sequence pptx");
    assert!(seq_archive.contains_key("ppt/slides/slide1.xml"));
    assert!(seq_archive.contains_key("ppt/slides/slide2.xml"));
    assert!(seq_archive.contains_key("ppt/slides/slide3.xml"));
    assert!(seq_archive.contains_key("ppt/media/codecard_3.png"));

    // All 3 progressive slides carry step-specific titles/alts and identical PNG dimensions.
    let s1 = String::from_utf8(seq_archive["ppt/slides/slide1.xml"].data.clone()).expect("utf8");
    let s2 = String::from_utf8(seq_archive["ppt/slides/slide2.xml"].data.clone()).expect("utf8");
    let s3 = String::from_utf8(seq_archive["ppt/slides/slide3.xml"].data.clone()).expect("utf8");
    assert!(s1.contains("Step 1/3"));
    assert!(s2.contains("Step 2/3") && s2.contains("改用恒定时间比较"));
    assert!(s3.contains("Step 3/3"));
    let p1 = &seq_archive["ppt/media/codecard_1.png"].data;
    let p2 = &seq_archive["ppt/media/codecard_2.png"].data;
    let p3 = &seq_archive["ppt/media/codecard_3.png"].data;
    assert_eq!(&p1[16..24], &p2[16..24]);
    assert_eq!(&p2[16..24], &p3[16..24]);
    assert_ne!(p1, p2);
    assert_ne!(p2, p3);
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn scans_and_injects_both_text_token_and_alt_text_placeholders() {
    let template = build_mock_template_pptx();
    let scanned = scan_pptx_placeholders(&template).expect("scan placeholders");
    assert_eq!(scanned.len(), 2);
    assert_eq!(scanned[0].slug, "tokio-mutex-guard");
    assert_eq!(scanned[0].match_kind, PlaceholderMatchKind::TextToken);
    assert_eq!(scanned[1].slug, "auth-constant-time-diff");
    assert_eq!(scanned[1].match_kind, PlaceholderMatchKind::AltText);

    let mut engine = TextEngine::with_default_fonts();
    let doc1 = Document::parse(FIXTURE_PPT).expect("parse ppt");
    let doc2 = Document::parse(FIXTURE_DIFF).expect("parse diff");

    let mut cards = BTreeMap::new();
    cards.insert(
      doc1.meta.slug.clone(),
      render_document_step_payload(&doc1, 0, &mut engine, 2.0).expect("render 1"),
    );
    cards.insert(
      doc2.meta.slug.clone(),
      render_document_step_payload(&doc2, 0, &mut engine, 2.0).expect("render 2"),
    );

    let res = inject_pptx_placeholders(&template, &cards).expect("inject");
    assert_eq!(res.injected.len(), 2);
    assert!(res.unmatched_placeholders.is_empty());
    assert!(res.unused_cards.is_empty());

    // Re-read injected archive: both slides now contain <p:pic> and [Content_Types].xml has png!
    let out = read_zip(&res.pptx_bytes).expect("re-read injected pptx");
    let s1_xml = String::from_utf8(out["ppt/slides/slide1.xml"].data.clone()).expect("utf8");
    let s2_xml = String::from_utf8(out["ppt/slides/slide2.xml"].data.clone()).expect("utf8");
    let ct_xml = String::from_utf8(out["[Content_Types].xml"].data.clone()).expect("utf8");
    assert!(s1_xml.contains("<p:pic>") && !s1_xml.contains("{{code:"));
    assert!(s2_xml.contains("<p:pic>") && s2_xml.contains("codecard:auth-constant-time-diff"));
    assert!(ct_xml.contains("Extension=\"png\""));
    assert!(out.contains_key("ppt/media/codecard_1.png"));
    assert!(out.contains_key("ppt/media/codecard_2.png"));

    if let Ok(dump_dir) = std::env::var("CODECARD_PPTX_DUMP_DIR") {
      let _ = std::fs::create_dir_all(&dump_dir);
      let _ = std::fs::write(format!("{dump_dir}/injected.pptx"), &res.pptx_bytes);
    }
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn scans_and_injects_mixed_code_diagram_specdraw_and_asset_slots() {
    let slide1 = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
    <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="20" name="Arch Left"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="300000" y="900000"/><a:ext cx="5500000" cy="5200000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{{diagram:system-arch}}</a:t></a:r></a:p></p:txBody>
    </p:sp>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="21" name="Code Right"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="6200000" y="900000"/><a:ext cx="5500000" cy="5200000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{{code:tokio-mutex-guard}}</a:t></a:r></a:p></p:txBody>
    </p:sp>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="22" name="SpecDraw Alt" descr="specdraw:flow-overview"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="300000" y="200000"/><a:ext cx="2000000" cy="600000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Diagram placeholder</a:t></a:r></a:p></p:txBody>
    </p:sp>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="23" name="Logo Slot"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="9800000" y="200000"/><a:ext cx="1800000" cy="500000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{{asset:brand-badge}}</a:t></a:r></a:p></p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#;
    let ct = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
</Types>"#;
    let pres = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>
  <p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
</p:presentation>"#;
    let pres_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>"#;
    let sld_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
</Relationships>"#;

    let template = write_zip(&[
      ZipEntry::deflated("[Content_Types].xml", ct.as_bytes().to_vec()),
      ZipEntry::deflated("_rels/.rels", root_rels.as_bytes().to_vec()),
      ZipEntry::deflated("ppt/presentation.xml", pres.as_bytes().to_vec()),
      ZipEntry::deflated(
        "ppt/_rels/presentation.xml.rels",
        pres_rels.as_bytes().to_vec(),
      ),
      ZipEntry::deflated(
        "ppt/slideMasters/slideMaster1.xml",
        SLIDE_MASTER_XML.as_bytes().to_vec(),
      ),
      ZipEntry::deflated(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        SLIDE_MASTER_RELS_XML.as_bytes().to_vec(),
      ),
      ZipEntry::deflated(
        "ppt/slideLayouts/slideLayout1.xml",
        SLIDE_LAYOUT_XML.as_bytes().to_vec(),
      ),
      ZipEntry::deflated(
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        SLIDE_LAYOUT_RELS_XML.as_bytes().to_vec(),
      ),
      ZipEntry::deflated("ppt/theme/theme1.xml", THEME_XML.as_bytes().to_vec()),
      ZipEntry::deflated("ppt/slides/slide1.xml", slide1.as_bytes().to_vec()),
      ZipEntry::deflated(
        "ppt/slides/_rels/slide1.xml.rels",
        sld_rels.as_bytes().to_vec(),
      ),
    ])
    .expect("write mixed template");

    let scanned = scan_pptx_placeholders(&template).expect("scan mixed");
    assert_eq!(scanned.len(), 4);
    assert_eq!(scanned[0].slug, "system-arch");
    assert_eq!(scanned[0].namespace, PlaceholderNamespace::Diagram);
    assert_eq!(scanned[1].slug, "tokio-mutex-guard");
    assert_eq!(scanned[1].namespace, PlaceholderNamespace::Code);
    assert_eq!(scanned[2].slug, "flow-overview");
    assert_eq!(scanned[2].namespace, PlaceholderNamespace::Diagram);
    assert_eq!(scanned[2].match_kind, PlaceholderMatchKind::AltText);
    assert_eq!(scanned[3].slug, "brand-badge");
    assert_eq!(scanned[3].namespace, PlaceholderNamespace::Asset);

    // Invalid PNG bytes must be rejected by from_png_bytes.
    assert!(PptxImagePayload::from_png_bytes(b"not a png".to_vec(), "bad").is_err());

    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_PPT).expect("parse ppt");
    let code_payload = render_document_step_payload(&doc, 0, &mut engine, 1.5).expect("render");
    let png_copy = PptxImagePayload::from_png_bytes(code_payload.png_bytes.clone(), "diagram")
      .expect("from png");
    assert_eq!(png_copy.width_px, code_payload.width_px);
    assert_eq!(png_copy.height_px, code_payload.height_px);

    let mut map = BTreeMap::new();
    map.insert(doc.meta.slug, code_payload);
    map.insert("diagram:system-arch".to_string(), png_copy.clone());
    map.insert("flow-overview".to_string(), png_copy.clone());
    map.insert("asset:brand-badge".to_string(), png_copy);

    let injected = inject_pptx_placeholders(&template, &map).expect("inject mixed");
    assert_eq!(injected.injected.len(), 4);
    assert!(injected.unmatched_placeholders.is_empty());
    assert!(injected.unused_cards.is_empty());

    let out = read_zip(&injected.pptx_bytes).expect("re-read");
    let xml = String::from_utf8(out["ppt/slides/slide1.xml"].data.clone()).expect("utf8");
    assert!(xml.contains("descr=\"specdraw:system-arch\""));
    assert!(xml.contains("descr=\"codecard:tokio-mutex-guard\""));
    assert!(xml.contains("descr=\"specdraw:flow-overview\""));
    assert!(xml.contains("descr=\"asset:brand-badge\""));
    assert!(!xml.contains("{{diagram:"));
    assert!(!xml.contains("{{code:"));
    assert!(!xml.contains("{{asset:"));
  }
}
