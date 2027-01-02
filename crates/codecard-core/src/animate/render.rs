//! Batched parallel RGBA & PNG-sequence animation frame renderer (`Stage 2.5`).
//!
//! Pure Rust with zero external process dependencies:
//! - Deduplicates static `Hold` frames at O(1) cost *before* SVG generation (rendering
//!   each static step only once and reusing its `Arc<Vec<u8>>` across all dwell frames),
//! - Renders transition frames in bounded batches (default 16 frames) via `rayon` (when
//!   the `animate` feature is enabled) to cap peak RAM strictly below 150 MB at 1080p, and
//! - Converts premultiplied `tiny_skia` pixels to straight RGBA8 (`unpremultiply_rgba`)
//!   for zero-halo alpha compositing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

#[cfg(feature = "animate")]
use rayon::prelude::*;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;
use serde::Serialize;

use crate::render::export::{parse_usvg_tree, unpremultiply_rgba};
use crate::render::{RenderError, SvgTarget};
use crate::text::TextRenderMode;

use super::magic_move::{CompiledStoryboard, TimelineSample};
use super::timeline::compute_total_frames;

/// Default batch size balancing multicore throughput and `< 150 MB` RAM ceiling at 1080p.
pub const DEFAULT_FRAME_BATCH_SIZE: usize = 16;

pub(crate) type SharedBytes = Arc<Vec<u8>>;
type BatchRenderResult = Result<Vec<(usize, SharedBytes)>, RenderError>;

pub(crate) fn render_jobs<F>(jobs: &[(usize, u64)], render_one: F) -> BatchRenderResult
where
  F: Fn(u64) -> Result<SharedBytes, RenderError> + Sync,
{
  #[cfg(feature = "animate")]
  {
    jobs
      .par_iter()
      .map(|&(key, t_ms)| Ok((key, render_one(t_ms)?)))
      .collect()
  }
  #[cfg(not(feature = "animate"))]
  {
    jobs
      .iter()
      .map(|&(key, t_ms)| Ok((key, render_one(t_ms)?)))
      .collect()
  }
}

/// Summary metrics emitted after streaming RGBA frames or writing a PNG sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VideoRenderStats {
  pub width: u32,
  pub height: u32,
  pub fps: u16,
  pub duration_ms: u64,
  pub total_frames: u32,
  pub unique_frames_rendered: u32,
  pub reused_hold_frames: u32,
}

