//! Pure-Rust vector overlay onto existing PDF documents (`S4.2`).
//!
//! Renders any CodeCard [`Document`] to a 0-raster vector PDF (`svg2pdf 0.13`), packages its
//! page as a standard PDF Form XObject (`/Type /XObject`, `/Subtype /Form`), merges all
//! remapped font/graphics resources into the target PDF via pure-Rust `lopdf 0.34`, and
//! stamps it at the exact requested whitespace box with `q a 0 0 d tx ty cm /CodeCardN Do Q`.
//!
//! Zero external tools, zero rasterization, and full preservation of existing PDF pages.

use std::collections::BTreeMap;

use lopdf::{Dictionary, Document as PdfDoc, Object, ObjectId, Stream};
use serde::Serialize;

use crate::ir::Document;
use crate::render::{RenderError, SvgTarget, render_document_step_svg};
use crate::text::TextEngine;

/// Coordinate origin convention for PDF whitespace placement.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PdfCoordOrigin {
  /// Intuitive top-left origin (`x` rightward from left edge, `y` downward from top edge, in pt).
  #[default]
  TopLeft,
  /// Native PDF bottom-left origin (`x` rightward, `y` upward from page bottom, in pt).
  BottomLeft,
}

/// Target page and whitespace bounding box (in PDF points, `1 pt = 1/72 in`; A4 = `595×842 pt`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PdfOverlayPlacement {
  /// 1-based target page number.
  pub page: u32,
  /// Left edge offset from page origin (pt).
  pub x_pt: f32,
  /// Vertical offset from page origin (top edge for `TopLeft`, bottom edge for `BottomLeft`).
  pub y_pt: f32,
  /// Target whitespace box width (pt, must be `> 0`).
  pub width_pt: f32,
  /// Optional target whitespace box height (pt). When `None`, derived from card aspect ratio.
  pub height_pt: Option<f32>,
  /// Coordinate origin convention (default `TopLeft`).
  pub origin: PdfCoordOrigin,
}

/// Inspected MediaBox dimensions for one page of an existing PDF.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PdfPageInfo {
  pub page: u32,
  pub width_pt: f32,
  pub height_pt: f32,
}

/// Placement telemetry returned after vector overlay succeeds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PdfOverlaySummary {
  pub page: u32,
  pub page_width_pt: f32,
  pub page_height_pt: f32,
  pub placed_x_pt: f32,
  pub placed_y_pt: f32,
  pub placed_width_pt: f32,
  pub placed_height_pt: f32,
  pub form_xobject_name: String,
}

