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
  CompiledStoryboard, DEFAULT_FRAME_BATCH_SIZE, VideoRenderStats, apply_schedule_to_document,
  apply_schedule_to_storyboard, build_storyboard, export_animated_svg, export_apng,
  export_png_sequence, format_timestamp_ms, stream_straight_rgba_frames, video_frame_dimensions,
};
use codecard_core::ir::Document;
use codecard_core::lint::validate_document;
use codecard_core::render::RenderError;
use codecard_core::text::{TextEngine, TextRenderMode};
use codecard_core::{IrFormat, detect_ir_format};
use serde::Serialize;
use serde_json::json;

use crate::{format_report_human, load_and_bind_external_timeline, read_input};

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
  /// Composites a transparent CodeCard animation (`.mov` / `.webm`) cleanly onto a base video.
  Composite {
    /// Base background video file (e.g. talking-head or screencast `.mp4`).
    #[arg(long)]
    base: PathBuf,
    /// Transparent CodeCard overlay video (`.mov` ProRes 4444 or `.webm` VP9 Alpha).
    #[arg(long)]
    overlay: PathBuf,
    /// Output composited `.mp4` video path.
    #[arg(short, long)]
    output: PathBuf,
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

/// Builds a copy-pasteable `ffmpeg` command converting a PNG frame directory into `format`.
#[must_use]
pub fn suggested_ffmpeg_command(
  frames_dir: &Path,
  fps: u16,
  format: VideoFormat,
  target_output: &Path,
) -> String {
  let pattern = frames_dir.join("%05d.png");
  let out = target_output.display();
  match format {
    VideoFormat::ProresAlpha => format!(
      "ffmpeg -y -framerate {fps} -i \"{}\" -c:v prores_ks -profile:v 4444 -vendor apl0 -pix_fmt yuva444p10le \"{out}\"",
      pattern.display()
    ),
    VideoFormat::WebmAlpha | VideoFormat::PngSeq | VideoFormat::SvgAnim | VideoFormat::Apng => {
      format!(
        "ffmpeg -y -framerate {fps} -i \"{}\" -c:v libvpx-vp9 -pix_fmt yuva420p -auto-alt-ref 0 -crf 24 -b:v 0 \"{out}\"",
        pattern.display()
      )
    }
    VideoFormat::Mp4 => format!(
      "ffmpeg -y -framerate {fps} -i \"{}\" -vf format=yuv420p -c:v libx264 -crf 18 -preset fast -movflags +faststart \"{out}\"",
      pattern.display()
    ),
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
      batch_size,
      strict,
      json: as_json,
    } => {
      let summary = render_video_file(
        &input,
        format,
        &output,
        fps,
        scale,
        srt.as_deref(),
        tts_json.as_deref(),
        write_timeline,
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
          "composited {} onto {} -> {} ({:.1} ms)",
          overlay.display(),
          base.display(),
          output.display(),
          summary["elapsed_ms"].as_f64().unwrap_or(0.0)
        )))
      }
    }
  }
}

/// Core shared video renderer consumed by both CLI `codecard video render` and MCP `codecard_video`.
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
  render_video_source(
    &raw,
    format,
    output,
    fps_override,
    scale,
    srt_path,
    tts_json_path,
    write_back,
    batch_size,
    strict,
    theme_policy,
    backdrop_override,
    engine,
  )
}