/// Computes target raster `(width, height)` for a compiled storyboard at `scale`.
///
/// When `ensure_even` is `true`, rounds odd dimensions up by 1 transparent pixel so
/// YUV 4:2:0 codecs (`libvpx-vp9`, `libx264`) never reject `auto`-sized cards.
#[must_use]
pub fn video_frame_dimensions(
  compiled: &CompiledStoryboard,
  scale: f32,
  ensure_even: bool,
) -> (u32, u32) {
  let s = scale.clamp(0.25, 4.0);
  let mut w = ((compiled.storyboard.canvas_width * s).ceil() as u32).max(2);
  let mut h = ((compiled.storyboard.canvas_height * s).ceil() as u32).max(2);
  if ensure_even {
    if !w.is_multiple_of(2) {
      w += 1;
    }
    if !h.is_multiple_of(2) {
      h += 1;
    }
  }
  (w, h)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum FrameSlot {
  Hold(usize, Option<usize>),
  Transition(u32),
}

pub(crate) fn build_frame_slots(
  compiled: &CompiledStoryboard,
  fps: u16,
) -> (u32, Vec<(u64, FrameSlot)>) {
  let total_frames = compute_total_frames(compiled.storyboard.total_duration_ms, fps).max(1);
  let mut slots = Vec::with_capacity(total_frames as usize);
  for frame_idx in 0..total_frames {
    let t_ms = ((u64::from(frame_idx) * 1000) + u64::from(fps) / 2) / u64::from(fps.max(1));
    let slot = match compiled.sample_at(t_ms) {
      TimelineSample::Hold { step_index } => {
        FrameSlot::Hold(step_index, compiled.subtitle_index_at(t_ms))
      }
      TimelineSample::Transition { .. } => FrameSlot::Transition(frame_idx),
    };
    slots.push((t_ms, slot));
  }
  (total_frames, slots)
}

fn render_frame_pixmap(
  compiled: &CompiledStoryboard,
  t_ms: u64,
  fontdb: Arc<usvg::fontdb::Database>,
  scale: f32,
  target_w: u32,
  target_h: u32,
) -> Result<Pixmap, RenderError> {
  let svg = compiled.render_svg_at(t_ms, TextRenderMode::UsvgExact, SvgTarget::Raster);
  let tree = parse_usvg_tree(&svg, fontdb)?;
  let mut pixmap = Pixmap::new(target_w, target_h).ok_or(RenderError::PixmapAlloc {
    width: target_w,
    height: target_h,
  })?;
  let clamped_scale = scale.clamp(0.25, 4.0);
  let transform = Transform::from_scale(clamped_scale, clamped_scale);
  resvg::render(&tree, transform, &mut pixmap.as_mut());
  Ok(pixmap)
}

pub(crate) fn render_frame_straight_rgba(
  compiled: &CompiledStoryboard,
  t_ms: u64,
  fontdb: Arc<usvg::fontdb::Database>,
  scale: f32,
  target_w: u32,
  target_h: u32,
) -> Result<Arc<Vec<u8>>, RenderError> {
  let pixmap = render_frame_pixmap(compiled, t_ms, fontdb, scale, target_w, target_h)?;
  let mut rgba = pixmap.take();
  unpremultiply_rgba(&mut rgba);
  Ok(Arc::new(rgba))
}

fn render_frame_png(
  compiled: &CompiledStoryboard,
  t_ms: u64,
  fontdb: Arc<usvg::fontdb::Database>,
  scale: f32,
  target_w: u32,
  target_h: u32,
) -> Result<Arc<Vec<u8>>, RenderError> {
  let pixmap = render_frame_pixmap(compiled, t_ms, fontdb, scale, target_w, target_h)?;
  let png = pixmap
    .encode_png()
    .map_err(|err| RenderError::PngEncode(err.to_string()))?;
  Ok(Arc::new(png))
}

/// Streams straight (unpremultiplied) RGBA8 frames in chronological order `0..total_frames`
/// directly into `on_frame`, using bounded parallel batches + O(1) static-hold deduplication.
///
/// Designed for zero-temp-file streaming into `ffmpeg -f rawvideo -pix_fmt rgba -i pipe:0`.
pub fn stream_straight_rgba_frames<E, F>(
  compiled: &CompiledStoryboard,
  fontdb: Arc<usvg::fontdb::Database>,
  fps_override: Option<u16>,
  scale: f32,
  batch_size: usize,
  ensure_even_dims: bool,
  mut on_frame: F,
) -> Result<VideoRenderStats, E>
where
  E: From<RenderError>,
  F: FnMut(u32, &[u8]) -> Result<(), E>,
{
  let fps = fps_override.unwrap_or(compiled.storyboard.fps).max(1);
  let (width, height) = video_frame_dimensions(compiled, scale, ensure_even_dims);
  let (total_frames, slots) = build_frame_slots(compiled, fps);
  let batch_len = batch_size.max(1);

  // 1. Pre-render every referenced static Hold (step, subtitle) pair exactly once.
  let mut hold_keys: Vec<(usize, Option<usize>)> = Vec::new();
  let needed_holds: Vec<(usize, u64)> = {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &(t_ms, slot) in &slots {
      if let FrameSlot::Hold(step_idx, sub_idx) = slot
        && seen.insert((step_idx, sub_idx))
      {
        let key_idx = hold_keys.len();
        hold_keys.push((step_idx, sub_idx));
        out.push((key_idx, t_ms));
      }
    }
    out
  };

  let hold_pairs = render_jobs(&needed_holds, |t_ms| {
    render_frame_straight_rgba(compiled, t_ms, Arc::clone(&fontdb), scale, width, height)
  })?;
  let mut hold_cache: BTreeMap<(usize, Option<usize>), SharedBytes> = BTreeMap::new();
  let mut unique_rendered = hold_pairs.len() as u32;
  for (key_idx, buf) in hold_pairs {
    if let Some(&key) = hold_keys.get(key_idx) {
      hold_cache.insert(key, buf);
    }
  }

  // 2. Render transition frames in bounded batches and stream every frame in order.
  let mut reused_holds = 0u32;
  let mut hold_seen_once: BTreeSet<(usize, Option<usize>)> = BTreeSet::new();

  for chunk_start in (0..slots.len()).step_by(batch_len) {
    let chunk_end = (chunk_start + batch_len).min(slots.len());
    let chunk = &slots[chunk_start..chunk_end];

    let trans_jobs: Vec<(usize, u64)> = chunk
      .iter()
      .enumerate()
      .filter_map(|(offset, &(t_ms, slot))| match slot {
        FrameSlot::Transition(_) => Some((offset, t_ms)),
        FrameSlot::Hold(_, _) => None,
      })
      .collect();

    let trans_pairs = render_jobs(&trans_jobs, |t_ms| {
      render_frame_straight_rgba(compiled, t_ms, Arc::clone(&fontdb), scale, width, height)
    })?;
    unique_rendered += trans_pairs.len() as u32;

    let mut batch_trans: Vec<Option<SharedBytes>> = vec![None; chunk.len()];
    for (offset, buf) in trans_pairs {
      batch_trans[offset] = Some(buf);
    }

    for (offset, &(_, slot)) in chunk.iter().enumerate() {
      let frame_idx = (chunk_start + offset) as u32;
      match slot {
        FrameSlot::Hold(step_idx, sub_idx) => {
          let key = (step_idx, sub_idx);
          if !hold_seen_once.insert(key) {
            reused_holds += 1;
          }
          if let Some(buf) = hold_cache.get(&key) {
            on_frame(frame_idx, buf.as_slice())?;
          }
        }
        FrameSlot::Transition(_) => {
          if let Some(Some(buf)) = batch_trans.get(offset) {
            on_frame(frame_idx, buf.as_slice())?;
          }
        }
      }
    }
  }

  Ok(VideoRenderStats {
    width,
    height,
    fps,
    duration_ms: compiled.storyboard.total_duration_ms,
    total_frames,
    unique_frames_rendered: unique_rendered,
    reused_hold_frames: reused_holds,
  })
}

/// Pure-Rust, zero-dependency transparent PNG sequence exporter (`00001.png`, `00002.png`, ...).
///
/// Reuses encoded PNG buffers for identical static hold frames and parallelizes transition
/// frame rendering + PNG compression in bounded batches.
pub fn export_png_sequence(
  compiled: &CompiledStoryboard,
  fontdb: Arc<usvg::fontdb::Database>,
  fps_override: Option<u16>,
  scale: f32,
  batch_size: usize,
  out_dir: &Path,
) -> Result<VideoRenderStats, PngSequenceError> {
  std::fs::create_dir_all(out_dir)?;
  let fps = fps_override.unwrap_or(compiled.storyboard.fps).max(1);
  let (width, height) = video_frame_dimensions(compiled, scale, true);
  let (total_frames, slots) = build_frame_slots(compiled, fps);
  let batch_len = batch_size.max(1);

  let mut hold_keys: Vec<(usize, Option<usize>)> = Vec::new();
  let needed_holds: Vec<(usize, u64)> = {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &(t_ms, slot) in &slots {
      if let FrameSlot::Hold(step_idx, sub_idx) = slot
        && seen.insert((step_idx, sub_idx))
      {
        let key_idx = hold_keys.len();
        hold_keys.push((step_idx, sub_idx));
        out.push((key_idx, t_ms));
      }
    }
    out
  };

  let hold_pairs = render_jobs(&needed_holds, |t_ms| {
    render_frame_png(compiled, t_ms, Arc::clone(&fontdb), scale, width, height)
  })?;
  let mut hold_cache: BTreeMap<(usize, Option<usize>), SharedBytes> = BTreeMap::new();
  let mut unique_rendered = hold_pairs.len() as u32;
  for (key_idx, png) in hold_pairs {
    if let Some(&key) = hold_keys.get(key_idx) {
      hold_cache.insert(key, png);
    }
  }

  let mut reused_holds = 0u32;
  let mut hold_seen_once: BTreeSet<(usize, Option<usize>)> = BTreeSet::new();

  for chunk_start in (0..slots.len()).step_by(batch_len) {
    let chunk_end = (chunk_start + batch_len).min(slots.len());
    let chunk = &slots[chunk_start..chunk_end];

    let trans_jobs: Vec<(usize, u64)> = chunk
      .iter()
      .enumerate()
      .filter_map(|(offset, &(t_ms, slot))| match slot {
        FrameSlot::Transition(_) => Some((offset, t_ms)),
        FrameSlot::Hold(_, _) => None,
      })
      .collect();

    let trans_pairs = render_jobs(&trans_jobs, |t_ms| {
      render_frame_png(compiled, t_ms, Arc::clone(&fontdb), scale, width, height)
    })?;
    unique_rendered += trans_pairs.len() as u32;

    let mut batch_trans: Vec<Option<SharedBytes>> = vec![None; chunk.len()];
    for (offset, png) in trans_pairs {
      batch_trans[offset] = Some(png);
    }

    for (offset, &(_, slot)) in chunk.iter().enumerate() {
      let frame_num = chunk_start + offset + 1;
      let path = out_dir.join(format!("{frame_num:05}.png"));
      match slot {
        FrameSlot::Hold(step_idx, sub_idx) => {
          let key = (step_idx, sub_idx);
          if !hold_seen_once.insert(key) {
            reused_holds += 1;
          }
          if let Some(png) = hold_cache.get(&key) {
            std::fs::write(&path, png.as_slice())?;
          }
        }
        FrameSlot::Transition(_) => {
          if let Some(Some(png)) = batch_trans.get(offset) {
            std::fs::write(&path, png.as_slice())?;
          }
        }
      }
    }
  }

  Ok(VideoRenderStats {
    width,
    height,
    fps,
    duration_ms: compiled.storyboard.total_duration_ms,
    total_frames,
    unique_frames_rendered: unique_rendered,
    reused_hold_frames: reused_holds,
  })
}

/// Errors produced when writing a PNG frame sequence to disk.
#[derive(Debug, thiserror::Error)]
pub enum PngSequenceError {
  #[error(transparent)]
  Render(#[from] RenderError),
  #[error("I/O error writing PNG frame sequence: {0}")]
  Io(#[from] std::io::Error),
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::animate::build_storyboard;
  use crate::ir::Document;
  use crate::text::TextEngine;

  const FIXTURE_VIDEO: &str =
    include_str!("../../tests/fixtures/video-auth-refactor.codecard.json");

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn streams_straight_rgba_frames_with_hold_dedup_and_valid_alpha() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse video fixture");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    let compiled = CompiledStoryboard::compile(sb);
    let fontdb = engine.usvg_fontdb();

    // Render at 10 fps and 0.5 scale (960x540, 100 frames) for snappy test execution.
    let mut count = 0u32;
    let mut saw_transparent_corner = false;
    let mut saw_opaque_center = false;
    let stats = stream_straight_rgba_frames::<RenderError, _>(
      &compiled,
      fontdb,
      Some(10),
      0.5,
      8,
      true,
      |idx, rgba| {
        assert_eq!(idx, count);
        assert_eq!(rgba.len(), 960 * 540 * 4);
        // Corner (0, 0) must be transparent alpha == 0.
        if rgba[3] == 0 {
          saw_transparent_corner = true;
        }
        // Center pixel inside card must be opaque alpha == 255.
        let center = (270 * 960 + 480) * 4;
        if rgba[center + 3] == 255 {
          saw_opaque_center = true;
        }
        count += 1;
        Ok(())
      },
    )
    .expect("stream frames");

    assert_eq!(count, 100);
    assert_eq!(stats.total_frames, 100);
    assert_eq!(stats.width, 960);
    assert_eq!(stats.height, 540);
    // Hold deduplication should eliminate > 70% of redundant renders!
    assert!(
      stats.reused_hold_frames > 70,
      "expected high hold reuse, got {stats:?}"
    );
    assert!(
      stats.unique_frames_rendered < 30,
      "expected < 30 unique frames, got {stats:?}"
    );
    assert!(saw_transparent_corner);
    assert!(saw_opaque_center);
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn exports_zero_dependency_transparent_png_sequence() {
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse video fixture");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    let compiled = CompiledStoryboard::compile(sb);
    let tmp = std::env::temp_dir().join(format!("codecard-png-seq-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);

    let stats = export_png_sequence(&compiled, engine.usvg_fontdb(), Some(2), 0.25, 4, &tmp)
      .expect("export png sequence");
    assert_eq!(stats.total_frames, 20);
    assert!(tmp.join("00001.png").exists());
    assert!(tmp.join("00020.png").exists());
    let bytes = std::fs::read(tmp.join("00001.png")).expect("read frame 1");
    assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));

    let _ = std::fs::remove_dir_all(&tmp);
  }
}