/// Errors produced during existing-PDF inspection or vector Form XObject overlay.
#[derive(Debug, thiserror::Error)]
pub enum PdfOverlayError {
  #[error("failed to parse PDF: {0}")]
  Parse(String),
  #[error("page {page} out of bounds (PDF has {page_count} page(s))")]
  PageOutOfBounds { page: u32, page_count: usize },
  #[error("invalid overlay placement: {0}")]
  InvalidPlacement(String),
  #[error("missing PDF structure: {0}")]
  MalformedPdf(String),
  #[error("failed to render vector code card: {0}")]
  Render(#[from] RenderError),
  #[error("failed to save output PDF: {0}")]
  Save(String),
}

/// Inspects an existing PDF and returns 1-based page numbers with their MediaBox sizes (pt).
pub fn inspect_pdf_pages(pdf_bytes: &[u8]) -> Result<Vec<PdfPageInfo>, PdfOverlayError> {
  let doc = PdfDoc::load_mem(pdf_bytes).map_err(|e| PdfOverlayError::Parse(e.to_string()))?;
  let pages: BTreeMap<u32, ObjectId> = doc.get_pages();
  let mut out = Vec::with_capacity(pages.len());
  for (page_num, page_id) in pages {
    let (_, _, w, h) = resolve_page_media_box(&doc, page_id)?;
    out.push(PdfPageInfo {
      page: page_num,
      width_pt: w,
      height_pt: h,
    });
  }
  Ok(out)
}

/// Merges one or more single-page (or multi-page) pure-vector PDF byte buffers into a single
/// multi-page PDF document while preserving every page's MediaBox, fonts, and zero-raster streams.
pub fn merge_vector_pdf_pages(page_pdfs: &[Vec<u8>]) -> Result<Vec<u8>, PdfOverlayError> {
  if page_pdfs.is_empty() {
    return Err(PdfOverlayError::InvalidPlacement(
      "cannot merge an empty list of PDF pages".to_owned(),
    ));
  }
  if page_pdfs.len() == 1 {
    return Ok(page_pdfs[0].clone());
  }

  let mut merged = PdfDoc::with_version("1.7");
  let pages_root_id = merged.new_object_id();
  let mut next_id = merged.max_id.saturating_add(1);
  let mut all_kids: Vec<Object> = Vec::with_capacity(page_pdfs.len());

  for (idx, bytes) in page_pdfs.iter().enumerate() {
    let mut sub = PdfDoc::load_mem(bytes)
      .map_err(|e| PdfOverlayError::Parse(format!("page PDF #{}: {e}", idx + 1)))?;
    sub.renumber_objects_with(next_id);

    let sub_root_id = sub
      .trailer
      .get(b"Root")
      .ok()
      .and_then(|o| o.as_reference().ok());
    let sub_pages_tree_id = sub_root_id.and_then(|rid| {
      sub
        .get_dictionary(rid)
        .ok()
        .and_then(|d| d.get(b"Pages").ok())
        .and_then(|o| o.as_reference().ok())
    });

    let sub_pages: BTreeMap<u32, ObjectId> = sub.get_pages();
    if sub_pages.is_empty() {
      return Err(PdfOverlayError::MalformedPdf(format!(
        "input PDF #{} contains no pages",
        idx + 1
      )));
    }
    let page_id_set: std::collections::BTreeSet<ObjectId> = sub_pages.values().copied().collect();

    for (id, mut obj) in sub.objects {
      if Some(id) == sub_root_id || Some(id) == sub_pages_tree_id {
        continue;
      }
      if page_id_set.contains(&id)
        && let Ok(dict) = obj.as_dict_mut()
      {
        dict.set("Parent", Object::Reference(pages_root_id));
      }
      if id.0 > merged.max_id {
        merged.max_id = id.0;
      }
      merged.objects.insert(id, obj);
    }

    for (_, page_id) in sub_pages {
      all_kids.push(Object::Reference(page_id));
    }
    next_id = merged.max_id.saturating_add(1);
  }

  let mut pages_dict = Dictionary::new();
  pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
  pages_dict.set("Count", Object::Integer(all_kids.len() as i64));
  pages_dict.set("Kids", Object::Array(all_kids));
  merged
    .objects
    .insert(pages_root_id, Object::Dictionary(pages_dict));

  let mut catalog_dict = Dictionary::new();
  catalog_dict.set("Type", Object::Name(b"Catalog".to_vec()));
  catalog_dict.set("Pages", Object::Reference(pages_root_id));
  let catalog_id = merged.add_object(Object::Dictionary(catalog_dict));
  merged.trailer.set("Root", Object::Reference(catalog_id));

  let mut out = Vec::new();
  merged
    .save_to(&mut out)
    .map_err(|e| PdfOverlayError::Save(e.to_string()))?;
  Ok(out)
}

/// Renders a CodeCard [`Document`] (or specific `step_index`) as a 0-raster vector PDF and
/// overlays it losslessly onto `base_pdf` at `placement`.
pub fn overlay_document_on_pdf(
  base_pdf: &[u8],
  doc: &Document,
  step_index: usize,
  text_engine: &mut TextEngine,
  placement: &PdfOverlayPlacement,
) -> Result<(Vec<u8>, PdfOverlaySummary), PdfOverlayError> {
  let svg = render_document_step_svg(doc, step_index, text_engine, SvgTarget::Pdf)?;
  let fontdb = text_engine.usvg_fontdb();
  let card_pdf = crate::render::export::render_svg_to_pdf_with_fontdb(&svg, fontdb)?;
  overlay_vector_pdf_bytes(base_pdf, &card_pdf, placement)
}

/// Overlays page 1 of single-page vector `card_pdf` onto `placement.page` of `base_pdf`
/// as an embedded PDF Form XObject (`/Subtype /Form`) with zero rasterization.
pub fn overlay_vector_pdf_bytes(
  base_pdf: &[u8],
  card_pdf: &[u8],
  placement: &PdfOverlayPlacement,
) -> Result<(Vec<u8>, PdfOverlaySummary), PdfOverlayError> {
  if !placement.width_pt.is_finite() || placement.width_pt <= 0.0 {
    return Err(PdfOverlayError::InvalidPlacement(
      "`width_pt` must be a positive finite number".to_owned(),
    ));
  }
  if let Some(h) = placement.height_pt
    && (!h.is_finite() || h <= 0.0)
  {
    return Err(PdfOverlayError::InvalidPlacement(
      "`height_pt` must be a positive finite number".to_owned(),
    ));
  }
  if !placement.x_pt.is_finite() || !placement.y_pt.is_finite() {
    return Err(PdfOverlayError::InvalidPlacement(
      "`x_pt` and `y_pt` must be finite numbers".to_owned(),
    ));
  }

  let mut base_doc =
    PdfDoc::load_mem(base_pdf).map_err(|e| PdfOverlayError::Parse(format!("base PDF: {e}")))?;
  let mut card_doc =
    PdfDoc::load_mem(card_pdf).map_err(|e| PdfOverlayError::Parse(format!("card PDF: {e}")))?;

  // Resolve target page in base PDF.
  let base_pages = base_doc.get_pages();
  let target_page_id =
    *base_pages
      .get(&placement.page)
      .ok_or(PdfOverlayError::PageOutOfBounds {
        page: placement.page,
        page_count: base_pages.len(),
      })?;
  let (mb_x, mb_y, page_w, page_h) = resolve_page_media_box(&base_doc, target_page_id)?;

  // Renumber all objects of `card_doc` strictly above `base_doc.max_id` to prevent ID collisions.
  let start_id = base_doc.max_id.saturating_add(1);
  card_doc.renumber_objects_with(start_id);

  let card_pages = card_doc.get_pages();
  let card_page_id = *card_pages
    .get(&1)
    .ok_or_else(|| PdfOverlayError::MalformedPdf("rendered card PDF has no page 1".to_owned()))?;
  let (card_x, card_y, card_w, card_h) = resolve_page_media_box(&card_doc, card_page_id)?;
  if card_w <= 0.0 || card_h <= 0.0 {
    return Err(PdfOverlayError::MalformedPdf(
      "rendered card PDF has non-positive MediaBox".to_owned(),
    ));
  }

  // Extract concatenated decompressed content bytes and resources of card page 1.
  let card_content = card_doc
    .get_page_content(card_page_id)
    .map_err(|e| PdfOverlayError::MalformedPdf(format!("card page content: {e}")))?;
  let card_resources = resolve_page_resources_object(&card_doc, card_page_id)?;

  // Merge card objects (except root Catalog/Pages shell) into `base_doc`.
  let card_root_id = card_doc
    .trailer
    .get(b"Root")
    .ok()
    .and_then(|o| o.as_reference().ok());
  let card_pages_tree_id = card_root_id.and_then(|rid| {
    card_doc
      .get_dictionary(rid)
      .ok()
      .and_then(|d| d.get(b"Pages").ok())
      .and_then(|o| o.as_reference().ok())
  });

  for (id, obj) in card_doc.objects {
    if Some(id) == card_root_id || Some(id) == card_pages_tree_id || id == card_page_id {
      continue;
    }
    if id.0 > base_doc.max_id {
      base_doc.max_id = id.0;
    }
    base_doc.objects.insert(id, obj);
  }

  // Build standard PDF Form XObject wrapping the entire vector card page.
  let mut form_dict = Dictionary::new();
  form_dict.set("Type", Object::Name(b"XObject".to_vec()));
  form_dict.set("Subtype", Object::Name(b"Form".to_vec()));
  form_dict.set("FormType", Object::Integer(1));
  form_dict.set(
    "BBox",
    Object::Array(vec![
      Object::Real(card_x),
      Object::Real(card_y),
      Object::Real(card_x + card_w),
      Object::Real(card_y + card_h),
    ]),
  );
  form_dict.set("Resources", card_resources);
  let mut form_stream = Stream::new(form_dict, card_content);
  let _ = form_stream.compress();
  let form_id = base_doc.add_object(Object::Stream(form_stream));

  // Register unique `/CodeCard<N>` XObject name on the target page's `/Resources /XObject`.
  let xobj_name = register_page_xobject(&mut base_doc, target_page_id, form_id)?;

  // Compute aspect-preserving fit inside target box and convert origin into PDF space.
  let box_w = placement.width_pt;
  let box_h = placement.height_pt.unwrap_or(box_w * (card_h / card_w));
  let scale = (box_w / card_w).min(box_h / card_h);
  let fit_w = card_w * scale;
  let fit_h = card_h * scale;

  let (pdf_x, pdf_y) = match placement.origin {
    PdfCoordOrigin::TopLeft => {
      let left = mb_x + placement.x_pt + (box_w - fit_w) * 0.5;
      let bottom = mb_y + (page_h - (placement.y_pt + box_h)) + (box_h - fit_h) * 0.5;
      (left, bottom)
    }
    PdfCoordOrigin::BottomLeft => {
      let left = mb_x + placement.x_pt + (box_w - fit_w) * 0.5;
      let bottom = mb_y + placement.y_pt + (box_h - fit_h) * 0.5;
      (left, bottom)
    }
  };
  let tx = pdf_x - card_x * scale;
  let ty = pdf_y - card_y * scale;

  // Append an isolated graphics-state stamp stream to the target page's `/Contents`.
  let stamp_ops = format!("q\n{scale:.6} 0 0 {scale:.6} {tx:.3} {ty:.3} cm\n/{xobj_name} Do\nQ\n");
  let stamp_id = base_doc.add_object(Object::Stream(Stream::new(
    Dictionary::new(),
    stamp_ops.into_bytes(),
  )));
  append_page_content_stream(&mut base_doc, target_page_id, stamp_id)?;

  let mut out_bytes = Vec::new();
  base_doc
    .save_to(&mut out_bytes)
    .map_err(|e| PdfOverlayError::Save(e.to_string()))?;

  Ok((
    out_bytes,
    PdfOverlaySummary {
      page: placement.page,
      page_width_pt: page_w,
      page_height_pt: page_h,
      placed_x_pt: pdf_x,
      placed_y_pt: pdf_y,
      placed_width_pt: fit_w,
      placed_height_pt: fit_h,
      form_xobject_name: xobj_name,
    },
  ))
}

fn resolve_page_media_box(
  doc: &PdfDoc,
  page_id: ObjectId,
) -> Result<(f32, f32, f32, f32), PdfOverlayError> {
  let mut current = Some(page_id);
  let mut depth = 0usize;
  while let Some(id) = current
    && depth < 16
  {
    depth += 1;
    let dict = doc
      .get_dictionary(id)
      .map_err(|e| PdfOverlayError::MalformedPdf(format!("page dict {id:?}: {e}")))?;
    if let Ok(box_obj) = dict.get(b"MediaBox") {
      let arr = match box_obj {
        Object::Reference(r) => doc
          .get_object(*r)
          .map_err(|e| PdfOverlayError::MalformedPdf(format!("MediaBox ref: {e}")))?
          .as_array()
          .map_err(|e| PdfOverlayError::MalformedPdf(format!("MediaBox array: {e}")))?,
        other => other
          .as_array()
          .map_err(|e| PdfOverlayError::MalformedPdf(format!("MediaBox array: {e}")))?,
      };
      if arr.len() >= 4 {
        let x0 = obj_as_f32(&arr[0])?;
        let y0 = obj_as_f32(&arr[1])?;
        let x1 = obj_as_f32(&arr[2])?;
        let y1 = obj_as_f32(&arr[3])?;
        return Ok((x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()));
      }
    }
    current = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
  }
  Err(PdfOverlayError::MalformedPdf(
    "could not locate inherited /MediaBox on PDF page".to_owned(),
  ))
}

fn resolve_page_resources_object(
  doc: &PdfDoc,
  page_id: ObjectId,
) -> Result<Object, PdfOverlayError> {
  let dict = doc
    .get_dictionary(page_id)
    .map_err(|e| PdfOverlayError::MalformedPdf(format!("card page dict: {e}")))?;
  match dict.get(b"Resources") {
    Ok(obj) => Ok(obj.clone()),
    Err(_) => Ok(Object::Dictionary(Dictionary::new())),
  }
}

fn register_page_xobject(
  doc: &mut PdfDoc,
  page_id: ObjectId,
  form_id: ObjectId,
) -> Result<String, PdfOverlayError> {
  // Resolve whether `/Resources` is an indirect reference or inline dictionary.
  let resources_ref: Option<ObjectId> = {
    let page_dict = doc
      .get_dictionary(page_id)
      .map_err(|e| PdfOverlayError::MalformedPdf(format!("target page dict: {e}")))?;
    match page_dict.get(b"Resources") {
      Ok(Object::Reference(rid)) => Some(*rid),
      _ => None,
    }
  };

  let mut res_dict = if let Some(rid) = resources_ref {
    doc
      .get_dictionary(rid)
      .map_err(|e| PdfOverlayError::MalformedPdf(format!("resources dict: {e}")))?
      .clone()
  } else {
    let page_dict = doc
      .get_dictionary(page_id)
      .map_err(|e| PdfOverlayError::MalformedPdf(format!("target page dict: {e}")))?;
    match page_dict.get(b"Resources") {
      Ok(Object::Dictionary(d)) => d.clone(),
      _ => Dictionary::new(),
    }
  };

  let xobj_ref: Option<ObjectId> = match res_dict.get(b"XObject") {
    Ok(Object::Reference(xid)) => Some(*xid),
    _ => None,
  };

  let mut xobj_dict = if let Some(xid) = xobj_ref {
    doc
      .get_dictionary(xid)
      .map_err(|e| PdfOverlayError::MalformedPdf(format!("XObject dict: {e}")))?
      .clone()
  } else {
    match res_dict.get(b"XObject") {
      Ok(Object::Dictionary(d)) => d.clone(),
      _ => Dictionary::new(),
    }
  };

  let mut chosen = String::from("CodeCard1");
  for idx in 1..10_000 {
    let candidate = format!("CodeCard{idx}");
    if !xobj_dict.has(candidate.as_bytes()) {
      chosen = candidate;
      break;
    }
  }
  xobj_dict.set(chosen.as_bytes(), Object::Reference(form_id));

  if let Some(xid) = xobj_ref {
    doc.objects.insert(xid, Object::Dictionary(xobj_dict));
  } else {
    res_dict.set("XObject", Object::Dictionary(xobj_dict));
  }

  if let Some(rid) = resources_ref {
    doc.objects.insert(rid, Object::Dictionary(res_dict));
  } else {
    let page_obj = doc
      .get_object_mut(page_id)
      .map_err(|e| PdfOverlayError::MalformedPdf(format!("mut page dict: {e}")))?;
    let page_dict = page_obj
      .as_dict_mut()
      .map_err(|e| PdfOverlayError::MalformedPdf(format!("page dict mut: {e}")))?;
    page_dict.set("Resources", Object::Dictionary(res_dict));
  }

  Ok(chosen)
}

fn append_page_content_stream(
  doc: &mut PdfDoc,
  page_id: ObjectId,
  stamp_id: ObjectId,
) -> Result<(), PdfOverlayError> {
  // Wrap any existing page content in `q` / `Q` guards so unclosed transforms from the
  // existing PDF never skew the overlaid Form XObject.
  let open_q_id = doc.add_object(Object::Stream(Stream::new(
    Dictionary::new(),
    b"q\n".to_vec(),
  )));
  let close_q_id = doc.add_object(Object::Stream(Stream::new(
    Dictionary::new(),
    b"\nQ\n".to_vec(),
  )));

  let existing = {
    let page_dict = doc
      .get_dictionary(page_id)
      .map_err(|e| PdfOverlayError::MalformedPdf(format!("page dict: {e}")))?;
    page_dict.get(b"Contents").ok().cloned()
  };

  let mut streams: Vec<Object> = Vec::new();
  match existing {
    Some(Object::Reference(rid)) => {
      // `rid` may point to either a Stream or an Array of Stream references.
      if let Ok(Object::Array(arr)) = doc.get_object(rid).cloned() {
        streams.push(Object::Reference(open_q_id));
        streams.extend(arr);
        streams.push(Object::Reference(close_q_id));
      } else {
        streams.push(Object::Reference(open_q_id));
        streams.push(Object::Reference(rid));
        streams.push(Object::Reference(close_q_id));
      }
    }
    Some(Object::Array(arr)) => {
      streams.push(Object::Reference(open_q_id));
      streams.extend(arr);
      streams.push(Object::Reference(close_q_id));
    }
    _ => {}
  }
  streams.push(Object::Reference(stamp_id));

  let page_obj = doc
    .get_object_mut(page_id)
    .map_err(|e| PdfOverlayError::MalformedPdf(format!("mut page dict: {e}")))?;
  let page_dict = page_obj
    .as_dict_mut()
    .map_err(|e| PdfOverlayError::MalformedPdf(format!("page dict mut: {e}")))?;
  page_dict.set("Contents", Object::Array(streams));
  Ok(())
}

fn obj_as_f32(obj: &Object) -> Result<f32, PdfOverlayError> {
  match obj {
    Object::Real(v) => Ok(*v),
    Object::Integer(v) => Ok(*v as f32),
    other => Err(PdfOverlayError::MalformedPdf(format!(
      "expected numeric MediaBox entry, got {other:?}"
    ))),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use lopdf::dictionary;

  const FIXTURE_PPT: &str = include_str!("../../tests/fixtures/ppt-tokio-mutex.codecard.yaml");
  const FIXTURE_DIFF: &str =
    include_str!("../../tests/fixtures/diff-auth-constant-time.codecard.yaml");

  /// Builds a valid 2-page A4 (595×842 pt) PDF containing crisp built-in Helvetica headings.
  fn build_sample_two_page_a4_pdf() -> Vec<u8> {
    let mut doc = PdfDoc::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
      "Type" => "Font",
      "Subtype" => "Type1",
      "BaseFont" => "Helvetica-Bold",
    });
    let resources_id = doc.add_object(dictionary! {
      "Font" => dictionary! { "F1" => font_id },
    });

    let p1_content = doc.add_object(Stream::new(
      dictionary! {},
      b"BT /F1 18 Tf 48 790 Td (Technical Report - Page 1: Rust Async Mutex Pattern) Tj ET\n0.85 0.88 0.92 RG 1 w 48 775 m 547 775 l S\n".to_vec(),
    ));
    let p1_id = doc.add_object(dictionary! {
      "Type" => "Page",
      "Parent" => pages_id,
      "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
      "Resources" => resources_id,
      "Contents" => p1_content,
    });

    let p2_content = doc.add_object(Stream::new(
      dictionary! {},
      b"BT /F1 18 Tf 48 790 Td (Technical Report - Page 2: Unmodified Appendix) Tj ET\n".to_vec(),
    ));
    let p2_id = doc.add_object(dictionary! {
      "Type" => "Page",
      "Parent" => pages_id,
      "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
      "Resources" => resources_id,
      "Contents" => p2_content,
    });

    doc.objects.insert(
      pages_id,
      Object::Dictionary(dictionary! {
        "Type" => "Pages",
        "Kids" => vec![p1_id.into(), p2_id.into()],
        "Count" => 2,
      }),
    );
    let catalog_id = doc.add_object(dictionary! {
      "Type" => "Catalog",
      "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).expect("save sample A4 pdf");
    bytes
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn overlays_two_pure_vector_cards_onto_existing_two_page_a4_pdf_with_zero_rasters() {
    let base_pdf = build_sample_two_page_a4_pdf();
    let pages = inspect_pdf_pages(&base_pdf).expect("inspect base pdf");
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].width_pt, 595.0);
    assert_eq!(pages[0].height_pt, 842.0);

    let doc1 = Document::parse(FIXTURE_PPT).expect("parse ppt fixture");
    let doc2 = Document::parse(FIXTURE_DIFF).expect("parse diff fixture");
    let mut engine = TextEngine::with_default_fonts();

    // Stamp first vector card into top whitespace slot on page 1.
    let (pdf_after_1, sum1) = overlay_document_on_pdf(
      &base_pdf,
      &doc1,
      0,
      &mut engine,
      &PdfOverlayPlacement {
        page: 1,
        x_pt: 48.0,
        y_pt: 96.0,
        width_pt: 499.0,
        height_pt: Some(300.0),
        origin: PdfCoordOrigin::TopLeft,
      },
    )
    .expect("overlay card 1");
    assert_eq!(sum1.form_xobject_name, "CodeCard1");
    assert!(sum1.placed_width_pt <= 499.1 && sum1.placed_height_pt <= 300.1);

    // Stamp second vector card into lower whitespace slot on the same page 1.
    let (pdf_after_2, sum2) = overlay_document_on_pdf(
      &pdf_after_1,
      &doc2,
      0,
      &mut engine,
      &PdfOverlayPlacement {
        page: 1,
        x_pt: 48.0,
        y_pt: 430.0,
        width_pt: 499.0,
        height_pt: Some(320.0),
        origin: PdfCoordOrigin::TopLeft,
      },
    )
    .expect("overlay card 2");
    assert_eq!(sum2.form_xobject_name, "CodeCard2");

    // Re-parse merged PDF and verify structure + 0 raster `/Subtype /Image` XObjects.
    assert!(pdf_after_2.starts_with(b"%PDF-"));
    let reloaded = inspect_pdf_pages(&pdf_after_2).expect("reload merged pdf");
    assert_eq!(reloaded.len(), 2);

    let has_form_xobj = pdf_after_2
      .windows(b"/Subtype /Form".len())
      .any(|w| w == b"/Subtype /Form")
      || pdf_after_2
        .windows(b"/Subtype/Form".len())
        .any(|w| w == b"/Subtype/Form");
    assert!(has_form_xobj, "expected embedded pure-vector Form XObject");

    let has_raster_img = pdf_after_2
      .windows(b"/Subtype /Image".len())
      .any(|w| w == b"/Subtype /Image")
      || pdf_after_2
        .windows(b"/Subtype/Image".len())
        .any(|w| w == b"/Subtype/Image");
    assert!(
      !has_raster_img,
      "overlaid PDF MUST contain 0 raster /Subtype /Image XObjects"
    );

    // Out-of-bounds page fails fast cleanly.
    let oob = overlay_document_on_pdf(
      &base_pdf,
      &doc1,
      0,
      &mut engine,
      &PdfOverlayPlacement {
        page: 9,
        x_pt: 40.0,
        y_pt: 40.0,
        width_pt: 300.0,
        height_pt: None,
        origin: PdfCoordOrigin::TopLeft,
      },
    );
    assert!(matches!(oob, Err(PdfOverlayError::PageOutOfBounds { .. })));
  }
}
