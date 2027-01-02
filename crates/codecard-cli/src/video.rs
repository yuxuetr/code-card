//! Video rendering (`png-seq`, `prores-alpha`, `webm-alpha`, `mp4`, `gif`) and
//! alpha overlay compositing (`codecard video render` / `codecard video composite`).
//!
//! Pure Rust handles all layout, animation interpolation, and transparent PNG sequences;
//! `ffmpeg` is probed optionally for zero-temp-file raw RGBA stdin encoding and video
//! compositing, degrading gracefully to a PNG sequence + copy-paste `ffmpeg` command if absent.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::time::Instant;

use clap::{Subcommand, ValueEnum};
use codecard_core::animate::{
  CompiledStoryboard, DEFAULT_FRAME_BATCH_SIZE, PreparedSubtitle, SfxPreset, TimelineCue,
  VideoRenderStats, apply_schedule_to_document, apply_schedule_to_storyboard,
  bind_cues_to_document, build_storyboard, cues_from_narration, export_animated_svg_with_subtitles,
  export_apng, export_png_sequence, export_srt, export_tts_manifest_json, format_timestamp_ms,
  prepare_subtitles, schedule_from_document, stream_straight_rgba_frames,
  synthesize_storyboard_sfx, video_frame_dimensions,
};
use codecard_core::ir::Document;
use codecard_core::lint::validate_document;
use codecard_core::render::RenderError;
use codecard_core::text::{TextEngine, TextRenderMode};
use codecard_core::{IrFormat, detect_ir_format};
use serde::Serialize;
use serde_json::json;

use crate::specdraw_bridge;
use crate::{format_report_human, load_external_cues, read_input};

/// CLI wrapper for procedural audio SFX preset (`--sfx none|subtle|mechanical`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum CliSfxPreset {
  #[default]
  None,
  Subtle,
  Mechanical,
}

impl From<CliSfxPreset> for SfxPreset {
  fn from(value: CliSfxPreset) -> Self {
    match value {
      CliSfxPreset::None => Self::None,
      CliSfxPreset::Subtle => Self::Subtle,
      CliSfxPreset::Mechanical => Self::Mechanical,
    }
  }
}

/// Target video/animation output container format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum VideoFormat {
  /// Lossless transparent ProRes 4444 `.mov` (`yuva444p10le`, Premiere/DaVinci/FCPX/CapCut).
  ProresAlpha,
  /// Compact transparent WebM VP9 Alpha `.webm` (`yuva420p`, Web/Remotion/FFmpeg overlay).
  WebmAlpha,
  /// Standard H.264 `.mp4` (`yuv420p`, direct playback & sharing).
  Mp4,
  /// Transparent animated `.gif` (two-pass palettegen/paletteuse via `ffmpeg`).
  Gif,
  /// Pure-Rust, zero-`ffmpeg` self-contained animated `.svg` (CSS `@keyframes`, zero JS, zero `<foreignObject>`).
  SvgAnim,
  /// Pure-Rust, zero-`ffmpeg` 32-bit transparent `.apng` animation with hold collapsing.
  Apng,
  /// Zero-dependency pure-Rust transparent PNG sequence (`00001.png`, ...).
  PngSeq,
}

impl VideoFormat {
  #[must_use]
  pub const fn extension(self) -> &'static str {
    match self {
      Self::ProresAlpha => "mov",
      Self::WebmAlpha => "webm",
      Self::Mp4 => "mp4",
      Self::Gif => "gif",
      Self::SvgAnim => "svg",
      Self::Apng => "apng",
      Self::PngSeq => "png-seq",
    }
  }

  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::ProresAlpha => "prores-alpha",
      Self::WebmAlpha => "webm-alpha",
      Self::Mp4 => "mp4",
      Self::Gif => "gif",
      Self::SvgAnim => "svg-anim",
      Self::Apng => "apng",
      Self::PngSeq => "png-seq",
    }
  }

  #[must_use]
  pub const fn has_alpha(self) -> bool {
    matches!(
      self,
      Self::ProresAlpha | Self::WebmAlpha | Self::Gif | Self::SvgAnim | Self::Apng | Self::PngSeq
    )
  }

  /// Parses CLI / MCP video format names and common aliases.
  #[must_use]
  pub fn parse_name(raw: &str) -> Option<Self> {
    match raw.trim().to_ascii_lowercase().as_str() {
      "prores-alpha" | "prores" | "mov" => Some(Self::ProresAlpha),
      "webm-alpha" | "webm" | "vp9-alpha" => Some(Self::WebmAlpha),
      "mp4" | "h264" => Some(Self::Mp4),
      "gif" => Some(Self::Gif),
      "svg-anim" | "animated-svg" | "svg" => Some(Self::SvgAnim),
      "apng" => Some(Self::Apng),
      "png-seq" | "png" | "frames" => Some(Self::PngSeq),
      _ => None,
    }
  }
}

/// Composite layout preset for `codecard video composite`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CompositeLayout {
  /// Standard transparent overlay placed directly onto the base video or diagram.
  #[default]
  Overlay,
  /// Picture-in-Picture corner overlay (scales CodeCard to ~46% width over full-frame base).
  Pip,
  /// Horizontal 50/50 split-screen (Left: base/SpecDraw diagram, Right: CodeCard animation).
  SplitH,
  /// Vertical 50/50 split-screen (Top: base/SpecDraw diagram, Bottom: CodeCard animation).
  SplitV,
}

impl CompositeLayout {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Overlay => "overlay",
      Self::Pip => "pip",
      Self::SplitH => "split-h",
      Self::SplitV => "split-v",
    }
  }

  /// Parses MCP / CLI composite layout names.
  #[must_use]
  pub fn parse_name(raw: &str) -> Option<Self> {
    match raw.trim().to_ascii_lowercase().as_str() {
      "overlay" | "default" => Some(Self::Overlay),
      "pip" | "picture-in-picture" => Some(Self::Pip),
      "split-h" | "splith" | "horizontal" | "side-by-side" => Some(Self::SplitH),
      "split-v" | "splitv" | "vertical" | "stacked" => Some(Self::SplitV),
      _ => None,
    }
  }
}

/// Overlay anchor position preset for `codecard video composite`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum OverlayPosition {
  #[default]
  Center,
  TopLeft,
  TopRight,
  BottomLeft,
  BottomRight,
}

impl OverlayPosition {
  /// Parses MCP / CLI overlay position preset names.
  #[must_use]
  pub fn parse_name(raw: &str) -> Option<Self> {
    match raw.trim().to_ascii_lowercase().as_str() {
      "center" => Some(Self::Center),
      "top-left" => Some(Self::TopLeft),
      "top-right" => Some(Self::TopRight),
      "bottom-left" => Some(Self::BottomLeft),
      "bottom-right" => Some(Self::BottomRight),
      _ => None,
    }
  }
}

#[derive(Debug, Subcommand)]
pub enum VideoCommand {
  /// Renders a `sequence` (or static) `.codecard` IR file into a transparent animation or PNG sequence.
  Render {
    /// Input `.codecard.yaml` / `.codecard.json` file (or `-` for stdin).
    input: PathBuf,
    /// Target format (`prores-alpha`, `webm-alpha`, `mp4`, `gif`, `svg-anim`, `apng`, `png-seq`).
    #[arg(long, value_enum, default_value_t = VideoFormat::WebmAlpha)]
    format: VideoFormat,
    /// Output video file path (or output directory for `png-seq`).
    #[arg(short, long)]
    output: PathBuf,
    /// Optional FPS override (defaults to `card.fps`, typically 30).
    #[arg(long)]
    fps: Option<u16>,
    /// Raster scale factor (default 1.0 for native 1080p preset).
    #[arg(long, default_value_t = 1.0)]
    scale: f32,
    /// Optional `.srt` subtitle file to align `sequence` steps.
    #[arg(long)]
    srt: Option<PathBuf>,
    /// Optional TTS/ASR word or segment timestamp JSON to align `sequence` steps.
    #[arg(long)]
    tts_json: Option<PathBuf>,
    /// Write synced `at` / `duration_ms` step timings from `--srt` / `--tts-json` back to the input IR file.
    #[arg(long)]
    write_timeline: bool,
    /// Procedural royalty-free SFX track aligned to typewriter keystrokes & step switches (`none`, `subtle`, `mechanical`).
    #[arg(long, value_enum, default_value_t = CliSfxPreset::None)]
    sfx: CliSfxPreset,
    /// Burn active `--srt` / `--tts-json` / `step.narration` captions into the bottom safe zone as pure-vector high-contrast pills.
    #[arg(long)]
    burn_subtitles: bool,
    /// Export synchronized SubRip (`.srt`) subtitles generated from `step.narration` or bound external cues.
    #[arg(long)]
    emit_srt: Option<PathBuf>,
    /// Export machine-readable TTS manifest JSON (`cues` with `start_ms`/`end_ms`/`text`) for external TTS engines.
    #[arg(long)]
    emit_tts_manifest: Option<PathBuf>,
    /// Optional external TTS synthesis command run per narration cue (`{text}`, `{out}`, `{step_id}`, `{index}` + `CODECARD_TTS_*` env vars) and muxed via `ffmpeg`.
    #[arg(long)]
    tts_cmd: Option<String>,
    /// Parallel frame batch size (default 16; keeps peak RAM < 150 MB at 1080p).
    #[arg(long, default_value_t = DEFAULT_FRAME_BATCH_SIZE)]
    batch_size: usize,
    /// Refuse to render if any lint warning is present.
    #[arg(long)]
    strict: bool,
    /// Emit machine-readable JSON output manifest.
    #[arg(long)]
    json: bool,
  },
  /// Composites a transparent CodeCard animation (`.mov` / `.webm`) cleanly onto a base video, static image, or `.specdraw.yaml` architecture diagram.
  Composite {
    /// Base background video (`.mp4`), static image (`.png`/`.jpg`), or `.specdraw.yaml` diagram.
    #[arg(long)]
    base: PathBuf,
    /// Transparent CodeCard overlay video (`.mov` ProRes 4444 or `.webm` VP9 Alpha, or `.mp4`).
    #[arg(long)]
    overlay: PathBuf,
    /// Output composited `.mp4` video path.
    #[arg(short, long)]
    output: PathBuf,
    /// Composition layout (`overlay`, `pip`, `split-h`, `split-v`).
    #[arg(long, value_enum, default_value_t = CompositeLayout::Overlay)]
    layout: CompositeLayout,
    /// Optional narration/music audio track (`.mp3`/`.wav`/`.m4a`) to mux or mix with overlay SFX.
    #[arg(long)]
    audio: Option<PathBuf>,
    /// Theme used when `--base` is a `.specdraw.yaml` diagram (`dark`, `light`, `doc`, `blueprint`, `academic`, `sketch`).
    #[arg(long = "specdraw-theme", default_value = "dark")]
    specdraw_theme: String,
    /// Optional `#RRGGBB` canvas background fill for `split-h` / `split-v` / static-image matte (auto-matched to theme by default).
    #[arg(long)]
    bg: Option<String>,
    /// Preset overlay placement (`center`, `top-left`, `top-right`, `bottom-left`, `bottom-right`).
    #[arg(long, value_enum, default_value_t = OverlayPosition::Center)]
    position: OverlayPosition,
    /// Explicit FFmpeg X expression (overrides `--position`, e.g. `(W-w)/2` or `80`).
    #[arg(long)]
    x: Option<String>,
    /// Explicit FFmpeg Y expression (overrides `--position`, e.g. `H-h-60`).
    #[arg(long)]
    y: Option<String>,
    /// Optional overlay scale multiplier (default 1.0).
    #[arg(long, default_value_t = 1.0)]
    scale: f32,
    /// Optional start delay in seconds before the code card appears (default 0.0).
    #[arg(long, default_value_t = 0.0)]
    start: f32,
    /// Emit machine-readable JSON output summary.
    #[arg(long)]
    json: bool,
  },
}

