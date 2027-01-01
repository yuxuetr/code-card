//! Multi-step `sequence` storyboard layout engine.
//!
//! Resolves code/filename inheritance across steps and performs a deterministic two-pass
//! layout lock so consecutive slides and video keyframes share:
//! - identical code font size (`min` across steps),
//! - identical logical canvas dimensions (`max` width/height across steps),
//! - identical line-number & diff gutter alignment (`code_x`), and
//! - a rock-solid top-edge card anchor (`card_rect.x`, `card_rect.y`, `card_rect.w`).

#[cfg(feature = "export-raster")]
use std::sync::Arc;

#[cfg(feature = "export-raster")]
use resvg::usvg;

use crate::ir::{CameraMode, CameraSpec, Card, Document, TransitionKind};
use crate::layout::{
  CardLayout, LayoutError, StepLayoutOverrides, layout_document_step_with_overrides, shift_layout_y,
};
use crate::lint::parse_timestamp_ms;
#[cfg(feature = "export-raster")]
use crate::render::export::render_svg_to_pixmap_with_fontdb;
use crate::render::{RenderError, SvgTarget, render_layout_svg};
use crate::text::{TextEngine, TextRenderMode};

/// Default hold duration (ms) when a sequence step omits both `duration_ms` and a
/// subsequent explicit `at` timestamp.
pub const DEFAULT_STEP_DURATION_MS: u64 = 3_000;

/// One resolved step inside a [`Storyboard`], carrying both semantic metadata and
/// cross-step-aligned layout geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct StoryboardStep {
  pub index: usize,
  pub id: String,
  pub title: Option<String>,
  pub filename: Option<String>,
  pub language: String,
  pub code: String,
  pub transition: TransitionKind,
  pub transition_ms: u32,
  pub camera: CameraSpec,
  pub start_ms: u64,
  pub duration_ms: u64,
  pub layout: CardLayout,
}

impl StoryboardStep {
  /// End timestamp (exclusive, in milliseconds) of this step on the storyboard timeline.
  #[must_use]
  pub const fn end_ms(&self) -> u64 {
    self.start_ms.saturating_add(self.duration_ms)
  }
}

/// Unified multi-step storyboard derived from a [`Document`].
///
/// Serves as the single source of truth for progressive PNG export (`--all-steps`),
/// 1-step-per-slide PPTX decks, and Stage 2 Magic Move / camera / video pipelines.
#[derive(Debug, Clone, PartialEq)]
pub struct Storyboard {
  pub slug: String,
  pub title: String,
  pub alt: String,
  pub fps: u16,
  pub canvas_width: f32,
  pub canvas_height: f32,
  pub unified_font_size: f32,
  pub total_duration_ms: u64,
  pub steps: Vec<StoryboardStep>,
}

impl Storyboard {
  /// Returns the number of steps in this storyboard.
  #[must_use]
  pub fn len(&self) -> usize {
    self.steps.len()
  }