/// Renders a raw IR YAML/JSON string into a video file or transparent PNG sequence.
#[allow(clippy::too_many_arguments)]
pub fn render_video_source(
  raw_ir: &str,
  format: VideoFormat,
  output: &Path,
  fps_override: Option<u16>,
  scale: f32,
  srt_path: Option<&Path>,
  tts_json_path: Option<&Path>,
  write_timeline_path: Option<&Path>,
  batch_size: usize,
  strict: bool,
  theme_policy: crate::ThemePolicy,
  backdrop_override: Option<codecard_core::ir::Backdrop>,
  engine: &mut TextEngine,
) -> Result<serde_json::Value, String> {
  let started = Instant::now();
  let mut doc = Document::parse_with_diagnostics(raw_ir).map_err(|r| format_report_human(&r))?;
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

  if srt_path.is_some() || tts_json_path.is_some() {
    let schedule = load_and_bind_external_timeline(&doc, srt_path, tts_json_path)
      .map_err(|diag| format!("[{}] {}", diag.code, diag.message))?;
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
  }

  if format == VideoFormat::SvgAnim {
    let svg = export_animated_svg(&storyboard);
    if let Some(parent) = output.parent()
      && !parent.as_os_str().is_empty()
    {
      fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(output, svg.as_bytes())
      .map_err(|e| format!("failed to write animated SVG '{}': {e}", output.display()))?;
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

  let compiled = CompiledStoryboard::compile(storyboard);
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
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let suggested = suggested_ffmpeg_command(
      output,
      effective_fps,
      VideoFormat::WebmAlpha,
      &output.with_extension(VideoFormat::WebmAlpha.extension()),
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
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let cmd = suggested_ffmpeg_command(&fallback_dir, effective_fps, format, output);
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
      "stats": stats,
      "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
    }));
  };

  if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
    fs::create_dir_all(parent)
      .map_err(|e| format!("failed to create directory '{}': {e}", parent.display()))?;
  }

  let (width, height) = video_frame_dimensions(&compiled, scale, true);
  let stats = encode_via_ffmpeg_stdin(
    &compiled,
    engine,
    effective_fps,
    scale,
    batch_size,
    width,
    height,
    format,
    output,
  )?;

  let file_bytes = fs::metadata(output).map_or(0, |m| m.len());
  let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;

  Ok(json!({
    "ok": true,
    "slug": doc.meta.slug,
    "format": format.as_str(),
    "has_alpha": format.has_alpha(),
    "output": output.display().to_string(),
    "bytes": file_bytes,
    "fallback_png_seq": false,
    "ffmpeg": ffmpeg_ver,
    "timeline_written": timeline_written,
    "bound_steps": bound_steps,
    "stats": stats,
    "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
  }))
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
        "-an",
      ]);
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
        "-an",
      ]);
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
        "-an",
      ]);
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

/// Composites a transparent CodeCard animation (`.mov` or `.webm`) onto a base background video.
#[allow(clippy::too_many_arguments)]
pub fn composite_overlay(
  base: &Path,
  overlay: &Path,
  output: &Path,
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
    return Err(format!("base video '{}' does not exist", base.display()));
  }
  if !overlay.exists() {
    return Err(format!(
      "overlay video '{}' does not exist",
      overlay.display()
    ));
  }
  if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
    fs::create_dir_all(parent)
      .map_err(|e| format!("failed to create directory '{}': {e}", parent.display()))?;
  }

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

  let enable_clause = if start_secs > 0.001 {
    format!(":enable='gte(t,{start_secs:.3})'")
  } else {
    String::new()
  };
  let filter_complex = format!(
    "[1:v]{}[ov];[0:v][ov]overlay=x={x}:y={y}:eof_action=pass{enable_clause},format=yuv420p[vout]",
    ov_filters.join(",")
  );

  let mut cmd = ProcessCommand::new("ffmpeg");
  cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-i"]);
  cmd.arg(base);

  // Explicit libvpx-vp9 decoder is mandatory so FFmpeg preserves the alpha channel of WebM VP9!
  if overlay
    .extension()
    .and_then(|e| e.to_str())
    .is_some_and(|ext| ext.eq_ignore_ascii_case("webm"))
  {
    cmd.args(["-c:v", "libvpx-vp9"]);
  }
  cmd.arg("-i").arg(overlay);

  cmd.args([
    "-filter_complex",
    &filter_complex,
    "-map",
    "[vout]",
    "-map",
    "0:a?",
    "-c:v",
    "libx264",
    "-crf",
    "18",
    "-preset",
    "fast",
    "-c:a",
    "copy",
    "-movflags",
    "+faststart",
  ]);
  cmd.arg(output);

  let out = cmd
    .output()
    .map_err(|e| format!("failed to run ffmpeg composite: {e}"))?;
  if !out.status.success() {
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    return Err(format!("ffmpeg composite failed: {stderr}"));
  }

  let bytes = fs::metadata(output).map_or(0, |m| m.len());
  let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
  Ok(json!({
    "ok": true,
    "base": base.display().to_string(),
    "overlay": overlay.display().to_string(),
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
    );
    assert!(prores.contains("prores_ks") && prores.contains("yuva444p10le"));

    let webm = suggested_ffmpeg_command(
      Path::new("/tmp/frames"),
      30,
      VideoFormat::WebmAlpha,
      Path::new("/tmp/out.webm"),
    );
    assert!(webm.contains("libvpx-vp9") && webm.contains("yuva420p"));
  }

  #[test]
  fn cli_video_render_png_seq_and_optional_webm_alpha() {
    let tmp = std::env::temp_dir().join(format!("codecard-video-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("../../fixtures/video-auth-refactor.codecard.json");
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
      .join("../../fixtures/video-auth-refactor.codecard.json");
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
}