/// Checks whether `ffmpeg` is available on `PATH`, returning its first version line.
#[must_use]
pub fn detect_ffmpeg() -> Option<String> {
  let out = ProcessCommand::new("ffmpeg")
    .arg("-version")
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .output()
    .ok()?;
  if !out.status.success() {
    return None;
  }
  let text = String::from_utf8_lossy(&out.stdout);
  text.lines().next().map(|l| l.trim().to_string())
}

/// Builds a copy-pasteable `ffmpeg` command converting a PNG frame directory (and optional WAV SFX)
/// into `format`.
#[must_use]
pub fn suggested_ffmpeg_command(
  frames_dir: &Path,
  fps: u16,
  format: VideoFormat,
  target_output: &Path,
  sfx_wav: Option<&Path>,
) -> String {
  let pattern = frames_dir.join("%05d.png");
  let out = target_output.display();
  let audio_in = sfx_wav
    .map(|p| format!(" -i \"{}\"", p.display()))
    .unwrap_or_default();
  match format {
    VideoFormat::ProresAlpha => {
      let audio_flags = if sfx_wav.is_some() {
        " -map 0:v:0 -map 1:a:0 -c:a pcm_s16le -shortest"
      } else {
        ""
      };
      format!(
        "ffmpeg -y -framerate {fps} -i \"{}\"{audio_in} -c:v prores_ks -profile:v 4444 -vendor apl0 -pix_fmt yuva444p10le{audio_flags} \"{out}\"",
        pattern.display()
      )
    }
    VideoFormat::WebmAlpha | VideoFormat::PngSeq | VideoFormat::SvgAnim | VideoFormat::Apng => {
      let audio_flags = if sfx_wav.is_some() {
        " -map 0:v:0 -map 1:a:0 -c:a libopus -b:a 128k -shortest"
      } else {
        ""
      };
      format!(
        "ffmpeg -y -framerate {fps} -i \"{}\"{audio_in} -c:v libvpx-vp9 -pix_fmt yuva420p -auto-alt-ref 0 -crf 24 -b:v 0{audio_flags} \"{out}\"",
        pattern.display()
      )
    }
    VideoFormat::Mp4 => {
      let audio_flags = if sfx_wav.is_some() {
        " -map 0:v:0 -map 1:a:0 -c:a aac -b:a 160k -shortest"
      } else {
        ""
      };
      format!(
        "ffmpeg -y -framerate {fps} -i \"{}\"{audio_in} -vf format=yuv420p -c:v libx264 -crf 18 -preset fast -movflags +faststart{audio_flags} \"{out}\"",
        pattern.display()
      )
    }
    VideoFormat::Gif => format!(
      "ffmpeg -y -framerate {fps} -i \"{}\" -vf \"split[s0][s1];[s0]palettegen=reserve_transparent=1[p];[s1][p]paletteuse=alpha_threshold=128\" \"{out}\"",
      pattern.display()
    ),
  }
}

/// Executes `codecard video render` or `codecard video composite`.
pub fn run_video(
  action: VideoCommand,
  theme_policy: crate::ThemePolicy,
  engine: &mut TextEngine,
) -> Result<Option<String>, String> {
  match action {
    VideoCommand::Render {
      input,
      format,
      output,
      fps,
      scale,
      srt,
      tts_json,
      write_timeline,
      sfx,
      burn_subtitles,
      emit_srt,
      emit_tts_manifest,
      tts_cmd,
      batch_size,
      strict,
      json: as_json,
    } => {
      let narration_opts = NarrationRenderOptions {
        emit_srt: emit_srt.as_deref(),
        emit_tts_manifest: emit_tts_manifest.as_deref(),
        tts_cmd: tts_cmd.as_deref(),
      };
      let summary = render_video_file_with_narration(
        &input,
        format,
        &output,
        fps,
        scale,
        srt.as_deref(),
        tts_json.as_deref(),
        write_timeline,
        sfx.into(),
        burn_subtitles,
        narration_opts,
        batch_size,
        strict,
        theme_policy,
        None,
        engine,
      )?;
      if as_json {
        Ok(Some(
          serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?,
        ))
      } else {
        let fallback_note = if summary["fallback_png_seq"].as_bool() == Some(true) {
          format!(
            " (ffmpeg not found; degraded to PNG sequence; run: {})",
            summary["ffmpeg_command"].as_str().unwrap_or("")
          )
        } else {
          String::new()
        };
        Ok(Some(format!(
          "rendered {} ({}x{}, {} frames, {} unique / {} reused hold, {:.1} ms) -> {}{fallback_note}",
          summary["format"].as_str().unwrap_or(""),
          summary["stats"]["width"].as_u64().unwrap_or(0),
          summary["stats"]["height"].as_u64().unwrap_or(0),
          summary["stats"]["total_frames"].as_u64().unwrap_or(0),
          summary["stats"]["unique_frames_rendered"]
            .as_u64()
            .unwrap_or(0),
          summary["stats"]["reused_hold_frames"].as_u64().unwrap_or(0),
          summary["elapsed_ms"].as_f64().unwrap_or(0.0),
          summary["output"].as_str().unwrap_or("")
        )))
      }
    }
    VideoCommand::Composite {
      base,
      overlay,
      output,
      layout,
      audio,
      specdraw_theme,
      bg,
      position,
      x,
      y,
      scale,
      start,
      json: as_json,
    } => {
      let summary = composite_overlay(
        &base,
        &overlay,
        &output,
        layout,
        audio.as_deref(),
        &specdraw_theme,
        bg.as_deref(),
        position,
        x.as_deref(),
        y.as_deref(),
        scale,
        start,
      )?;
      if as_json {
        Ok(Some(
          serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?,
        ))
      } else {
        Ok(Some(format!(
          "composited [{}] {} onto {} -> {} ({:.1} ms)",
          layout.as_str(),
          overlay.display(),
          base.display(),
          output.display(),
          summary["elapsed_ms"].as_f64().unwrap_or(0.0)
        )))
      }
    }
  }
}

/// Optional narration/subtitle export and external TTS synthesis options.
#[derive(Debug, Clone, Copy, Default)]
pub struct NarrationRenderOptions<'a> {
  pub emit_srt: Option<&'a Path>,
  pub emit_tts_manifest: Option<&'a Path>,
  pub tts_cmd: Option<&'a str>,
}

/// Core shared video renderer helper for tests with default narration options.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn render_video_file(
  input: &Path,
  format: VideoFormat,
  output: &Path,
  fps_override: Option<u16>,
  scale: f32,
  srt_path: Option<&Path>,
  tts_json_path: Option<&Path>,
  write_timeline: bool,
  sfx: SfxPreset,
  burn_subtitles: bool,
  batch_size: usize,
  strict: bool,
  theme_policy: crate::ThemePolicy,
  backdrop_override: Option<codecard_core::ir::Backdrop>,
  engine: &mut TextEngine,
) -> Result<serde_json::Value, String> {
  render_video_file_with_narration(
    input,
    format,
    output,
    fps_override,
    scale,
    srt_path,
    tts_json_path,
    write_timeline,
    sfx,
    burn_subtitles,
    NarrationRenderOptions::default(),
    batch_size,
    strict,
    theme_policy,
    backdrop_override,
    engine,
  )
}

/// Renders an IR file with optional `.srt` / TTS manifest emission and external `--tts-cmd` muxing.
#[allow(clippy::too_many_arguments)]
pub fn render_video_file_with_narration(
  input: &Path,
  format: VideoFormat,
  output: &Path,
  fps_override: Option<u16>,
  scale: f32,
  srt_path: Option<&Path>,
  tts_json_path: Option<&Path>,
  write_timeline: bool,
  sfx: SfxPreset,
  burn_subtitles: bool,
  narration_opts: NarrationRenderOptions<'_>,
  batch_size: usize,
  strict: bool,
  theme_policy: crate::ThemePolicy,
  backdrop_override: Option<codecard_core::ir::Backdrop>,
  engine: &mut TextEngine,
) -> Result<serde_json::Value, String> {
  let raw = read_input(input)?;
  let write_back = if write_timeline && input != Path::new("-") {
    Some(input)
  } else {
    None
  };
  render_video_source_with_narration(
    &raw,
    format,
    output,
    fps_override,
    scale,
    srt_path,
    tts_json_path,
    write_back,
    sfx,
    burn_subtitles,
    narration_opts,
    batch_size,
    strict,
    theme_policy,
    backdrop_override,
    engine,
  )
}

fn companion_sfx_wav_path(output: &Path, slug: &str) -> PathBuf {
  let stem = output
    .file_stem()
    .and_then(|s| s.to_str())
    .filter(|s| !s.is_empty())
    .unwrap_or(slug);
  let parent = output.parent().unwrap_or_else(|| Path::new("."));
  parent.join(format!("{stem}.sfx.wav"))
}