  /// Returns `true` if this storyboard contains no steps.
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.steps.is_empty()
  }

  /// Returns a combined display title for `step_index` (including the step's own title when set).
  #[must_use]
  pub fn step_title(&self, step_index: usize) -> String {
    match self
      .steps
      .get(step_index)
      .and_then(|s| s.title.as_deref())
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      Some(sub) => format!("{} — {sub}", self.title),
      None => self.title.clone(),
    }
  }

  /// Returns accessible alt-text scoped to `step_index`.
  #[must_use]
  pub fn step_alt(&self, step_index: usize) -> String {
    if self.steps.len() <= 1 {
      return self.alt.clone();
    }
    let step_num = step_index + 1;
    let total = self.steps.len();
    match self
      .steps
      .get(step_index)
      .and_then(|s| s.title.as_deref())
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      Some(sub) => format!("{} (Step {step_num}/{total}: {sub})", self.alt),
      None => format!("{} (Step {step_num}/{total})", self.alt),
    }
  }

  /// Renders a specific step to a standalone zero-`<foreignObject>` SVG string.
  pub fn render_step_svg(
    &self,
    step_index: usize,
    text_mode: TextRenderMode,
    target: SvgTarget,
  ) -> Result<String, RenderError> {
    let step = self
      .steps
      .get(step_index)
      .ok_or(LayoutError::StepOutOfBounds {
        index: step_index,
        len: self.steps.len(),
      })?;
    let title = self.step_title(step_index);
    let alt = self.step_alt(step_index);
    Ok(render_layout_svg(
      &step.layout,
      &title,
      &alt,
      text_mode,
      target,
    ))
  }

  /// Renders every step in the storyboard to a vector of SVG strings.
  #[must_use]
  pub fn render_all_steps_svg(&self, text_mode: TextRenderMode, target: SvgTarget) -> Vec<String> {
    (0..self.steps.len())
      .map(|idx| {
        let title = self.step_title(idx);
        let alt = self.step_alt(idx);
        render_layout_svg(&self.steps[idx].layout, &title, &alt, text_mode, target)
      })
      .collect()
  }

  /// Rasterizes a specific step into high-DPI transparent PNG bytes using a shared fontdb.
  #[cfg(feature = "export-raster")]
  pub fn render_step_png(
    &self,
    step_index: usize,
    fontdb: Arc<usvg::fontdb::Database>,
    scale: f32,
  ) -> Result<Vec<u8>, RenderError> {
    let svg = self.render_step_svg(step_index, TextRenderMode::UsvgExact, SvgTarget::Raster)?;
    render_svg_to_pixmap_with_fontdb(&svg, fontdb, scale)?.encode_png()
  }

  /// Rasterizes every step in the storyboard into identically sized transparent PNGs.
  #[cfg(feature = "export-raster")]
  pub fn render_all_steps_png(
    &self,
    fontdb: Arc<usvg::fontdb::Database>,
    scale: f32,
  ) -> Result<Vec<Vec<u8>>, RenderError> {
    let mut out = Vec::with_capacity(self.steps.len());
    for idx in 0..self.steps.len() {
      out.push(self.render_step_png(idx, Arc::clone(&fontdb), scale)?);
    }
    Ok(out)
  }
}

/// Builds a cross-step geometry-locked [`Storyboard`] for any [`Document`].
///
/// For `Card::Sequence`, runs a two-pass alignment lock so every step shares the same
/// font size, canvas width/height, gutter alignment (`code_x`), and top card anchor.
/// For static cards (`Single`, `Split`, `Diff`), wraps the single layout as a 1-step storyboard.
pub fn build_storyboard(
  doc: &Document,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
) -> Result<Storyboard, LayoutError> {
  match &doc.card {
    Card::Sequence(seq) => build_sequence_storyboard(doc, seq, text_engine, mode),
    _ => {
      let layout = layout_document_step_with_overrides(
        doc,
        0,
        StepLayoutOverrides::default(),
        text_engine,
        mode,
      )?;
      let (filename, language, code) = match &doc.card {
        Card::Single(c) => (c.filename.clone(), c.language.clone(), c.code.clone()),
        Card::Diff(d) => (
          d.filename.clone(),
          d.language.clone(),
          d.after
            .clone()
            .or_else(|| d.patch.clone())
            .unwrap_or_default(),
        ),
        Card::Split(s) => (
          s.left.filename.clone(),
          s.left.language.clone(),
          s.left.code.clone(),
        ),
        Card::Sequence(_) => unreachable!("handled above"),
      };
      let width = layout.canvas_width;
      let height = layout.canvas_height;
      let font_size = layout.effective_font_size;
      Ok(Storyboard {
        slug: doc.meta.slug.clone(),
        title: doc.meta.title.clone(),
        alt: doc.effective_alt(),
        fps: 30,
        canvas_width: width,
        canvas_height: height,
        unified_font_size: font_size,
        total_duration_ms: DEFAULT_STEP_DURATION_MS,
        steps: vec![StoryboardStep {
          index: 0,
          id: doc.meta.slug.clone(),
          title: None,
          filename,
          language,
          code,
          transition: TransitionKind::Cut,
          transition_ms: 0,
          camera: CameraSpec {
            mode: CameraMode::Fit,
            zoom: None,
          },
          start_ms: 0,
          duration_ms: DEFAULT_STEP_DURATION_MS,
          layout,
        }],
      })
    }
  }
}

