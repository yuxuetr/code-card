//! Multi-step storyboard layout and Pure-Rust code animation engine (`Stage 2`).
//!
//! - [`storyboard`]: Cross-step geometry locking (unified font size, canvas size, gutter
//!   alignment, and top-anchored window frame) powering progressive PNG sequences,
//!   1-step-per-slide PPTX decks, and downstream video animation interpolation.
//! - [`magic_move`]: Pure-Rust two-stage line & token LCS matching, cubic-bezier easing,
//!   token position/color/opacity interpolation, and smooth window frame morphing.
//! - [`effects`]: Vector-crisp `FocusZoom` camera framing (16:9 & 9:16), spotlight focus
//!   band gliding, UTF-8 typewriter reveal, crossfade, and callout pop-in animations.
//! - [`timeline`]: Standard `.srt` and TTS word/segment JSON timestamp parsing, step
//!   binding, monotonicity/readability validation, and schedule application.
//! - [`render`]: Batched `rayon`-accelerated straight-RGBA streaming and zero-dependency
//!   transparent PNG sequence export (when `export-raster` is enabled).

#[cfg(feature = "export-raster")]
pub mod apng;
pub mod effects;
pub mod magic_move;
#[cfg(feature = "export-raster")]
pub mod render;
pub mod sfx;
pub mod storyboard;
pub mod subtitles;
pub mod svg_anim;
pub mod timeline;

#[cfg(feature = "export-raster")]
pub use apng::{ApngExportResult, ApngFrame, encode_apng_frames, export_apng};
pub use effects::{
  CameraTransform, FocusBandState, FocusBandTrajectory, apply_camera_to_svg,
  build_focus_band_trajectories, compute_step_camera, evaluate_focus_bands, render_fade_svg,
  render_typewriter_svg,
};
pub use magic_move::{
  CompiledStoryboard, EvaluatedLineNumber, EvaluatedMagicMove, EvaluatedToken,
  LineNumberTrajectory, MagicMovePlan, MagicMoveStats, TimelineSample, TokenPose, TokenTrajectory,
  build_magic_move_plan, cubic_bezier, ease_in_out_cubic, ease_magic_move, lerp, lerp_rect,
  render_magic_move_svg, render_magic_move_svg_with_effects,
};
#[cfg(feature = "export-raster")]
pub use render::{
  DEFAULT_FRAME_BATCH_SIZE, PngSequenceError, VideoRenderStats, export_png_sequence,
  stream_straight_rgba_frames, video_frame_dimensions,
};
pub use sfx::{
  SFX_SAMPLE_RATE, SfxEvent, SfxEventKind, SfxPreset, SfxSynthResult, encode_pcm16_mono_wav,
  schedule_storyboard_sfx, synthesize_storyboard_sfx,
};
pub use storyboard::{DEFAULT_STEP_DURATION_MS, Storyboard, StoryboardStep, build_storyboard};
pub use subtitles::{PreparedSubtitle, inject_subtitle_into_svg, prepare_subtitles};
pub use svg_anim::{export_animated_svg, export_animated_svg_with_subtitles};
pub use timeline::{
  MIN_READABLE_STEP_MS, StepTiming, TimelineCue, TimelineError, TimelineSchedule,
  apply_schedule_to_document, apply_schedule_to_storyboard, bind_cues_to_document,
  compute_total_frames, cues_from_narration, estimate_narration_duration_ms, export_srt,
  export_tts_manifest_json, format_srt_timestamp_ms, format_timestamp_ms, parse_srt,
  parse_tts_json, schedule_from_document, validate_schedule,
};