/// Renders a raw IR YAML/JSON string into a video file or transparent PNG sequence.
#[allow(clippy::too_many_arguments)]
pub fn render_video_source_with_narration(
  raw_ir: &str,
  format: VideoFormat,
  output: &Path,
  fps_override: Option<u16>,
  scale: f32,
  srt_path: Option<&Path>,
  tts_json_path: Option<&Path>,
  write_timeline_path: Option<&Path>,
  sfx: SfxPreset,
  burn_subtitles: bool,
  narration_opts: NarrationRenderOptions<'_>,
  batch_size: usize,
  strict: bool,
  theme_policy: crate::ThemePolicy,
  backdrop_override: Option<codecard_core::ir::Backdrop>,
  engine: &mut TextEngine,
) -> Result<serde_json::Value, String> {
  let started = Instant::now();
  let mut doc = Document::parse_with_diagnostics(raw_ir).map_err(|r| format_report_human(&r))?;
  let has_step_narration = matches!(
    &doc.card,
    codecard_core::ir::Card::Sequence(seq)
      if seq
        .steps
        .iter()
        .any(|s| s.narration.as_deref().is_some_and(|n| !n.trim().is_empty()))
  );
  if burn_subtitles && srt_path.is_none() && tts_json_path.is_none() && !has_step_narration {
    return Err(
      "`--burn-subtitles` requires `--srt <file.srt>`, `--tts-json <words.json>`, or `step.narration` text"
        .to_string(),
    );
  }
  let mut persist_doc = if write_timeline_path.is_some() {
    Some(doc.clone())
  } else {
    None
  };
  theme_policy.apply(&mut doc, raw_ir);
  if let Some(bd) = backdrop_override {
    doc.canvas.backdrop = Some(bd);
  }

  let report = validate_document(&doc, engine);
  let passed = if strict {
    report.is_strict_ok()
  } else {
    report.ok
  };
  if !passed {
    return Err(format_report_human(&report));
  }

  let text_mode = if format == VideoFormat::SvgAnim {
    TextRenderMode::BrowserClean
  } else {
    TextRenderMode::UsvgExact
  };
  let mut storyboard = build_storyboard(&doc, engine, text_mode).map_err(|e| e.to_string())?;

  let mut timeline_written = false;
  let mut bound_steps: Option<Vec<serde_json::Value>> = None;
  let mut prepared_subtitles: Vec<PreparedSubtitle> = Vec::new();
  let mut active_cues: Vec<TimelineCue> = Vec::new();
  let mut resolved_schedule = schedule_from_document(&doc).ok();

  if srt_path.is_some() || tts_json_path.is_some() {
    let cues = load_external_cues(srt_path, tts_json_path)
      .map_err(|diag| format!("[{}] {}", diag.code, diag.message))?;
    let schedule = bind_cues_to_document(&doc, &cues).map_err(|e| e.to_string())?;
    if strict && !schedule.diagnostics.is_empty() {
      let msg = schedule
        .diagnostics
        .iter()
        .map(|d| format!("[{:?}] {}: {}", d.severity, d.code, d.message))
        .collect::<Vec<_>>()
        .join("; ");
      return Err(msg);
    }
    apply_schedule_to_storyboard(&mut storyboard, &schedule).map_err(|e| e.to_string())?;
    bound_steps = Some(
      schedule
        .steps
        .iter()
        .map(|st| {
          json!({
            "step_index": st.step_index,
            "step_id": st.step_id,
            "at": format_timestamp_ms(st.start_ms),
            "start_ms": st.start_ms,
            "duration_ms": st.duration_ms,
          })
        })
        .collect(),
    );
    active_cues = cues;
    if let (Some(target_path), Some(mut target_doc)) = (write_timeline_path, persist_doc.take()) {
      apply_schedule_to_document(&mut target_doc, &schedule).map_err(|e| e.to_string())?;
      let serialized = match detect_ir_format(raw_ir) {
        IrFormat::Json => target_doc.to_json_pretty().map_err(|e| e.to_string())?,
        IrFormat::Yaml => target_doc.to_yaml().map_err(|e| e.to_string())?,
      };
      fs::write(target_path, serialized).map_err(|e| {
        format!(
          "failed to write synced timeline to '{}': {e}",
          target_path.display()
        )
      })?;
      timeline_written = true;
    }
    resolved_schedule = Some(schedule);
  } else if has_step_narration {
    let (schedule, cues) = cues_from_narration(&doc).map_err(|e| e.to_string())?;
    apply_schedule_to_storyboard(&mut storyboard, &schedule).map_err(|e| e.to_string())?;
    bound_steps = Some(
      schedule
        .steps
        .iter()
        .map(|st| {
          json!({
            "step_index": st.step_index,
            "step_id": st.step_id,
            "at": format_timestamp_ms(st.start_ms),
            "start_ms": st.start_ms,
            "duration_ms": st.duration_ms,
          })
        })
        .collect(),
    );
    active_cues = cues;
    if let (Some(target_path), Some(mut target_doc)) = (write_timeline_path, persist_doc.take()) {
      apply_schedule_to_document(&mut target_doc, &schedule).map_err(|e| e.to_string())?;
      let serialized = match detect_ir_format(raw_ir) {
        IrFormat::Json => target_doc.to_json_pretty().map_err(|e| e.to_string())?,
        IrFormat::Yaml => target_doc.to_yaml().map_err(|e| e.to_string())?,
      };
      fs::write(target_path, serialized).map_err(|e| {
        format!(
          "failed to write synced timeline to '{}': {e}",
          target_path.display()
        )
      })?;
      timeline_written = true;
    }
    resolved_schedule = Some(schedule);
  }

  if burn_subtitles && !active_cues.is_empty() {
    prepared_subtitles = prepare_subtitles(
      &active_cues,
      storyboard.canvas_width,
      storyboard.canvas_height,
      text_mode,
      engine,
    );
  }

  let mut emitted_srt_path: Option<String> = None;
  if let Some(srt_out) = narration_opts.emit_srt {
    if active_cues.is_empty() {
      return Err(
        "`--emit-srt` requires `step.narration`, `--srt`, or `--tts-json` cues".to_string(),
      );
    }
    if let Some(parent) = srt_out.parent().filter(|p| !p.as_os_str().is_empty()) {
      fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let srt_text = export_srt(&active_cues, false);
    fs::write(srt_out, srt_text.as_bytes())
      .map_err(|e| format!("failed to write SRT '{}': {e}", srt_out.display()))?;
    emitted_srt_path = Some(srt_out.display().to_string());
  }

  let mut emitted_manifest_path: Option<String> = None;
  if let Some(manifest_out) = narration_opts.emit_tts_manifest {
    if active_cues.is_empty() {
      return Err(
        "`--emit-tts-manifest` requires `step.narration`, `--srt`, or `--tts-json` cues"
          .to_string(),
      );
    }
    if let Some(parent) = manifest_out.parent().filter(|p| !p.as_os_str().is_empty()) {
      fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let sched_ref = resolved_schedule
      .as_ref()
      .ok_or_else(|| "cannot emit TTS manifest for non-sequence card".to_string())?;
    let manifest_text = export_tts_manifest_json(&doc, sched_ref, &active_cues);
    fs::write(manifest_out, manifest_text.as_bytes()).map_err(|e| {
      format!(
        "failed to write TTS manifest '{}': {e}",
        manifest_out.display()
      )
    })?;
    emitted_manifest_path = Some(manifest_out.display().to_string());
  }

  let sfx_result = synthesize_storyboard_sfx(&storyboard, sfx);
  let sfx_event_count = sfx_result.as_ref().map_or(0, |r| r.event_count);
  let burned_subtitle_count = prepared_subtitles.len();

  if format == VideoFormat::SvgAnim {
    let svg = export_animated_svg_with_subtitles(&storyboard, &prepared_subtitles);
    if let Some(parent) = output.parent()
      && !parent.as_os_str().is_empty()
    {
      fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(output, svg.as_bytes())
      .map_err(|e| format!("failed to write animated SVG '{}': {e}", output.display()))?;
    let mut sfx_wav_out: Option<String> = None;
    if let Some(ref sfx_res) = sfx_result {
      let wav_path = companion_sfx_wav_path(output, &doc.meta.slug);
      fs::write(&wav_path, &sfx_res.wav_bytes)
        .map_err(|e| format!("failed to write SFX WAV '{}': {e}", wav_path.display()))?;
      sfx_wav_out = Some(wav_path.display().to_string());
    }
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let step_count = storyboard.steps.len() as u32;
    return Ok(json!({
      "ok": true,
      "slug": doc.meta.slug,
      "format": format.as_str(),
      "has_alpha": true,
      "output": output.display().to_string(),
      "size_bytes": svg.len(),
      "fallback_png_seq": false,
      "timeline_written": timeline_written,
      "bound_steps": bound_steps,
      "sfx": sfx.as_str(),
      "sfx_events": sfx_event_count,
      "sfx_wav": sfx_wav_out,
      "burned_subtitles": burned_subtitle_count,
      "narration_cues": active_cues.len(),
      "emitted_srt": emitted_srt_path,
      "emitted_tts_manifest": emitted_manifest_path,
      "stats": VideoRenderStats {
        width: storyboard.canvas_width.round() as u32,
        height: storyboard.canvas_height.round() as u32,
        fps: storyboard.fps,
        duration_ms: storyboard.total_duration_ms,
        total_frames: step_count,
        unique_frames_rendered: step_count,
        reused_hold_frames: 0,
      },
      "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
    }));
  }

  let compiled = CompiledStoryboard::compile(storyboard).with_subtitles(prepared_subtitles);
  let fontdb = engine.usvg_fontdb();
  let effective_fps = fps_override.unwrap_or(compiled.storyboard.fps).max(1);

  if format == VideoFormat::Apng {
    let res = export_apng(&compiled, fontdb, Some(effective_fps), scale, batch_size, 0)
      .map_err(|e| e.to_string())?;
    if let Some(parent) = output.parent()
      && !parent.as_os_str().is_empty()
    {
      fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(output, &res.bytes)
      .map_err(|e| format!("failed to write APNG '{}': {e}", output.display()))?;
    let mut sfx_wav_out: Option<String> = None;
    if let Some(ref sfx_res) = sfx_result {
      let wav_path = companion_sfx_wav_path(output, &doc.meta.slug);
      fs::write(&wav_path, &sfx_res.wav_bytes)
        .map_err(|e| format!("failed to write SFX WAV '{}': {e}", wav_path.display()))?;
      sfx_wav_out = Some(wav_path.display().to_string());
    }
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    return Ok(json!({
      "ok": true,
      "slug": doc.meta.slug,
      "format": format.as_str(),
      "has_alpha": true,
      "output": output.display().to_string(),
      "size_bytes": res.bytes.len(),
      "encoded_frames": res.encoded_frames,
      "fallback_png_seq": false,
      "timeline_written": timeline_written,
      "bound_steps": bound_steps,
      "sfx": sfx.as_str(),
      "sfx_events": sfx_event_count,
      "sfx_wav": sfx_wav_out,
      "burned_subtitles": burned_subtitle_count,
      "stats": res.stats,
      "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
    }));
  }

  if format == VideoFormat::PngSeq {
    let stats = export_png_sequence(
      &compiled,
      fontdb,
      Some(effective_fps),
      scale,
      batch_size,
      output,
    )
    .map_err(|e| e.to_string())?;
    let mut sfx_wav_path: Option<PathBuf> = None;
    if let Some(ref sfx_res) = sfx_result {
      let wav_path = output.join("sfx.wav");
      fs::write(&wav_path, &sfx_res.wav_bytes)
        .map_err(|e| format!("failed to write SFX WAV '{}': {e}", wav_path.display()))?;
      sfx_wav_path = Some(wav_path);
    }
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let suggested = suggested_ffmpeg_command(
      output,
      effective_fps,
      VideoFormat::WebmAlpha,
      &output.with_extension(VideoFormat::WebmAlpha.extension()),
      sfx_wav_path.as_deref(),
    );
    return Ok(json!({
      "ok": true,
      "slug": doc.meta.slug,
      "format": format.as_str(),
      "has_alpha": true,
      "output": output.display().to_string(),
      "fallback_png_seq": false,
      "ffmpeg_command": suggested,
      "timeline_written": timeline_written,
      "bound_steps": bound_steps,
      "sfx": sfx.as_str(),
      "sfx_events": sfx_event_count,
      "sfx_wav": sfx_wav_path.as_ref().map(|p| p.display().to_string()),
      "burned_subtitles": burned_subtitle_count,
      "stats": stats,
      "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
    }));
  }

  // Probe optional `ffmpeg`; gracefully fall back to zero-dependency PNG sequence if unavailable.
  let Some(ffmpeg_ver) = detect_ffmpeg() else {
    let fallback_dir = output
      .parent()
      .unwrap_or_else(|| Path::new("."))
      .join(format!(
        "{}_frames",
        output
          .file_stem()
          .and_then(|s| s.to_str())
          .unwrap_or(&doc.meta.slug)
      ));
    let stats = export_png_sequence(
      &compiled,
      fontdb,
      Some(effective_fps),
      scale,
      batch_size,
      &fallback_dir,
    )
    .map_err(|e| e.to_string())?;
    let mut sfx_wav_path: Option<PathBuf> = None;
    if let Some(ref sfx_res) = sfx_result {
      let wav_path = fallback_dir.join("sfx.wav");
      fs::write(&wav_path, &sfx_res.wav_bytes)
        .map_err(|e| format!("failed to write SFX WAV '{}': {e}", wav_path.display()))?;
      sfx_wav_path = Some(wav_path);
    }
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let cmd = suggested_ffmpeg_command(
      &fallback_dir,
      effective_fps,
      format,
      output,
      sfx_wav_path.as_deref(),
    );
    return Ok(json!({
      "ok": true,
      "slug": doc.meta.slug,
      "format": "png-seq",
      "requested_format": format.as_str(),
      "has_alpha": true,
      "output": fallback_dir.display().to_string(),
      "fallback_png_seq": true,
      "ffmpeg_command": cmd,
      "timeline_written": timeline_written,
      "bound_steps": bound_steps,
      "sfx": sfx.as_str(),
      "sfx_events": sfx_event_count,
      "sfx_wav": sfx_wav_path.as_ref().map(|p| p.display().to_string()),
      "burned_subtitles": burned_subtitle_count,
      "stats": stats,
      "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
    }));
  };

  if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
    fs::create_dir_all(parent)
      .map_err(|e| format!("failed to create directory '{}': {e}", parent.display()))?;
  }

  let (temp_sfx_wav, companion_sfx_wav) = match (&sfx_result, format) {
    (Some(sfx_res), VideoFormat::Gif) => {
      let wav_path = companion_sfx_wav_path(output, &doc.meta.slug);
      fs::write(&wav_path, &sfx_res.wav_bytes)
        .map_err(|e| format!("failed to write SFX WAV '{}': {e}", wav_path.display()))?;
      (None, Some(wav_path))
    }
    (Some(sfx_res), _) => {
      let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
      let tmp_wav =
        std::env::temp_dir().join(format!("codecard-sfx-{}-{unique}.wav", std::process::id()));
      fs::write(&tmp_wav, &sfx_res.wav_bytes)
        .map_err(|e| format!("failed to write temp SFX WAV '{}': {e}", tmp_wav.display()))?;
      (Some(tmp_wav), None)
    }
    (None, _) => (None, None),
  };

  let mut temp_tts_wav: Option<PathBuf> = None;
  let mut tts_synthesized_cues = 0usize;
  if let Some(tts_cmd) = narration_opts.tts_cmd
    && !active_cues.is_empty()
    && format != VideoFormat::Gif
  {
    let mixed = synthesize_and_mix_tts_audio(
      tts_cmd,
      &active_cues,
      temp_sfx_wav.as_deref(),
      compiled.storyboard.total_duration_ms,
    )?;
    tts_synthesized_cues = active_cues.len();
    temp_tts_wav = Some(mixed);
  }

  let mux_audio_wav = temp_tts_wav.as_deref().or(temp_sfx_wav.as_deref());
  let (width, height) = video_frame_dimensions(&compiled, scale, true);
  let encode_res = encode_via_ffmpeg_stdin(
    &compiled,
    engine,
    effective_fps,
    scale,
    batch_size,
    width,
    height,
    format,
    mux_audio_wav,
    output,
  );
  if let Some(ref tmp_wav) = temp_sfx_wav {
    let _ = fs::remove_file(tmp_wav);
  }
  if let Some(ref tmp_wav) = temp_tts_wav {
    let _ = fs::remove_file(tmp_wav);
  }
  let stats = encode_res?;

  let file_bytes = fs::metadata(output).map_or(0, |m| m.len());
  let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;

  Ok(json!({
    "ok": true,
    "slug": doc.meta.slug,
    "format": format.as_str(),
    "has_alpha": format.has_alpha(),
    "has_audio": temp_tts_wav.is_some() || temp_sfx_wav.is_some(),
    "output": output.display().to_string(),
    "bytes": file_bytes,
    "fallback_png_seq": false,
    "ffmpeg": ffmpeg_ver,
    "timeline_written": timeline_written,
    "bound_steps": bound_steps,
    "sfx": sfx.as_str(),
    "sfx_events": sfx_event_count,
    "sfx_wav": companion_sfx_wav.as_ref().map(|p| p.display().to_string()),
    "burned_subtitles": burned_subtitle_count,
    "narration_cues": active_cues.len(),
    "tts_cues_synthesized": tts_synthesized_cues,
    "emitted_srt": emitted_srt_path,
    "emitted_tts_manifest": emitted_manifest_path,
    "stats": stats,
    "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
  }))
}

fn shell_quote_single(s: &str) -> String {
  format!("'{}'", s.replace('\'', "'\\''"))
}

fn synthesize_and_mix_tts_audio(
  cmd_template: &str,
  cues: &[TimelineCue],
  sfx_wav: Option<&Path>,
  total_duration_ms: u64,
) -> Result<PathBuf, String> {
  let unique = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| d.as_nanos());
  let work_dir = std::env::temp_dir().join(format!("codecard-tts-{}-{unique}", std::process::id()));
  fs::create_dir_all(&work_dir).map_err(|e| {
    format!(
      "failed to create temp TTS dir '{}': {e}",
      work_dir.display()
    )
  })?;

  let mut clip_paths: Vec<(PathBuf, u64)> = Vec::with_capacity(cues.len());
  for (idx, cue) in cues.iter().enumerate() {
    let out_clip = work_dir.join(format!("cue-{idx:03}.wav"));
    let step_id = cue.step_id.as_deref().unwrap_or("step");
    let rendered_cmd = cmd_template
      .replace("{out}", &out_clip.display().to_string())
      .replace("{step_id}", step_id)
      .replace("{index}", &(idx + 1).to_string())
      .replace("{text}", &shell_quote_single(&cue.text));

    #[cfg(target_os = "windows")]
    let mut proc_cmd = {
      let mut c = ProcessCommand::new("cmd");
      c.args(["/C", &rendered_cmd]);
      c
    };
    #[cfg(not(target_os = "windows"))]
    let mut proc_cmd = {
      let mut c = ProcessCommand::new("sh");
      c.args(["-c", &rendered_cmd]);
      c
    };

    let status = proc_cmd
      .env("CODECARD_TTS_TEXT", &cue.text)
      .env("CODECARD_TTS_OUT", &out_clip)
      .env("CODECARD_TTS_STEP_ID", step_id)
      .env("CODECARD_TTS_INDEX", (idx + 1).to_string())
      .env("CODECARD_TTS_START_MS", cue.start_ms.to_string())
      .env("CODECARD_TTS_DURATION_MS", cue.duration_ms().to_string())
      .output()
      .map_err(|e| format!("failed to invoke --tts-cmd for cue {}: {e}", idx + 1))?;

    if !status.status.success() || !out_clip.is_file() {
      let stderr = String::from_utf8_lossy(&status.stderr);
      let _ = fs::remove_dir_all(&work_dir);
      return Err(format!(
        "--tts-cmd failed on cue {} ('{}'): {}",
        idx + 1,
        step_id,
        stderr.trim()
      ));
    }
    clip_paths.push((out_clip, cue.start_ms));
  }

  let mixed_wav = std::env::temp_dir().join(format!(
    "codecard-tts-mix-{}-{unique}.wav",
    std::process::id()
  ));
  let mut ff = ProcessCommand::new("ffmpeg");
  ff.args(["-y", "-hide_banner", "-loglevel", "error"]);
  for (clip, _) in &clip_paths {
    ff.arg("-i").arg(clip);
  }
  let mut input_count = clip_paths.len();
  if let Some(sfx_path) = sfx_wav {
    ff.arg("-i").arg(sfx_path);
    input_count += 1;
  }

  let mut filter_parts = Vec::new();
  let mut mix_labels = Vec::new();
  for (i, (_, start_ms)) in clip_paths.iter().enumerate() {
    filter_parts.push(format!(
      "[{i}:a]aformat=sample_fmts=fltp:sample_rates=44100:channel_layouts=stereo,adelay={start_ms}|{start_ms}[c{i}]"
    ));
    mix_labels.push(format!("[c{i}]"));
  }
  if sfx_wav.is_some() {
    let sfx_idx = clip_paths.len();
    filter_parts.push(format!(
      "[{sfx_idx}:a]aformat=sample_fmts=fltp:sample_rates=44100:channel_layouts=stereo,volume=0.45[sfx]"
    ));
    mix_labels.push("[sfx]".to_string());
  }
  let total_secs = (total_duration_ms.max(600) as f64) / 1000.0;
  filter_parts.push(format!(
    "{}amix=inputs={input_count}:duration=longest:normalize=0,atrim=0:{total_secs:.3}[aout]",
    mix_labels.join("")
  ));

  let mix_out = ff
    .args(["-filter_complex", &filter_parts.join(";"), "-map", "[aout]"])
    .args(["-c:a", "pcm_s16le", "-ar", "44100"])
    .arg(&mixed_wav)
    .output()
    .map_err(|e| format!("failed to run ffmpeg for TTS audio mixing: {e}"))?;

  let _ = fs::remove_dir_all(&work_dir);

  if !mix_out.status.success() {
    let _ = fs::remove_file(&mixed_wav);
    return Err(format!(
      "ffmpeg failed to mix TTS narration audio: {}",
      String::from_utf8_lossy(&mix_out.stderr).trim()
    ));
  }

  Ok(mixed_wav)
}

#[derive(Debug)]
enum PipeError {
  Render(RenderError),
  Io(std::io::Error),
}

impl From<RenderError> for PipeError {
  fn from(value: RenderError) -> Self {
    Self::Render(value)
  }
}

#[allow(clippy::too_many_arguments)]
fn encode_via_ffmpeg_stdin(
  compiled: &CompiledStoryboard,
  engine: &TextEngine,
  fps: u16,
  scale: f32,
  batch_size: usize,
  width: u32,
  height: u32,
  format: VideoFormat,
  sfx_wav: Option<&Path>,
  output: &Path,
) -> Result<VideoRenderStats, String> {
  let size_arg = format!("{width}x{height}");
  let fps_arg = fps.to_string();

  let mut cmd = ProcessCommand::new("ffmpeg");
  cmd
    .args([
      "-y",
      "-hide_banner",
      "-loglevel",
      "error",
      "-f",
      "rawvideo",
      "-pix_fmt",
      "rgba",
      "-s",
      &size_arg,
      "-r",
      &fps_arg,
      "-i",
      "pipe:0",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());

  let has_muxed_audio = sfx_wav.is_some() && !matches!(format, VideoFormat::Gif);
  if let Some(wav_path) = sfx_wav.filter(|_| has_muxed_audio) {
    cmd.arg("-i").arg(wav_path);
  }

  match format {
    VideoFormat::ProresAlpha => {
      cmd.args([
        "-c:v",
        "prores_ks",
        "-profile:v",
        "4444",
        "-vendor",
        "apl0",
        "-pix_fmt",
        "yuva444p10le",
        "-qscale:v",
        "9",
        "-threads",
        "0",
      ]);
      if has_muxed_audio {
        cmd.args([
          "-map",
          "0:v:0",
          "-map",
          "1:a:0",
          "-c:a",
          "pcm_s16le",
          "-shortest",
        ]);
      } else {
        cmd.arg("-an");
      }
    }
    VideoFormat::WebmAlpha => {
      cmd.args([
        "-c:v",
        "libvpx-vp9",
        "-pix_fmt",
        "yuva420p",
        "-auto-alt-ref",
        "0",
        "-crf",
        "24",
        "-b:v",
        "0",
        "-deadline",
        "realtime",
        "-cpu-used",
        "6",
        "-row-mt",
        "1",
        "-tile-columns",
        "2",
        "-threads",
        "0",
      ]);
      if has_muxed_audio {
        cmd.args([
          "-map",
          "0:v:0",
          "-map",
          "1:a:0",
          "-c:a",
          "libopus",
          "-b:a",
          "128k",
          "-shortest",
        ]);
      } else {
        cmd.arg("-an");
      }
    }
    VideoFormat::Mp4 => {
      cmd.args([
        "-vf",
        "format=yuv420p",
        "-c:v",
        "libx264",
        "-crf",
        "18",
        "-preset",
        "fast",
        "-movflags",
        "+faststart",
      ]);
      if has_muxed_audio {
        cmd.args([
          "-map",
          "0:v:0",
          "-map",
          "1:a:0",
          "-c:a",
          "aac",
          "-b:a",
          "160k",
          "-shortest",
        ]);
      } else {
        cmd.arg("-an");
      }
    }
    VideoFormat::Gif => {
      cmd.args([
        "-vf",
        "split[s0][s1];[s0]palettegen=reserve_transparent=1[p];[s1][p]paletteuse=alpha_threshold=128",
      ]);
    }
    VideoFormat::PngSeq | VideoFormat::SvgAnim | VideoFormat::Apng => {
      return Err(
        "internal error: pure-Rust formats (png-seq/svg-anim/apng) must not call ffmpeg stdin pipe"
          .to_string(),
      );
    }
  }
  cmd.arg(output);

  let mut child = cmd
    .spawn()
    .map_err(|e| format!("failed to spawn ffmpeg: {e}"))?;

  let mut stdin = child
    .stdin
    .take()
    .ok_or_else(|| "failed to open ffmpeg stdin pipe".to_string())?;

  let stream_result = stream_straight_rgba_frames::<PipeError, _>(
    compiled,
    engine.usvg_fontdb(),
    Some(fps),
    scale,
    batch_size,
    true,
    |_idx, rgba| stdin.write_all(rgba).map_err(PipeError::Io),
  );

  // Close stdin before waiting so ffmpeg flushes its encoder buffers cleanly.
  let flush_err = stdin.flush().err();
  drop(stdin);

  let out = child
    .wait_with_output()
    .map_err(|e| format!("failed waiting on ffmpeg: {e}"))?;
  let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();

  match stream_result {
    Ok(stats) => {
      if let Some(io_err) = flush_err {
        return Err(format!("ffmpeg stdin flush error: {io_err} ({stderr})"));
      }
      if !out.status.success() {
        return Err(format!(
          "ffmpeg exited with status {}: {stderr}",
          out.status
        ));
      }
      Ok(stats)
    }
    Err(PipeError::Render(re)) => Err(re.to_string()),
    Err(PipeError::Io(io_err)) => Err(format!("ffmpeg pipe write error: {io_err} ({stderr})")),
  }
}

fn is_static_image_path(path: &Path) -> bool {
  path
    .extension()
    .and_then(|e| e.to_str())
    .is_some_and(|ext| {
      matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp"
      )
    })
}

fn probe_media_dimensions(path: &Path) -> Option<(u32, u32)> {
  let out = ProcessCommand::new("ffprobe")
    .args([
      "-v",
      "error",
      "-select_streams",
      "v:0",
      "-show_entries",
      "stream=width,height",
      "-of",
      "csv=s=x:p=0",
    ])
    .arg(path)
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .output()
    .ok()?;
  if !out.status.success() {
    return None;
  }
  let text = String::from_utf8_lossy(&out.stdout);
  let line = text.lines().next()?.trim();
  let (w_s, h_s) = line.split_once('x')?;
  Some((w_s.parse().ok()?, h_s.parse().ok()?))
}

fn probe_has_audio_stream(path: &Path) -> bool {
  ProcessCommand::new("ffprobe")
    .args([
      "-v",
      "error",
      "-select_streams",
      "a",
      "-show_entries",
      "stream=index",
      "-of",
      "csv=p=0",
    ])
    .arg(path)
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .output()
    .ok()
    .is_some_and(|out| {
      out.status.success() && !String::from_utf8_lossy(&out.stdout).trim().is_empty()
    })
}

fn normalize_ffmpeg_hex_color(
  raw: Option<&str>,
  specdraw_theme: &str,
) -> Result<(String, String), String> {
  if let Some(bg) = raw.map(str::trim).filter(|s| !s.is_empty()) {
    let hex = bg.strip_prefix('#').unwrap_or(bg);
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
      return Err(format!(
        "invalid `--bg` hex color '{bg}'; expected `#RRGGBB` (e.g. `#0f172a`)"
      ));
    }
    let r = u8::from_str_radix(&hex[0..2], 16).unwrap_or(15);
    let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(23);
    let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(42);
    let is_light = (u16::from(r) * 299 + u16::from(g) * 587 + u16::from(b) * 114) / 1000 > 140;
    let sep = if is_light { "0xcbd5e1" } else { "0x334155" };
    return Ok((format!("0x{}", hex.to_ascii_lowercase()), sep.to_string()));
  }
  match specdraw_theme.trim().to_ascii_lowercase().as_str() {
    "light" | "editorial-light" | "academic" | "sketch" => {
      Ok(("0xf8fafc".to_string(), "0xcbd5e1".to_string()))
    }
    _ => Ok(("0x0f172a".to_string(), "0x334155".to_string())),
  }
}

/// Composites a transparent CodeCard animation (`.mov` / `.webm` / `.mp4`) onto a base video,
/// static image (`.png` / `.jpg`), or `.specdraw.yaml` architecture diagram with optional
/// `overlay` / `pip` / `split-h` / `split-v` layouts and `--audio` track mixing.
#[allow(clippy::too_many_arguments)]
pub fn composite_overlay(
  base: &Path,
  overlay: &Path,
  output: &Path,
  layout: CompositeLayout,
  audio: Option<&Path>,
  specdraw_theme: &str,
  bg_hex: Option<&str>,
  position: OverlayPosition,
  x_expr: Option<&str>,
  y_expr: Option<&str>,
  scale: f32,
  start_secs: f32,
) -> Result<serde_json::Value, String> {
  let started = Instant::now();
  if detect_ffmpeg().is_none() {
    return Err("`codecard video composite` requires `ffmpeg` to be installed on PATH".to_string());
  }
  if !base.exists() {
    return Err(format!("base input '{}' does not exist", base.display()));
  }
  if !overlay.exists() {
    return Err(format!(
      "overlay video '{}' does not exist",
      overlay.display()
    ));
  }
  if let Some(aud) = audio
    && !aud.exists()
  {
    return Err(format!("audio file '{}' does not exist", aud.display()));
  }
  if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
    fs::create_dir_all(parent)
      .map_err(|e| format!("failed to create directory '{}': {e}", parent.display()))?;
  }

  let (bg_color, sep_color) = normalize_ffmpeg_hex_color(bg_hex, specdraw_theme)?;

  // Auto-render `.specdraw.yaml` / `.specdraw.json` base input via optional local `specdraw` CLI.
  let mut temp_specdraw_png: Option<PathBuf> = None;
  let mut specdraw_version: Option<String> = None;
  let effective_base: PathBuf = if specdraw_bridge::is_specdraw_ir_path(base) {
    let unique = std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .map_or(0, |d| d.as_nanos());
    let tmp_png = std::env::temp_dir().join(format!(
      "codecard-composite-base-{}-{unique}.png",
      std::process::id()
    ));
    let ver = specdraw_bridge::render_specdraw_to_png_file(base, specdraw_theme, 2.0, &tmp_png)?;
    specdraw_version = Some(ver);
    temp_specdraw_png = Some(tmp_png.clone());
    tmp_png
  } else {
    base.to_path_buf()
  };

  let base_is_image = is_static_image_path(&effective_base);
  let overlay_dims = probe_media_dimensions(overlay).unwrap_or((1920, 1080));
  let base_has_audio = !base_is_image && probe_has_audio_stream(&effective_base);
  let overlay_has_audio = probe_has_audio_stream(overlay);

  let (canvas_w, canvas_h) = match layout {
    CompositeLayout::SplitV if overlay_dims.1 > overlay_dims.0 => (1080u32, 1920u32),
    CompositeLayout::SplitH | CompositeLayout::SplitV => (1920u32, 1080u32),
    CompositeLayout::Pip | CompositeLayout::Overlay if base_is_image => (1920u32, 1080u32),
    CompositeLayout::Pip | CompositeLayout::Overlay => {
      let (bw, bh) = probe_media_dimensions(&effective_base).unwrap_or((1920, 1080));
      ((bw & !1).max(2), (bh & !1).max(2))
    }
  };

  let shortest_opt = if base_is_image {
    ":shortest=1"
  } else {
    ":eof_action=pass"
  };
  let enable_clause = if start_secs > 0.001 {
    format!(":enable='gte(t,{start_secs:.3})'")
  } else {
    String::new()
  };
  let start_pts_clause = if start_secs > 0.001 {
    format!(",setpts=PTS-STARTPTS+{start_secs:.3}/TB")
  } else {
    String::new()
  };

  let video_filter_complex = match layout {
    CompositeLayout::Overlay => {
      let (default_x, default_y) = match position {
        OverlayPosition::Center => ("(W-w)/2", "(H-h)/2"),
        OverlayPosition::TopLeft => ("48", "48"),
        OverlayPosition::TopRight => ("W-w-48", "48"),
        OverlayPosition::BottomLeft => ("48", "H-h-48"),
        OverlayPosition::BottomRight => ("W-w-48", "H-h-48"),
      };
      let x = x_expr.unwrap_or(default_x);
      let y = y_expr.unwrap_or(default_y);
      let mut ov_filters: Vec<String> = vec!["format=rgba".to_string()];
      if (scale - 1.0).abs() > 0.001 {
        let s = scale.clamp(0.1, 4.0);
        ov_filters.push(format!("scale=iw*{s:.4}:ih*{s:.4}:flags=lanczos"));
      }
      if start_secs > 0.001 {
        ov_filters.push(format!("setpts=PTS-STARTPTS+{start_secs:.3}/TB"));
      }
      if base_is_image {
        // Composite static base image cleanly onto harmonious matte with zero black bars.
        format!(
          "color=c={bg_color}:s={canvas_w}x{canvas_h}:r=30[bg];\
[0:v]format=rgba,scale={canvas_w}:{canvas_h}:force_original_aspect_ratio=decrease:flags=lanczos[b0];\
[bg][b0]overlay=x=(W-w)/2:y=(H-h)/2[base];\
[1:v]{}[ov];\
[base][ov]overlay=x={x}:y={y}{shortest_opt}{enable_clause},format=yuv420p[vout]",
          ov_filters.join(",")
        )
      } else {
        format!(
          "[1:v]{}[ov];[0:v][ov]overlay=x={x}:y={y}{shortest_opt}{enable_clause},format=yuv420p[vout]",
          ov_filters.join(",")
        )
      }
    }
    CompositeLayout::Pip => {
      // Picture-in-Picture defaults to bottom-right when position was left at Center.
      let pip_pos = if position == OverlayPosition::Center {
        OverlayPosition::BottomRight
      } else {
        position
      };
      let (default_x, default_y) = match pip_pos {
        OverlayPosition::Center => ("(W-w)/2", "(H-h)/2"),
        OverlayPosition::TopLeft => ("48", "48"),
        OverlayPosition::TopRight => ("W-w-48", "48"),
        OverlayPosition::BottomLeft => ("48", "H-h-48"),
        OverlayPosition::BottomRight => ("W-w-48", "H-h-48"),
      };
      let x = x_expr.unwrap_or(default_x);
      let y = y_expr.unwrap_or(default_y);
      let pip_w = (((canvas_w as f32) * 0.46 * scale.clamp(0.25, 2.0)).round() as u32)
        .clamp(160, canvas_w.saturating_sub(64));
      let pip_h = (((canvas_h as f32) * 0.48 * scale.clamp(0.25, 2.0)).round() as u32)
        .clamp(120, canvas_h.saturating_sub(64));
      if base_is_image {
        format!(
          "color=c={bg_color}:s={canvas_w}x{canvas_h}:r=30[bg];\
[0:v]format=rgba,scale={}:{}:force_original_aspect_ratio=decrease:flags=lanczos[b0];\
[bg][b0]overlay=x=(W-w)/2:y=(H-h)/2[base];\
[1:v]format=rgba,scale={pip_w}:{pip_h}:force_original_aspect_ratio=decrease:flags=lanczos{start_pts_clause}[ov];\
[base][ov]overlay=x={x}:y={y}{shortest_opt}{enable_clause},format=yuv420p[vout]",
          canvas_w.saturating_sub(64),
          canvas_h.saturating_sub(64)
        )
      } else {
        format!(
          "[1:v]format=rgba,scale={pip_w}:{pip_h}:force_original_aspect_ratio=decrease:flags=lanczos{start_pts_clause}[ov];\
[0:v][ov]overlay=x={x}:y={y}{shortest_opt}{enable_clause},format=yuv420p[vout]"
        )
      }
    }
    CompositeLayout::SplitH => {
      let half_w = canvas_w / 2;
      let pad = 32u32;
      let panel_w = half_w.saturating_sub(pad * 2);
      let panel_h = canvas_h.saturating_sub(pad * 2);
      let base_shortest = if base_is_image { "" } else { ":shortest=1" };
      let ov_stop = if base_is_image {
        ":shortest=1"
      } else {
        ":eof_action=pass"
      };
      format!(
        "color=c={bg_color}:s={canvas_w}x{canvas_h}:r=30[bg];\
[0:v]format=rgba,scale={panel_w}:{panel_h}:force_original_aspect_ratio=decrease:flags=lanczos[left];\
[1:v]format=rgba,scale={panel_w}:{panel_h}:force_original_aspect_ratio=decrease:flags=lanczos{start_pts_clause}[right];\
[bg][left]overlay=x=({half_w}-w)/2:y=({canvas_h}-h)/2{base_shortest}[step1];\
[step1]drawbox=x={}:y=56:w=2:h={}:color={sep_color}@0.45:t=fill[step2];\
[step2][right]overlay=x={half_w}+({half_w}-w)/2:y=({canvas_h}-h)/2{ov_stop}{enable_clause},format=yuv420p[vout]",
        half_w.saturating_sub(1),
        canvas_h.saturating_sub(112)
      )
    }
    CompositeLayout::SplitV => {
      let half_h = canvas_h / 2;
      let pad = 28u32;
      let panel_w = canvas_w.saturating_sub(pad * 2);
      let panel_h = half_h.saturating_sub(pad * 2);
      let base_shortest = if base_is_image { "" } else { ":shortest=1" };
      let ov_stop = if base_is_image {
        ":shortest=1"
      } else {
        ":eof_action=pass"
      };
      format!(
        "color=c={bg_color}:s={canvas_w}x{canvas_h}:r=30[bg];\
[0:v]format=rgba,scale={panel_w}:{panel_h}:force_original_aspect_ratio=decrease:flags=lanczos[top];\
[1:v]format=rgba,scale={panel_w}:{panel_h}:force_original_aspect_ratio=decrease:flags=lanczos{start_pts_clause}[bot];\
[bg][top]overlay=x=({canvas_w}-w)/2:y=({half_h}-h)/2{base_shortest}[step1];\
[step1]drawbox=x=56:y={}:w={}:h=2:color={sep_color}@0.45:t=fill[step2];\
[step2][bot]overlay=x=({canvas_w}-w)/2:y={half_h}+({half_h}-h)/2{ov_stop}{enable_clause},format=yuv420p[vout]",
        half_h.saturating_sub(1),
        canvas_w.saturating_sub(112)
      )
    }
  };

  // Build deterministic audio routing/mixing graph across base, overlay SFX, and external `--audio`.
  let mut filter_complex = video_filter_complex;
  let audio_map: Option<&str>;
  let mut use_shortest_flag = false;

  match (audio.is_some(), base_has_audio, overlay_has_audio) {
    (true, _, true) => {
      filter_complex.push_str(
        ";[2:a]aformat=sample_rates=44100:channel_layouts=stereo[a_ext];\
[1:a]aformat=sample_rates=44100:channel_layouts=stereo,volume=0.85[a_ov];\
[a_ext][a_ov]amix=inputs=2:duration=shortest:dropout_transition=2[aout]",
      );
      audio_map = Some("[aout]");
      use_shortest_flag = true;
    }
    (true, true, false) => {
      filter_complex.push_str(
        ";[2:a]aformat=sample_rates=44100:channel_layouts=stereo[a_ext];\
[0:a]aformat=sample_rates=44100:channel_layouts=stereo,volume=0.85[a_base];\
[a_ext][a_base]amix=inputs=2:duration=shortest:dropout_transition=2[aout]",
      );
      audio_map = Some("[aout]");
      use_shortest_flag = true;
    }
    (true, false, false) => {
      audio_map = Some("2:a:0");
      use_shortest_flag = true;
    }
    (false, true, true) => {
      filter_complex.push_str(
        ";[0:a]aformat=sample_rates=44100:channel_layouts=stereo[a_base];\
[1:a]aformat=sample_rates=44100:channel_layouts=stereo,volume=0.85[a_ov];\
[a_base][a_ov]amix=inputs=2:duration=first:dropout_transition=2[aout]",
      );
      audio_map = Some("[aout]");
    }
    (false, true, false) => {
      audio_map = Some("0:a:0");
    }
    (false, false, true) => {
      audio_map = Some("1:a:0");
    }
    (false, false, false) => {
      audio_map = None;
    }
  }

  let mut cmd = ProcessCommand::new("ffmpeg");
  cmd.args(["-y", "-hide_banner", "-loglevel", "error"]);
  if base_is_image {
    cmd.args(["-loop", "1", "-framerate", "30"]);
  }
  cmd.arg("-i").arg(&effective_base);

  // Explicit libvpx-vp9 decoder is mandatory so FFmpeg preserves the alpha channel of WebM VP9!
  if overlay
    .extension()
    .and_then(|e| e.to_str())
    .is_some_and(|ext| ext.eq_ignore_ascii_case("webm"))
  {
    cmd.args(["-c:v", "libvpx-vp9"]);
  }
  cmd.arg("-i").arg(overlay);

  if let Some(aud) = audio {
    cmd.arg("-i").arg(aud);
  }

  cmd.args([
    "-filter_complex",
    &filter_complex,
    "-map",
    "[vout]",
    "-c:v",
    "libx264",
    "-crf",
    "18",
    "-preset",
    "fast",
    "-movflags",
    "+faststart",
  ]);
  if let Some(amap) = audio_map {
    cmd.args(["-map", amap, "-c:a", "aac", "-b:a", "192k"]);
    if use_shortest_flag {
      cmd.arg("-shortest");
    }
  } else {
    cmd.arg("-an");
  }
  cmd.arg(output);

  let out = cmd
    .output()
    .map_err(|e| format!("failed to run ffmpeg composite: {e}"));
  if let Some(ref tmp_png) = temp_specdraw_png {
    let _ = fs::remove_file(tmp_png);
  }
  let out = out?;
  if !out.status.success() {
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    return Err(format!("ffmpeg composite failed: {stderr}"));
  }

  let bytes = fs::metadata(output).map_or(0, |m| m.len());
  let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
  Ok(json!({
    "ok": true,
    "layout": layout.as_str(),
    "base": base.display().to_string(),
    "overlay": overlay.display().to_string(),
    "audio": audio.map(|p| p.display().to_string()),
    "has_audio": audio_map.is_some(),
    "specdraw": specdraw_version,
    "width": canvas_w,
    "height": canvas_h,
    "output": output.display().to_string(),
    "bytes": bytes,
    "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
  }))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn generates_ffmpeg_fallback_commands_for_all_formats() {
    let prores = suggested_ffmpeg_command(
      Path::new("/tmp/frames"),
      30,
      VideoFormat::ProresAlpha,
      Path::new("/tmp/out.mov"),
      None,
    );
    assert!(prores.contains("prores_ks") && prores.contains("yuva444p10le"));

    let webm = suggested_ffmpeg_command(
      Path::new("/tmp/frames"),
      30,
      VideoFormat::WebmAlpha,
      Path::new("/tmp/out.webm"),
      Some(Path::new("/tmp/frames/sfx.wav")),
    );
    assert!(webm.contains("libvpx-vp9") && webm.contains("yuva420p") && webm.contains("libopus"));
  }

  #[test]
  fn cli_video_render_png_seq_and_optional_webm_alpha() {
    let tmp = std::env::temp_dir().join(format!("codecard-video-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("tests/fixtures/video-auth-refactor.codecard.json");
    let frames_dir = tmp.join("frames");
    let mut engine = TextEngine::with_default_fonts();

    let res = render_video_file(
      &fixture,
      VideoFormat::PngSeq,
      &frames_dir,
      Some(2),
      0.25,
      None,
      None,
      false,
      SfxPreset::None,
      false,
      4,
      true,
      crate::ThemePolicy::default(),
      None,
      &mut engine,
    )
    .expect("render png-seq");
    assert_eq!(res["ok"], true);
    assert_eq!(res["stats"]["total_frames"], 20);
    assert!(frames_dir.join("00001.png").exists());
    assert!(frames_dir.join("00020.png").exists());

    // Verify `--srt` + `--write-timeline` binds cues and persists `at`/`duration_ms` back to IR.
    let copy_ir = tmp.join("synced.codecard.json");
    fs::copy(&fixture, &copy_ir).expect("copy fixture");
    let srt_path = tmp.join("narration.srt");
    fs::write(
      &srt_path,
      "1\n00:00:00,000 --> 00:00:02,000\nIntro vulnerable compare\n\n2\n00:00:02,000 --> 00:00:05,000\nSwitch to constant time\n\n3\n00:00:05,000 --> 00:00:07,500\nVerify with cargo test\n",
    )
    .expect("write srt");
    let srt_frames = tmp.join("srt_frames");
    let srt_res = render_video_file(
      &copy_ir,
      VideoFormat::PngSeq,
      &srt_frames,
      Some(2),
      0.25,
      Some(&srt_path),
      None,
      true,
      SfxPreset::None,
      false,
      4,
      true,
      crate::ThemePolicy::default(),
      None,
      &mut engine,
    )
    .expect("render with srt writeback");
    assert_eq!(srt_res["timeline_written"], true);
    assert_eq!(srt_res["bound_steps"].as_array().map(Vec::len), Some(3));
    let updated_raw = fs::read_to_string(&copy_ir).expect("read updated ir");
    let updated_doc = Document::parse(&updated_raw).expect("parse updated ir");
    if let codecard_core::ir::Card::Sequence(seq) = updated_doc.card {
      assert_eq!(seq.steps[0].at.as_deref(), Some("00:00.000"));
      assert_eq!(seq.steps[0].duration_ms, Some(2000));
      assert_eq!(seq.steps[1].at.as_deref(), Some("00:02.000"));
      assert_eq!(seq.steps[1].duration_ms, Some(3000));
      assert_eq!(seq.steps[2].at.as_deref(), Some("00:05.000"));
      assert_eq!(seq.steps[2].duration_ms, Some(2500));
    } else {
      panic!("expected sequence card");
    }

    if detect_ffmpeg().is_some() {
      let webm = tmp.join("out.webm");
      let wres = render_video_file(
        &fixture,
        VideoFormat::WebmAlpha,
        &webm,
        Some(4),
        0.25,
        None,
        None,
        false,
        SfxPreset::None,
        false,
        8,
        true,
        crate::ThemePolicy::default(),
        None,
        &mut engine,
      )
      .expect("render webm-alpha");
      assert_eq!(wres["ok"], true);
      assert_eq!(wres["has_alpha"], true);
      assert!(webm.exists() && fs::metadata(&webm).expect("meta").len() > 1000);
    }

    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn cli_video_render_zero_ffmpeg_animated_svg_and_transparent_apng() {
    let tmp = std::env::temp_dir().join(format!("codecard-apng-svg-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("tests/fixtures/video-auth-refactor.codecard.json");
    let mut engine = TextEngine::with_default_fonts();

    let svg_out = tmp.join("anim.svg");
    let svg_res = render_video_file(
      &fixture,
      VideoFormat::SvgAnim,
      &svg_out,
      None,
      1.0,
      None,
      None,
      false,
      SfxPreset::None,
      false,
      4,
      true,
      crate::ThemePolicy::default(),
      None,
      &mut engine,
    )
    .expect("render svg-anim");
    assert_eq!(svg_res["ok"], true);
    assert_eq!(svg_res["format"], "svg-anim");
    assert_eq!(svg_res["fallback_png_seq"], false);
    let svg_content = fs::read_to_string(&svg_out).expect("read svg-anim");
    assert!(svg_content.contains("@keyframes cc-step-0"));
    assert!(!svg_content.contains("<script"));
    assert!(!svg_content.contains("<foreignObject"));

    let apng_out = tmp.join("anim.apng");
    let apng_res = render_video_file(
      &fixture,
      VideoFormat::Apng,
      &apng_out,
      Some(8),
      0.3,
      None,
      None,
      false,
      SfxPreset::None,
      false,
      8,
      true,
      crate::ThemePolicy::default(),
      None,
      &mut engine,
    )
    .expect("render apng");
    assert_eq!(apng_res["ok"], true);
    assert_eq!(apng_res["format"], "apng");
    assert_eq!(apng_res["fallback_png_seq"], false);
    assert!(apng_res["encoded_frames"].as_u64().unwrap_or(0) >= 5);
    let apng_bytes = fs::read(&apng_out).expect("read apng");
    assert!(apng_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    assert!(apng_bytes.windows(4).any(|w| w == b"acTL"));
    assert!(apng_bytes.windows(4).any(|w| w == b"fcTL"));
    assert!(apng_bytes.windows(4).any(|w| w == b"fdAT"));

    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn cli_video_render_sfx_and_burned_subtitles() {
    let tmp = std::env::temp_dir().join(format!("codecard-sfx-sub-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("tests/fixtures/video-auth-refactor.codecard.json");
    let srt_path = tmp.join("narration.srt");
    fs::write(
      &srt_path,
      "1\n00:00:00,000 --> 00:00:02,000\n第一幕：字节比较会泄露计时侧信道\n\n2\n00:00:02,000 --> 00:00:04,500\n第二幕：替换为 subtle::ConstantTimeEq 恒定时间校验\n\n3\n00:00:04,500 --> 00:00:06,500\n第三幕：运行 cargo test 全绿通过\n",
    )
    .expect("write srt");

    let mut engine = TextEngine::with_default_fonts();

    // Error guard: --burn-subtitles without --srt/--tts-json must fail clearly.
    let err = render_video_file(
      &fixture,
      VideoFormat::PngSeq,
      &tmp.join("bad"),
      Some(2),
      0.25,
      None,
      None,
      false,
      SfxPreset::None,
      true,
      4,
      true,
      crate::ThemePolicy::default(),
      None,
      &mut engine,
    )
    .expect_err("must reject burn-subtitles without timeline");
    assert!(err.contains("--burn-subtitles"));

    // PNG sequence + mechanical SFX + burned subtitles.
    let seq_dir = tmp.join("seq_sfx");
    let seq_res = render_video_file(
      &fixture,
      VideoFormat::PngSeq,
      &seq_dir,
      Some(2),
      0.35,
      Some(&srt_path),
      None,
      false,
      SfxPreset::Mechanical,
      true,
      4,
      true,
      crate::ThemePolicy::default(),
      None,
      &mut engine,
    )
    .expect("render png-seq with sfx + subtitles");
    assert_eq!(seq_res["ok"], true);
    assert_eq!(seq_res["sfx"], "mechanical");
    assert_eq!(seq_res["burned_subtitles"], 3);
    let wav_path = seq_dir.join("sfx.wav");
    assert!(wav_path.exists());
    let wav_bytes = fs::read(&wav_path).expect("read wav");
    assert!(wav_bytes.starts_with(b"RIFF") && &wav_bytes[8..12] == b"WAVE");
    assert!(
      seq_res["ffmpeg_command"]
        .as_str()
        .unwrap_or("")
        .contains("sfx.wav")
    );

    // Animated SVG + burned subtitles + companion WAV.
    let svg_out = tmp.join("sub_anim.svg");
    let svg_res = render_video_file(
      &fixture,
      VideoFormat::SvgAnim,
      &svg_out,
      None,
      1.0,
      Some(&srt_path),
      None,
      false,
      SfxPreset::Subtle,
      true,
      4,
      true,
      crate::ThemePolicy::default(),
      None,
      &mut engine,
    )
    .expect("render svg-anim with subtitles + sfx");
    assert_eq!(svg_res["burned_subtitles"], 3);
    let svg_text = fs::read_to_string(&svg_out).expect("read svg");
    assert!(svg_text.contains("@keyframes cc-sub-0"));
    assert!(svg_text.contains("ConstantTimeEq"));
    assert!(tmp.join("sub_anim.sfx.wav").exists());

    // When ffmpeg is available, verify muxed MP4 with SFX audio stream + burned subtitles!
    if detect_ffmpeg().is_some() {
      let mp4_out = tmp.join("muxed.mp4");
      let mp4_res = render_video_file(
        &fixture,
        VideoFormat::Mp4,
        &mp4_out,
        Some(4),
        0.35,
        Some(&srt_path),
        None,
        false,
        SfxPreset::Mechanical,
        true,
        8,
        true,
        crate::ThemePolicy::default(),
        None,
        &mut engine,
      )
      .expect("render muxed mp4");
      assert_eq!(mp4_res["ok"], true);
      assert_eq!(mp4_res["has_audio"], true);
      assert_eq!(mp4_res["burned_subtitles"], 3);
      assert!(mp4_out.exists() && fs::metadata(&mp4_out).expect("meta").len() > 2_000);
    }

    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn cli_video_composite_specdraw_split_and_pip_with_audio() {
    assert_eq!(
      CompositeLayout::parse_name("split-h"),
      Some(CompositeLayout::SplitH)
    );
    assert_eq!(
      CompositeLayout::parse_name("split-v"),
      Some(CompositeLayout::SplitV)
    );
    assert_eq!(
      CompositeLayout::parse_name("pip"),
      Some(CompositeLayout::Pip)
    );
    assert_eq!(
      normalize_ffmpeg_hex_color(Some("#1e293b"), "dark").expect("hex"),
      ("0x1e293b".to_string(), "0x334155".to_string())
    );
    assert!(normalize_ffmpeg_hex_color(Some("not-hex"), "dark").is_err());

    if detect_ffmpeg().is_none() || specdraw_bridge::detect_specdraw().is_none() {
      return;
    }

    let tmp = std::env::temp_dir().join(format!(
      "codecard-composite-specdraw-test-{}",
      std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("tests/fixtures/video-auth-refactor.codecard.json");
    let mut engine = TextEngine::with_default_fonts();

    // 1. Render a transparent WebM VP9 Alpha overlay with procedural SFX audio.
    let overlay_webm = tmp.join("overlay.webm");
    let ov_res = render_video_file(
      &fixture,
      VideoFormat::WebmAlpha,
      &overlay_webm,
      Some(4),
      0.35,
      None,
      None,
      false,
      SfxPreset::Mechanical,
      false,
      8,
      true,
      crate::ThemePolicy::default(),
      None,
      &mut engine,
    )
    .expect("render alpha overlay");
    assert_eq!(ov_res["has_audio"], true);

    // 2. Generate a real SpecDraw architecture diagram IR and a tiny narration WAV.
    let specdraw_ir = tmp.join("arch.specdraw.yaml");
    let init_out = ProcessCommand::new("specdraw")
      .args(["init", "--kind", "arch"])
      .output()
      .expect("specdraw init");
    assert!(init_out.status.success());
    fs::write(&specdraw_ir, init_out.stdout).expect("write specdraw");

    let narration_wav = tmp.join("narration.wav");
    let silence = vec![0.02f32; 44_100 * 3];
    fs::write(
      &narration_wav,
      codecard_core::animate::encode_pcm16_mono_wav(&silence, 44_100),
    )
    .expect("write wav");

    // 3. Composite in split-h (Left: SpecDraw dark diagram, Right: CodeCard alpha animation + mixed audio).
    let split_out = tmp.join("split-h.mp4");
    let split_res = composite_overlay(
      &specdraw_ir,
      &overlay_webm,
      &split_out,
      CompositeLayout::SplitH,
      Some(&narration_wav),
      "dark",
      None,
      OverlayPosition::Center,
      None,
      None,
      1.0,
      0.0,
    )
    .expect("composite split-h");
    assert_eq!(split_res["ok"], true);
    assert_eq!(split_res["layout"], "split-h");
    assert_eq!(split_res["has_audio"], true);
    assert_eq!(split_res["width"], 1920);
    assert_eq!(split_res["height"], 1080);
    assert!(split_out.exists() && fs::metadata(&split_out).expect("meta").len() > 5_000);
    assert_eq!(probe_media_dimensions(&split_out), Some((1920, 1080)));
    assert!(probe_has_audio_stream(&split_out));

    // 4. Composite in pip mode preserving overlay SFX.
    let pip_out = tmp.join("pip.mp4");
    let pip_res = composite_overlay(
      &specdraw_ir,
      &overlay_webm,
      &pip_out,
      CompositeLayout::Pip,
      None,
      "dark",
      None,
      OverlayPosition::BottomRight,
      None,
      None,
      1.0,
      0.0,
    )
    .expect("composite pip");
    assert_eq!(pip_res["ok"], true);
    assert_eq!(pip_res["layout"], "pip");
    assert_eq!(pip_res["has_audio"], true);
    assert!(pip_out.exists() && fs::metadata(&pip_out).expect("meta").len() > 5_000);

    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn cli_video_narration_emits_srt_manifest_burned_svg_and_optional_tts_mux() {
    let tmp = std::env::temp_dir().join(format!("codecard-narration-vid-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    let ir_path = tmp.join("narration.codecard.yaml");
    fs::write(
      &ir_path,
      r#"version: "0.1"
meta:
  slug: "narration-video"
  title: "Narration-Driven Video Loop"
canvas:
  preset: "video-16x9"
card:
  kind: "sequence"
  language: "rust"
  fps: 30
  steps:
    - id: "step_lock"
      title: "1. Copy snapshot inside scope"
      narration: "先在局部作用域内拷贝快照并立即释放互斥锁。"
      code: |
        let snap = { let g = mu.lock()?; g.clone() };
        tx.send(snap).await?;
      focus:
        items:
          - target: { match: "let snap =" }
    - id: "step_await"
      title: "2. Await without holding lock"
      narration: "Now safely await async I/O without holding the guard."
      focus:
        items:
          - target: { match: "tx.send(snap).await?;" }
"#,
    )
    .expect("write ir");

    let svg_out = tmp.join("narration.anim.svg");
    let srt_out = tmp.join("narration.srt");
    let manifest_out = tmp.join("narration.tts.json");
    let mut engine = TextEngine::with_default_fonts();
    let policy = crate::ThemePolicy::resolve(None).expect("policy");

    let svg_res = render_video_file_with_narration(
      &ir_path,
      VideoFormat::SvgAnim,
      &svg_out,
      None,
      1.0,
      None,
      None,
      false,
      SfxPreset::None,
      true,
      NarrationRenderOptions {
        emit_srt: Some(&srt_out),
        emit_tts_manifest: Some(&manifest_out),
        tts_cmd: None,
      },
      DEFAULT_FRAME_BATCH_SIZE,
      true,
      policy,
      None,
      &mut engine,
    )
    .expect("render narration svg-anim");

    assert_eq!(svg_res["ok"], true);
    assert_eq!(svg_res["burned_subtitles"], 2);
    assert_eq!(svg_res["narration_cues"], 2);

    let srt_raw = fs::read_to_string(&srt_out).expect("read srt");
    let parsed_srt = codecard_core::animate::parse_srt(&srt_raw).expect("parse emitted srt");
    assert_eq!(parsed_srt.len(), 2);
    assert!(parsed_srt[0].text.contains("拷贝快照"));

    let manifest_raw = fs::read_to_string(&manifest_out).expect("read manifest");
    let parsed_tts =
      codecard_core::animate::parse_tts_json(&manifest_raw).expect("parse emitted manifest");
    assert_eq!(parsed_tts.len(), 2);

    let svg_raw = fs::read_to_string(&svg_out).expect("read svg");
    assert!(svg_raw.contains("拷贝快照"));
    assert!(!svg_raw.contains("<foreignObject"));

    // If ffmpeg is installed, also verify `--tts-cmd` external audio synthesis & muxing into `.mp4`!
    if detect_ffmpeg().is_some() {
      let mp4_out = tmp.join("narration.mp4");
      let mp4_res = render_video_file_with_narration(
        &ir_path,
        VideoFormat::Mp4,
        &mp4_out,
        Some(4),
        0.5,
        None,
        None,
        false,
        SfxPreset::Subtle,
        true,
        NarrationRenderOptions {
          emit_srt: None,
          emit_tts_manifest: None,
          tts_cmd: Some(
            "ffmpeg -y -hide_banner -loglevel error -f lavfi -i sine=frequency=520:duration=0.4 -c:a pcm_s16le \"{out}\"",
          ),
        },
        4,
        true,
        policy,
        None,
        &mut engine,
      )
      .expect("render narration mp4 with tts-cmd");
      assert_eq!(mp4_res["ok"], true);
      assert_eq!(mp4_res["has_audio"], true);
      assert_eq!(mp4_res["tts_cues_synthesized"], 2);
      assert!(probe_has_audio_stream(&mp4_out));
    }

    let _ = fs::remove_dir_all(&tmp);
  }
}