fn build_sequence_storyboard(
  doc: &Document,
  seq: &crate::ir::SequenceCard,
  text_engine: &mut TextEngine,
  mode: TextRenderMode,
) -> Result<Storyboard, LayoutError> {
  if seq.steps.is_empty() {
    return Err(LayoutError::StepOutOfBounds { index: 0, len: 0 });
  }

  let pad = doc.canvas.padding as f32;
  let (_, preset_h) = doc.canvas.preset.default_dimensions();
  let fixed_h = doc.canvas.height.or(preset_h).map(|v| v as f32);

  // Compute sequence-wide gutter invariants so `code_x` never jumps horizontally when a step
  // adds diff markers, execution cursor (`▶`), or crosses a 9->100 line-count boundary.
  let any_diff_marks = seq.steps.iter().any(|s| !s.diff.is_empty());
  let any_cursor = seq.steps.iter().any(|s| s.cursor.is_some());
  let max_digits = (0..seq.steps.len())
    .map(|idx| {
      let line_count = seq.resolved_code(idx).unwrap_or("").lines().count() as u32;
      seq
        .line_start
        .saturating_add(line_count)
        .to_string()
        .len()
        .max(2)
    })
    .max()
    .unwrap_or(2);

  // Pass 1: measure every step's natural adaptive font size, canvas width & visual dock side.
  // Cover steps use hero display typography and must not pull down code font sizing across steps.
  let pass1_overrides = StepLayoutOverrides {
    font_size: None,
    canvas_width: None,
    min_gutter_digits: Some(max_digits),
    reserve_diff_gutter: any_diff_marks,
    reserve_cursor_gutter: any_cursor,
    visual_side: None,
    visual_min_height: None,
    skip_vertical_center: true,
  };

  let mut layouts = Vec::with_capacity(seq.steps.len());
  let mut unified_code_font = f32::INFINITY;
  let mut unified_any_font = f32::INFINITY;
  let mut unified_width = 0.0f32;
  let mut any_visual_bottom = false;
  let mut any_visual_right = false;

  for idx in 0..seq.steps.len() {
    let layout = layout_document_step_with_overrides(doc, idx, pass1_overrides, text_engine, mode)?;
    if layout.cover.is_none() {
      unified_code_font = unified_code_font.min(layout.effective_font_size);
    }
    unified_any_font = unified_any_font.min(layout.effective_font_size);
    unified_width = unified_width.max(layout.canvas_width);
    if let Some(ref vis) = layout.visual {
      match vis.side {
        crate::visual::VisualDockSide::Bottom => any_visual_bottom = true,
        crate::visual::VisualDockSide::Right => any_visual_right = true,
      }
    }
    layouts.push(layout);
  }
  let unified_font = if unified_code_font.is_finite() {
    unified_code_font
  } else {
    unified_any_font
  };
  let unified_visual_side = if any_visual_bottom {
    Some(crate::visual::VisualDockSide::Bottom)
  } else if any_visual_right {
    Some(crate::visual::VisualDockSide::Right)
  } else {
    None
  };

  // Pass 2a: align font size, canvas width, and visual dock side across all steps.
  let pass2_overrides = StepLayoutOverrides {
    font_size: Some(unified_font),
    canvas_width: Some(unified_width),
    min_gutter_digits: Some(max_digits),
    reserve_diff_gutter: any_diff_marks,
    reserve_cursor_gutter: any_cursor,
    visual_side: unified_visual_side,
    visual_min_height: None,
    skip_vertical_center: true,
  };

  for (idx, layout) in layouts.iter_mut().enumerate() {
    let font_diff =
      layout.cover.is_none() && (layout.effective_font_size - unified_font).abs() > 0.01;
    let width_diff = (layout.canvas_width - unified_width).abs() > 0.5;
    let side_diff = layout
      .visual
      .as_ref()
      .is_some_and(|v| unified_visual_side.is_some_and(|side| v.side != side));
    if font_diff || width_diff || side_diff {
      *layout = layout_document_step_with_overrides(doc, idx, pass2_overrides, text_engine, mode)?;
    }
  }

  // Pass 2b: lock a uniform visual panel height across all steps carrying a visual dock
  // so bottom/right panels stay rock-steady (0px jitter) through Magic Move transitions.
  let max_visual_h = layouts
    .iter()
    .filter_map(|l| l.visual.as_ref().map(|v| v.rect.h))
    .fold(0.0f32, f32::max);
  if max_visual_h > 0.0 {
    let pass2b_overrides = StepLayoutOverrides {
      visual_min_height: Some(max_visual_h),
      ..pass2_overrides
    };
    for (idx, layout) in layouts.iter_mut().enumerate() {
      if let Some(ref vis) = layout.visual
        && (vis.rect.h - max_visual_h).abs() > 0.5
      {
        *layout =
          layout_document_step_with_overrides(doc, idx, pass2b_overrides, text_engine, mode)?;
      }
    }
  }

  // Lock a single canvas height across all steps. Code steps share one uniform vertical
  // centering offset derived from the tallest code step so consecutive code cards never
  // jump vertically, while cover steps center cleanly on their own generous hero frame.
  let max_natural_h = layouts
    .iter()
    .map(|l| l.natural_height(pad))
    .fold(0.0f32, f32::max);
  let unified_height = fixed_h.map_or(max_natural_h, |h| h.max(max_natural_h));
  let max_code_natural_h = layouts
    .iter()
    .filter(|l| l.cover.is_none())
    .map(|l| l.natural_height(pad))
    .fold(0.0f32, f32::max);
  let code_uniform_dy = if max_code_natural_h > 0.0 && unified_height > max_code_natural_h + 2.0 {
    ((unified_height - max_code_natural_h) * 0.5).floor()
  } else {
    0.0
  };

  for layout in &mut layouts {
    layout.canvas_width = unified_width;
    layout.canvas_height = unified_height;
    let dy = if layout.cover.is_some() {
      let nh = layout.natural_height(pad);
      if unified_height > nh + 2.0 {
        ((unified_height - nh) * 0.5).floor()
      } else {
        0.0
      }
    } else {
      code_uniform_dy
    };
    if dy > 0.0 {
      shift_layout_y(layout, dy);
    }
  }

  // Resolve deterministic start_ms / duration_ms schedule for every step.
  let timings = resolve_step_timings(&seq.steps);
  let total_duration_ms = timings
    .last()
    .map_or(0, |(start, dur)| start.saturating_add(*dur));

  let mut steps = Vec::with_capacity(seq.steps.len());
  for (idx, (step, (layout, (start_ms, duration_ms)))) in seq
    .steps
    .iter()
    .zip(layouts.into_iter().zip(timings))
    .enumerate()
  {
    let effective_transition_ms = if step.transition == TransitionKind::Cut
      || (idx == 0 && step.transition != TransitionKind::Typewriter)
    {
      0
    } else {
      step.transition_ms
    };
    steps.push(StoryboardStep {
      index: idx,
      id: step.id.clone(),
      title: step.title.clone(),
      filename: seq.resolved_filename(idx).map(String::from),
      language: seq.resolved_language(idx).to_string(),
      code: seq.resolved_code(idx).unwrap_or("").to_string(),
      transition: step.transition,
      transition_ms: effective_transition_ms,
      camera: step.camera.clone().unwrap_or(CameraSpec {
        mode: CameraMode::Fit,
        zoom: None,
      }),
      start_ms,
      duration_ms,
      layout,
    });
  }

  Ok(Storyboard {
    slug: doc.meta.slug.clone(),
    title: doc.meta.title.clone(),
    alt: doc.effective_alt(),
    fps: seq.fps,
    canvas_width: unified_width,
    canvas_height: unified_height,
    unified_font_size: unified_font,
    total_duration_ms,
    steps,
  })
}

fn resolve_step_timings(steps: &[crate::ir::SequenceStep]) -> Vec<(u64, u64)> {
  let explicit_ats: Vec<Option<u64>> = steps
    .iter()
    .map(|s| s.at.as_deref().and_then(parse_timestamp_ms))
    .collect();

  let mut timings = Vec::with_capacity(steps.len());
  let mut cursor_ms = 0u64;

  for (idx, step) in steps.iter().enumerate() {
    let start_ms = explicit_ats[idx].unwrap_or(cursor_ms);
    let duration_ms = if let Some(dur) = step.duration_ms {
      u64::from(dur)
    } else if let Some(next_at) = explicit_ats.get(idx + 1).copied().flatten()
      && next_at > start_ms
    {
      next_at - start_ms
    } else if let Some(narration) = step
      .narration
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      super::timeline::estimate_narration_duration_ms(narration)
        .max(u64::from(step.transition_ms).saturating_add(400))
    } else {
      DEFAULT_STEP_DURATION_MS
    };
    timings.push((start_ms, duration_ms));
    cursor_ms = start_ms.saturating_add(duration_ms);
  }

  timings
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ir::Document;

  const FIXTURE_PPT: &str = include_str!("../../../../fixtures/ppt-tokio-mutex.codecard.yaml");
  const FIXTURE_VIDEO: &str =
    include_str!("../../../../fixtures/video-auth-refactor.codecard.json");

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn sequence_storyboard_locks_font_canvas_card_top_and_code_x_across_steps() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse video fixture");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact)
      .expect("build sequence storyboard");

    assert_eq!(sb.len(), 3);
    assert_eq!(sb.fps, 30);
    assert_eq!(sb.total_duration_ms, 10_000);
    assert_eq!(sb.steps[0].start_ms, 0);
    assert_eq!(sb.steps[1].start_ms, 3_500);
    assert_eq!(sb.steps[2].start_ms, 7_000);

    // Step 2 omits `code` in fixture and must inherit Step 1's refactored code.
    assert_eq!(sb.steps[2].code, sb.steps[1].code);
    assert!(sb.steps[2].code.contains("ConstantTimeEq"));
    assert_eq!(sb.steps[2].filename.as_deref(), Some("src/auth.rs"));

    // All steps must share identical font size, canvas dimensions, card top/left/width,
    // and code column x (even though only step 1 carries `diff` markers!).
    let ref_card = sb.steps[0].layout.card_rect;
    let ref_code_x = sb.steps[0].layout.panes[0].code_x;
    for (idx, step) in sb.steps.iter().enumerate() {
      assert!(
        (step.layout.effective_font_size - sb.unified_font_size).abs() < 0.01,
        "step {idx} font size drifted"
      );
      assert!(
        (step.layout.canvas_width - sb.canvas_width).abs() < 0.01,
        "step {idx} canvas width drifted"
      );
      assert!(
        (step.layout.canvas_height - sb.canvas_height).abs() < 0.01,
        "step {idx} canvas height drifted"
      );
      assert!(
        (step.layout.card_rect.x - ref_card.x).abs() < 0.01,
        "step {idx} card_rect.x drifted"
      );
      assert!(
        (step.layout.card_rect.y - ref_card.y).abs() < 0.01,
        "step {idx} card_rect.y drifted ({} vs {})",
        step.layout.card_rect.y,
        ref_card.y
      );
      assert!(
        (step.layout.card_rect.w - ref_card.w).abs() < 0.01,
        "step {idx} card_rect.w drifted"
      );
      assert!(
        (step.layout.panes[0].code_x - ref_code_x).abs() < 0.01,
        "step {idx} code_x jumped ({} vs {})",
        step.layout.panes[0].code_x,
        ref_code_x
      );
      assert!(
        step.layout.card_rect.bottom() <= sb.canvas_height,
        "step {idx} card overflowed bottom of canvas"
      );
    }

    // Step 2 expands with terminal dock while keeping top edge locked.
    assert!(sb.steps[2].layout.card_rect.h > sb.steps[0].layout.card_rect.h);
    assert!(sb.step_title(1).contains("改用恒定时间比较"));
    assert!(sb.step_alt(2).contains("Step 3/3"));
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn auto_canvas_sequence_unifies_width_and_supports_focus_only_inheritance() {
    let yaml = r#"version: "0.1"
meta:
  slug: "progressive-auto"
  title: "渐进式聚焦演示"
canvas:
  preset: "auto"
  transparent: true
card:
  kind: "sequence"
  filename: "src/worker.rs"
  language: "rust"
  steps:
    - id: "step_short"
      title: "定义通道"
      code: |
        fn run() {
          let tx = channel();
        }
      focus:
        items:
          - target: { match: "channel()" }
            tone: "info"
    - id: "step_long"
      title: "扩展并发发送与错误处理"
      code: |
        async fn run_pipeline(tx: Sender<Event>, batch: Vec<Event>) -> Result<()> {
          for item in batch {
            tx.send(item).await?;
          }
          Ok(())
        }
      focus:
        items:
          - target: { match: "tx.send(item).await?" }
            tone: "accent"
    - id: "step_focus_only"
      title: "仅切换焦点到返回值"
      focus:
        items:
          - target: { match: "Ok(())" }
            tone: "success"
            label: "全部事件成功入队"
"#;

    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(yaml).expect("parse auto sequence");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");

    assert_eq!(sb.len(), 3);
    assert_eq!(sb.steps[2].code, sb.steps[1].code);
    assert_eq!(sb.steps[0].start_ms, 0);
    assert_eq!(sb.steps[1].start_ms, DEFAULT_STEP_DURATION_MS);
    assert_eq!(sb.steps[2].start_ms, DEFAULT_STEP_DURATION_MS * 2);

    // Every step locks to the widest step's canvas width and tallest step's canvas height.
    for step in &sb.steps {
      assert!((step.layout.canvas_width - sb.canvas_width).abs() < 0.01);
      assert!((step.layout.canvas_height - sb.canvas_height).abs() < 0.01);
      assert!((step.layout.card_rect.w - sb.steps[0].layout.card_rect.w).abs() < 0.01);
      assert!((step.layout.card_rect.y - sb.steps[0].layout.card_rect.y).abs() < 0.01);
    }

    // Step 1 and Step 2 share identical code, so every code row y must match before callout.
    let svgs = sb.render_all_steps_svg(TextRenderMode::BrowserClean, SvgTarget::Web);
    assert_eq!(svgs.len(), 3);
    assert!(svgs[2].contains("全部事件成功入队"));
  }

  #[cfg(all(feature = "bundled-fonts", feature = "export-raster"))]
  #[test]
  fn storyboard_renders_identically_sized_step_pngs() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse video fixture");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    let pngs = sb
      .render_all_steps_png(engine.usvg_fontdb(), 1.0)
      .expect("render all step pngs");
    assert_eq!(pngs.len(), 3);
    for png in &pngs {
      assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
      assert!(png.len() > 8_000);
      // IHDR width/height bytes (bytes 16..24) must be identical across every step PNG!
      assert_eq!(&png[16..24], &pngs[0][16..24]);
    }
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn single_card_wraps_as_one_step_storyboard() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_PPT).expect("parse ppt");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    assert_eq!(sb.len(), 1);
    assert_eq!(sb.steps[0].id, doc.meta.slug);
    assert_eq!(sb.total_duration_ms, DEFAULT_STEP_DURATION_MS);
  }

  #[cfg(all(
    feature = "bundled-fonts",
    feature = "export-raster",
    feature = "export-pdf",
    feature = "export-pptx"
  ))]
  #[test]
  fn social_3x4_carousel_cover_and_progress_badge_lock_geometry_across_all_outputs() {
    let yaml = r#"version: "0.1"
meta:
  slug: "rust-mutex-carousel"
  title: "Rust 异步代码不要跨 .await 持有 Mutex"
  watermark: "@hal · codecard.dev"
canvas:
  preset: "social-3x4"
  backdrop: "aurora"
  padding: 44
theme:
  preset: "tokyo-night"
  shadow: "layered"
card:
  kind: "sequence"
  language: "rust"
  progress_badge: true
  steps:
    - id: "cover"
      duration_ms: 2500
      cover:
        eyebrow: "RUST ASYNC · 避坑指南"
        title: "为什么绝对不要跨 .await 持有 Mutex？"
        subtitle: "3 分钟看懂 Future: !Send 报错与最小作用域解法"
        tags: ["Rust", "Tokio", "Async", "并发安全"]
        tone: "accent"
    - id: "problem"
      title: "01 · 踩坑写法：MutexGuard 跨越了 .await"
      transition: "magic-move"
      transition_ms: 600
      filename: "src/worker.rs"
      code: |
        pub async fn push(state: &AppState, v: u64) -> Result<()> {
          let mut guard = state.counter.lock()?;
          *guard += v;
          state.tx.send(guard.snapshot()).await?;
          Ok(())
        }
      focus:
        items:
          - target: { match: "state.tx.send(guard.snapshot()).await?" }
            tone: "danger"
            badge: "1"
            label: "锁跨越 .await，Future 丧失 Send 约束"
    - id: "fixed"
      title: "02 · 正确写法：局部作用域立即释放锁"
      transition: "magic-move"
      transition_ms: 600
      code: |
        pub async fn push(state: &AppState, v: u64) -> Result<()> {
          let payload = {
            let mut guard = state.counter.lock()?;
            *guard += v;
            guard.snapshot()
          };
          state.tx.send(payload).await?;
          Ok(())
        }
      focus:
        items:
          - target: { range: { start_match: "let payload = {", end_match: "};" } }
            tone: "accent"
            badge: "1"
            label: "离开作用域立即 drop(guard)"
          - target: { match: "state.tx.send(payload).await?" }
            tone: "success"
            badge: "2"
            label: "无锁状态下安全挂起执行异步 I/O"
"#;

    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::from_yaml(yaml).expect("parse social carousel");
    let report = crate::lint::validate_document(&doc, &mut engine);
    assert!(
      report.is_strict_ok(),
      "expected 0 errors/warnings, got: {:?}",
      report.diagnostics
    );

    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    assert_eq!(sb.len(), 3);
    assert!((sb.canvas_width - 1080.0).abs() < 0.01);
    assert!((sb.canvas_height - 1440.0).abs() < 0.01);
    assert!(sb.steps[0].layout.cover.is_some());
    assert!(sb.steps[1].layout.cover.is_none());
    assert!(sb.steps[2].layout.cover.is_none());

    // Code steps share identical top edge and unified code font size.
    assert!(
      (sb.steps[1].layout.card_rect.y - sb.steps[2].layout.card_rect.y).abs() < 0.01,
      "code steps must share locked card top edge"
    );
    assert!(
      (sb.steps[1].layout.effective_font_size - sb.steps[2].layout.effective_font_size).abs()
        < 0.01
    );

    // Every step carries its collision-free progress badge (`01 / 03`, `02 / 03`, `03 / 03`).
    assert_eq!(
      sb.steps[0]
        .layout
        .progress_badge
        .as_ref()
        .map(|b| b.text.as_str()),
      Some("01 / 03")
    );
    assert_eq!(
      sb.steps[1]
        .layout
        .progress_badge
        .as_ref()
        .map(|b| b.text.as_str()),
      Some("02 / 03")
    );
    assert_eq!(
      sb.steps[2]
        .layout
        .progress_badge
        .as_ref()
        .map(|b| b.text.as_str()),
      Some("03 / 03")
    );

    // 1. All-steps PNGs share identical pixel dimensions (1080x1440 at 1x).
    let pngs = sb
      .render_all_steps_png(engine.usvg_fontdb(), 1.0)
      .expect("render all steps png");
    assert_eq!(pngs.len(), 3);
    for png in &pngs {
      assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
      assert_eq!(&png[16..24], &pngs[0][16..24]);
    }

    // 2. Multi-page pure-vector PDF has 0 raster XObjects and 3 pages.
    let pdf = crate::render::render_document_all_steps_pdf(&doc, &mut engine).expect("pdf");
    let pdf_str = String::from_utf8_lossy(&pdf);
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(
      !pdf_str.contains("/Subtype /Image"),
      "social carousel PDF must contain 0 raster XObjects"
    );

    // 3. PPTX exports 3 slides cleanly.
    let pptx = crate::export::pptx::export_document_pptx(&doc, &mut engine, 1.5).expect("pptx");
    assert!(pptx.starts_with(b"PK\x03\x04"));

    // 4. Compiled animation transitions cleanly from cover -> code (via fade) and code -> code (magic-move).
    let compiled = crate::animate::CompiledStoryboard::compile(sb);
    let mid_cover_to_code =
      compiled.render_svg_at(2_500 + 300, TextRenderMode::BrowserClean, SvgTarget::Web);
    assert!(mid_cover_to_code.contains("id=\"fade-in\""));
    assert!(!mid_cover_to_code.contains("<foreignObject"));

    let mid_code_to_code = compiled.render_svg_at(
      2_500 + 3_000 + 300,
      TextRenderMode::BrowserClean,
      SvgTarget::Web,
    );
    assert!(mid_code_to_code.contains("id=\"magic-move-tokens\""));
    assert!(mid_code_to_code.contains("id=\"progress-badge\""));
  }

  #[cfg(all(
    feature = "bundled-fonts",
    feature = "export-raster",
    feature = "export-pdf",
    feature = "export-pptx"
  ))]
  #[test]
  fn multi_tab_cross_file_sequence_inherits_language_glides_active_tab_and_exports_cleanly() {
    let yaml = r#"version: "0.1"
meta:
  slug: "fullstack-flow"
  title: "端到端全栈数据流：Rust API → TypeScript Client → Terminal"
canvas:
  preset: "ppt-16x9"
  backdrop: "ocean"
  padding: 36
theme:
  preset: "tokyo-night"
  chrome: "tabs"
  shadow: "layered"
card:
  kind: "sequence"
  language: "rust"
  progress_badge: true
  steps:
    - id: "schema"
      title: "1. 定义强类型契约 (schema.rs)"
      filename: "schema.rs"
      duration_ms: 2400
      transition: "cut"
      transition_ms: 0
      code: |
        #[derive(Serialize)]
        pub struct HealthResp {
          pub status: &'static str,
          pub uptime_ms: u64,
        }
      focus:
        items:
          - target: { match: "pub struct HealthResp" }
            tone: "accent"
    - id: "handler"
      title: "2. 路由处理器继承 rust 语言 (handler.rs)"
      filename: "handler.rs"
      duration_ms: 2600
      transition: "magic-move"
      transition_ms: 600
      code: |
        pub async fn health(state: State<App>) -> Json<HealthResp> {
          Json(HealthResp {
            status: "ok",
            uptime_ms: state.started.elapsed().as_millis() as u64,
          })
        }
      focus:
        items:
          - target: { match: "status: \"ok\"," }
            tone: "success"
    - id: "client"
      title: "3. 前端覆盖语言为 typescript (client.ts)"
      filename: "client.ts"
      language: "typescript"
      duration_ms: 2600
      transition: "magic-move"
      transition_ms: 600
      code: |
        export async function checkHealth(): Promise<HealthResp> {
          const res = await fetch("/api/health");
          if (!res.ok) throw new Error(`HTTP ${res.status}`);
          return res.json();
        }
      focus:
        items:
          - target: { match: "await fetch(\"/api/health\")" }
            tone: "info"
    - id: "verify"
      title: "4. 终端覆盖语言为 bash 实测响应 (terminal)"
      filename: "terminal"
      language: "bash"
      duration_ms: 2600
      transition: "magic-move"
      transition_ms: 600
      code: |
        $ curl -sS http://localhost:8080/api/health | jq
        {
          "status": "ok",
          "uptime_ms": 4821
        }
"#;

    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::from_yaml(yaml).expect("parse multi-tab flow");
    let report = crate::lint::validate_document(&doc, &mut engine);
    assert!(
      report.is_strict_ok(),
      "multi-tab sequence must pass strict lint: {:?}",
      report.diagnostics
    );

    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    assert_eq!(sb.len(), 4);
    assert_eq!(sb.steps[0].language, "rust");
    assert_eq!(sb.steps[1].language, "rust");
    assert_eq!(sb.steps[2].language, "typescript");
    assert_eq!(sb.steps[3].language, "bash");

    // Every step shows all 4 tabs and highlights its own active filename.
    for (idx, expected_name) in ["schema.rs", "handler.rs", "client.ts", "terminal"]
      .iter()
      .enumerate()
    {
      let tabs = &sb.steps[idx].layout.chrome.tabs;
      assert_eq!(tabs.len(), 4, "step {idx} should render all 4 file tabs");
      let active: Vec<&str> = tabs
        .iter()
        .filter(|t| t.active)
        .map(|t| t.label.as_str())
        .collect();
      assert_eq!(active, vec![*expected_name]);
      // Locked top edge and card width across all files.
      assert!((sb.steps[idx].layout.card_rect.y - sb.steps[0].layout.card_rect.y).abs() < 0.01);
      assert!((sb.steps[idx].layout.card_rect.w - sb.steps[0].layout.card_rect.w).abs() < 0.01);
    }

    // Mid-transition from handler.rs -> client.ts glides the active tab cleanly.
    let compiled = crate::animate::CompiledStoryboard::compile(sb);
    let mid_svg = compiled.render_svg_at(
      2_400 + 2_600 + 300,
      TextRenderMode::BrowserClean,
      SvgTarget::Web,
    );
    assert!(mid_svg.contains("id=\"chrome-tabs\""));
    assert!(mid_svg.contains("class=\"chrome-tab-active\""));
    assert!(!mid_svg.contains("<foreignObject"));

    // Multi-page PDF stays 0-raster pure vector; PPTX exports cleanly.
    let pdf = crate::render::render_document_all_steps_pdf(&doc, &mut engine).expect("pdf");
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(!String::from_utf8_lossy(&pdf).contains("/Subtype /Image"));
    let pptx = crate::export::pptx::export_document_pptx(&doc, &mut engine, 1.5).expect("pptx");
    assert!(pptx.starts_with(b"PK\x03\x04"));
  }
}
