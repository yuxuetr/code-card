//! One-click multi-format export pipeline for CodeCard Studio (`S3.3`).
//!
//! Supports pure-Rust zero-dependency exports for SVG, 2x/3x transparent PNG,
//! 0-raster vector PDF, 16:9 native PPTX (progressive slides for `sequence`),
//! transparent PNG video frame sequences, and optional `ffmpeg` Alpha video pipes.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use codecard_core::animate::{
  CompiledStoryboard, DEFAULT_FRAME_BATCH_SIZE, build_storyboard, cues_from_narration,
  export_animated_svg, export_apng, export_png_sequence, export_srt, export_tts_manifest_json,
  stream_straight_rgba_frames, video_frame_dimensions,
};
use codecard_core::export::html_player::{HtmlPlayerOptions, export_document_html_player};
use codecard_core::export::pptx::export_document_pptx;
use codecard_core::ir::Document;
use codecard_core::render::{render_document_all_steps_pdf, render_document_step_png};
use codecard_core::text::{TextEngine, TextRenderMode};

use crate::state::{StudioFontOptions, StudioWorkspace};

/// Immutable, `Send`-safe export payload snapshotted from [`StudioWorkspace`] so heavy
/// multi-frame video, 300 DPI PPTX, and multi-page vector PDF renders run off the UI thread.
#[derive(Debug, Clone)]
pub struct ExportSnapshot {
  pub doc: Document,
  pub svg: String,
  pub font_options: StudioFontOptions,
  pub step_index: usize,
  pub parse_error: Option<String>,
}

impl ExportSnapshot {
  #[must_use]
  pub fn from_workspace(ws: &StudioWorkspace) -> Self {
    Self {
      doc: ws.doc.clone(),
      svg: ws.preview.svg.clone(),
      font_options: ws.font_options().clone(),
      step_index: ws.preview.step_index,
      parse_error: ws.parse_error.clone(),
    }
  }
}

/// Supported Studio one-click export formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioExportFormat {
  Svg,
  Png2x,
  Png3x,
  VectorPdf,
  Pptx,
  HtmlPlayer,
  HtmlPlayerEmbed,
  AnimatedSvg,
  VideoApng,
  VideoPngSeq,
  VideoWebmAlpha,
  VideoProresAlpha,
  SubtitlesSrt,
  TtsManifestJson,
}

impl StudioExportFormat {
  #[must_use]
  pub const fn label(self) -> &'static str {
    match self {
      Self::Svg => "Pure SVG",
      Self::Png2x => "Transparent PNG (2×)",
      Self::Png3x => "300 DPI PNG (3×)",
      Self::VectorPdf => "Vector PDF (0 Raster)",
      Self::Pptx => "PowerPoint Deck (.pptx)",
      Self::HtmlPlayer => "Interactive HTML (.html)",
      Self::HtmlPlayerEmbed => "Embeddable HTML (.html)",
      Self::AnimatedSvg => "Animated SVG (Zero-Dep)",
      Self::VideoApng => "Transparent APNG (Zero-Dep)",
      Self::VideoPngSeq => "Video PNG Sequence (Zero-Dep)",
      Self::VideoWebmAlpha => "WebM VP9 Alpha (.webm)",
      Self::VideoProresAlpha => "ProRes 4444 Alpha (.mov)",
      Self::SubtitlesSrt => "SubRip Subtitles (.srt)",
      Self::TtsManifestJson => "TTS Manifest (.json)",
    }
  }

  #[must_use]
  pub const fn extension(self) -> &'static str {
    match self {
      Self::Svg | Self::AnimatedSvg => "svg",
      Self::Png2x | Self::Png3x => "png",
      Self::VectorPdf => "pdf",
      Self::Pptx => "pptx",
      Self::HtmlPlayer | Self::HtmlPlayerEmbed => "html",
      Self::VideoApng => "apng",
      Self::VideoPngSeq => "frames",
      Self::VideoWebmAlpha => "webm",
      Self::VideoProresAlpha => "mov",
      Self::SubtitlesSrt => "srt",
      Self::TtsManifestJson => "json",
    }
  }

  #[must_use]
  pub fn default_filename(self, slug: &str) -> String {
    match self {
      Self::HtmlPlayerEmbed => format!("{slug}-embed.html"),
      Self::AnimatedSvg => format!("{slug}-animated.svg"),
      Self::VideoPngSeq => format!("{slug}-frames"),
      Self::TtsManifestJson => format!("{slug}-tts.json"),
      _ => format!("{slug}.{}", self.extension()),
    }
  }
}

/// Returns `true` when `ffmpeg` is available on `PATH` for direct Alpha video encoding.
#[must_use]
pub fn ffmpeg_available() -> bool {
  Command::new("ffmpeg")
    .arg("-version")
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .status()
    .is_ok_and(|s| s.success())
}

/// Spawns a dedicated background worker thread to run [`export_snapshot_to_path`] without
/// blocking the Dioxus UI thread, resolving an event-driven oneshot channel (0 idle polling).
#[must_use]
pub fn export_snapshot_in_background(
  snapshot: ExportSnapshot,
  format: StudioExportFormat,
  target: PathBuf,
) -> tokio::sync::oneshot::Receiver<Result<String, String>> {
  let (tx, rx) = tokio::sync::oneshot::channel();
  std::thread::spawn(move || {
    let result = export_snapshot_to_path(&snapshot, format, &target);
    let _ = tx.send(result);
  });
  rx
}

/// Exports an immutable [`ExportSnapshot`] to `target` using an isolated [`TextEngine`].
pub fn export_snapshot_to_path(
  snapshot: &ExportSnapshot,
  format: StudioExportFormat,
  target: &Path,
) -> Result<String, String> {
  if let Some(ref err) = snapshot.parse_error {
    return Err(format!("fix IR syntax error before exporting: {err}"));
  }
  if format == StudioExportFormat::Svg {
    std::fs::write(target, snapshot.svg.as_bytes())
      .map_err(|e| format!("failed to write SVG {}: {e}", target.display()))?;
    return Ok(format!("Exported pure SVG to {}", target.display()));
  }
  if matches!(
    format,
    StudioExportFormat::SubtitlesSrt | StudioExportFormat::TtsManifestJson
  ) {
    return export_narration_artifact(&snapshot.doc, format, target);
  }
  let mut engine = snapshot.font_options.build_text_engine();
  export_with_engine(
    &snapshot.doc,
    snapshot.step_index,
    &snapshot.svg,
    &mut engine,
    format,
    target,
  )
}

/// Exports the active workspace document to `target` in `format` synchronously.
pub fn export_workspace_to_path(
  ws: &mut StudioWorkspace,
  format: StudioExportFormat,
  target: &Path,
) -> Result<String, String> {
  if let Some(ref err) = ws.parse_error {
    return Err(format!("fix IR syntax error before exporting: {err}"));
  }
  let doc = ws.doc.clone();
  let step_index = ws.preview.step_index;
  let svg = ws.preview.svg.clone();
  export_with_engine(&doc, step_index, &svg, ws.text_engine_mut(), format, target)
}

fn export_with_engine(
  doc: &Document,
  step_index: usize,
  svg: &str,
  engine: &mut TextEngine,
  format: StudioExportFormat,
  target: &Path,
) -> Result<String, String> {
  match format {
    StudioExportFormat::Svg => {
      std::fs::write(target, svg.as_bytes())
        .map_err(|e| format!("failed to write SVG {}: {e}", target.display()))?;
      Ok(format!("Exported pure SVG to {}", target.display()))
    }
    StudioExportFormat::Png2x => {
      let bytes =
        render_document_step_png(doc, step_index, engine, 2.0).map_err(|e| e.to_string())?;
      std::fs::write(target, &bytes)
        .map_err(|e| format!("failed to write PNG {}: {e}", target.display()))?;
      Ok(format!(
        "Exported 2× transparent PNG ({} KB) to {}",
        bytes.len() / 1024,
        target.display()
      ))
    }
    StudioExportFormat::Png3x => {
      let bytes =
        render_document_step_png(doc, step_index, engine, 3.0).map_err(|e| e.to_string())?;
      std::fs::write(target, &bytes)
        .map_err(|e| format!("failed to write 3× PNG {}: {e}", target.display()))?;
      Ok(format!(
        "Exported 300 DPI PNG ({} KB) to {}",
        bytes.len() / 1024,
        target.display()
      ))
    }
    StudioExportFormat::VectorPdf => {
      let bytes = render_document_all_steps_pdf(doc, engine).map_err(|e| e.to_string())?;
      std::fs::write(target, &bytes)
        .map_err(|e| format!("failed to write PDF {}: {e}", target.display()))?;
      Ok(format!(
        "Exported pure-vector PDF ({} KB) to {}",
        bytes.len() / 1024,
        target.display()
      ))
    }
    StudioExportFormat::Pptx => {
      let bytes = export_document_pptx(doc, engine, 3.0).map_err(|e| e.to_string())?;
      std::fs::write(target, &bytes)
        .map_err(|e| format!("failed to write PPTX {}: {e}", target.display()))?;
      Ok(format!(
        "Exported 16:9 PPTX deck ({} KB) to {}",
        bytes.len() / 1024,
        target.display()
      ))
    }
    StudioExportFormat::HtmlPlayer | StudioExportFormat::HtmlPlayerEmbed => {
      let embed = format == StudioExportFormat::HtmlPlayerEmbed;
      let opts = HtmlPlayerOptions {
        embed,
        initial_step: step_index,
        autoplay: false,
      };
      let html = export_document_html_player(doc, engine, &opts).map_err(|e| e.to_string())?;
      std::fs::write(target, html.as_bytes())
        .map_err(|e| format!("failed to write HTML {}: {e}", target.display()))?;
      Ok(format!(
        "Exported offline interactive HTML ({} KB) to {}",
        html.len() / 1024,
        target.display()
      ))
    }
    StudioExportFormat::AnimatedSvg => {
      let sb =
        build_storyboard(doc, engine, TextRenderMode::BrowserClean).map_err(|e| e.to_string())?;
      let anim_svg = export_animated_svg(&sb);
      std::fs::write(target, anim_svg.as_bytes())
        .map_err(|e| format!("failed to write animated SVG {}: {e}", target.display()))?;
      Ok(format!(
        "Exported pure-vector Animated SVG ({} KB) to {}",
        anim_svg.len() / 1024,
        target.display()
      ))
    }
    StudioExportFormat::VideoApng => {
      let compiled = compile_doc_for_raster(doc, engine)?;
      let fontdb = engine.usvg_fontdb();
      let res = export_apng(&compiled, fontdb, None, 1.0, DEFAULT_FRAME_BATCH_SIZE, 0)
        .map_err(|e| e.to_string())?;
      std::fs::write(target, &res.bytes)
        .map_err(|e| format!("failed to write APNG {}: {e}", target.display()))?;
      Ok(format!(
        "Exported transparent APNG ({} frames, {} KB) to {}",
        res.encoded_frames,
        res.bytes.len() / 1024,
        target.display()
      ))
    }
    StudioExportFormat::VideoPngSeq => {
      let compiled = compile_doc_for_raster(doc, engine)?;
      let fontdb = engine.usvg_fontdb();
      let stats = export_png_sequence(
        &compiled,
        fontdb,
        None,
        1.0,
        DEFAULT_FRAME_BATCH_SIZE,
        target,
      )
      .map_err(|e| e.to_string())?;
      Ok(format!(
        "Exported {} transparent PNG frames ({}×{}) to {}",
        stats.total_frames,
        stats.width,
        stats.height,
        target.display()
      ))
    }
    StudioExportFormat::SubtitlesSrt | StudioExportFormat::TtsManifestJson => {
      export_narration_artifact(doc, format, target)
    }
    StudioExportFormat::VideoWebmAlpha | StudioExportFormat::VideoProresAlpha => {
      if !ffmpeg_available() {
        return Err(
          "ffmpeg not found on PATH; use 'Video PNG Sequence (Zero-Dep)' for zero-dependency alpha export."
            .to_owned(),
        );
      }
      let compiled = compile_doc_for_raster(doc, engine)?;
      let fontdb = engine.usvg_fontdb();
      let (w, h) = video_frame_dimensions(&compiled, 1.0, true);
      let fps = compiled.storyboard.fps.max(1);
      let size_arg = format!("{w}x{h}");
      let fps_arg = fps.to_string();

      let mut cmd = Command::new("ffmpeg");
      cmd
        .args([
          "-y",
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
        StudioExportFormat::VideoWebmAlpha => {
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
        StudioExportFormat::VideoProresAlpha => {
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
        _ => unreachable!("only alpha video formats reach ffmpeg pipe"),
      }
      cmd.arg(target);

      let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to launch ffmpeg: {e}"))?;
      let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "ffmpeg stdin unavailable".to_owned())?;

      struct PipeErr(String);
      impl From<codecard_core::render::RenderError> for PipeErr {
        fn from(err: codecard_core::render::RenderError) -> Self {
          Self(err.to_string())
        }
      }

      let stats = stream_straight_rgba_frames(
        &compiled,
        fontdb,
        None,
        1.0,
        DEFAULT_FRAME_BATCH_SIZE,
        true,
        |_idx, rgba| {
          stdin
            .write_all(rgba)
            .map_err(|e| PipeErr(format!("ffmpeg stdin pipe error: {e}")))
        },
      )
      .map_err(|e| e.0)?;
      drop(stdin);

      let output = child
        .wait_with_output()
        .map_err(|e| format!("failed waiting on ffmpeg: {e}"))?;
      if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffmpeg failed: {stderr}"));
      }

      Ok(format!(
        "Exported {} ({} frames @ {}fps) to {}",
        format.label(),
        stats.total_frames,
        fps,
        target.display()
      ))
    }
  }
}

fn export_narration_artifact(
  doc: &Document,
  format: StudioExportFormat,
  target: &Path,
) -> Result<String, String> {
  let (schedule, cues) = cues_from_narration(doc).map_err(|e| e.to_string())?;
  if cues.is_empty() {
    return Err(
      "No narration script found; enter narration text on at least one sequence step first."
        .to_owned(),
    );
  }
  match format {
    StudioExportFormat::SubtitlesSrt => {
      let srt = export_srt(&cues, false);
      std::fs::write(target, srt.as_bytes())
        .map_err(|e| format!("failed to write SRT {}: {e}", target.display()))?;
      Ok(format!(
        "Exported SubRip subtitles ({} cue(s)) to {}",
        cues.len(),
        target.display()
      ))
    }
    StudioExportFormat::TtsManifestJson => {
      let json = export_tts_manifest_json(doc, &schedule, &cues);
      std::fs::write(target, json.as_bytes())
        .map_err(|e| format!("failed to write TTS manifest {}: {e}", target.display()))?;
      Ok(format!(
        "Exported TTS manifest ({} cue(s)) to {}",
        cues.len(),
        target.display()
      ))
    }
    _ => {
      // Callers only invoke `export_narration_artifact` for `SubtitlesSrt` / `TtsManifestJson`.
      unreachable!("unexpected format passed to export_narration_artifact")
    }
  }
}

fn compile_doc_for_raster(
  doc: &Document,
  engine: &mut TextEngine,
) -> Result<CompiledStoryboard, String> {
  let sb = build_storyboard(doc, engine, TextRenderMode::UsvgExact).map_err(|e| e.to_string())?;
  Ok(CompiledStoryboard::compile(sb))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::state::BuiltInSample;

  #[test]
  fn exports_svg_png_vector_pdf_pptx_and_video_png_sequence() {
    let dir = tempfile::tempdir().expect("tempdir");

    let mut ws_ppt = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load ppt");

    let svg_path = dir.path().join("card.svg");
    export_workspace_to_path(&mut ws_ppt, StudioExportFormat::Svg, &svg_path).expect("export svg");
    let svg_text = std::fs::read_to_string(&svg_path).expect("read svg");
    assert!(svg_text.starts_with("<svg ") && !svg_text.contains("foreignObject"));

    let png_path = dir.path().join("card.png");
    export_workspace_to_path(&mut ws_ppt, StudioExportFormat::Png2x, &png_path)
      .expect("export png");
    let png_bytes = std::fs::read(&png_path).expect("read png");
    assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

    let pdf_path = dir.path().join("card.pdf");
    export_workspace_to_path(&mut ws_ppt, StudioExportFormat::VectorPdf, &pdf_path)
      .expect("export pdf");
    let pdf_bytes = std::fs::read(&pdf_path).expect("read pdf");
    assert!(pdf_bytes.starts_with(b"%PDF-"));
    assert!(
      !pdf_bytes
        .windows(b"/Subtype /Image".len())
        .any(|w| w == b"/Subtype /Image"),
      "Studio vector PDF must contain 0 raster XObjects"
    );

    let pptx_path = dir.path().join("card.pptx");
    export_workspace_to_path(&mut ws_ppt, StudioExportFormat::Pptx, &pptx_path)
      .expect("export pptx");
    let pptx_bytes = std::fs::read(&pptx_path).expect("read pptx");
    assert!(pptx_bytes.starts_with(b"PK\x03\x04"));

    let html_path = dir.path().join("card.html");
    export_workspace_to_path(&mut ws_ppt, StudioExportFormat::HtmlPlayer, &html_path)
      .expect("export html player");
    let html_str = std::fs::read_to_string(&html_path).expect("read html");
    assert!(html_str.starts_with("<!DOCTYPE html>"));
    assert!(!html_str.contains("backdrop-filter"));

    let embed_path = dir.path().join("card-embed.html");
    export_workspace_to_path(
      &mut ws_ppt,
      StudioExportFormat::HtmlPlayerEmbed,
      &embed_path,
    )
    .expect("export embed html player");
    let embed_str = std::fs::read_to_string(&embed_path).expect("read embed html");
    assert!(embed_str.contains("cc-embed"));

    // Sequence PNG frame export with a short 2-step sequence.
    let short_seq = r#"version: "0.1"
meta:
  slug: "short-seq"
  title: "Short Seq"
canvas:
  preset: "auto"
  transparent: true
card:
  kind: "sequence"
  language: "rust"
  fps: 6
  steps:
    - id: "s1"
      duration_ms: 600
      code: "let a = 1;"
    - id: "s2"
      duration_ms: 600
      transition: "magic-move"
      transition_ms: 200
      code: "let a = 2;"
"#;
    let mut ws_seq =
      StudioWorkspace::from_raw_source(short_seq.to_owned(), None).expect("parse short seq");
    let frames_dir = dir.path().join("frames");
    export_workspace_to_path(&mut ws_seq, StudioExportFormat::VideoPngSeq, &frames_dir)
      .expect("export png seq");
    assert!(frames_dir.join("00001.png").exists());

    let anim_svg_path = dir.path().join("short-seq-animated.svg");
    export_workspace_to_path(&mut ws_seq, StudioExportFormat::AnimatedSvg, &anim_svg_path)
      .expect("export animated svg");
    let anim_svg_str = std::fs::read_to_string(&anim_svg_path).expect("read animated svg");
    assert!(anim_svg_str.contains("@keyframes cc-step-0"));
    assert!(!anim_svg_str.contains("<script"));
    assert!(!anim_svg_str.contains("<foreignObject"));

    let apng_path = dir.path().join("short-seq.apng");
    export_workspace_to_path(&mut ws_seq, StudioExportFormat::VideoApng, &apng_path)
      .expect("export transparent apng");
    let apng_bytes = std::fs::read(&apng_path).expect("read apng");
    assert!(apng_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    assert!(apng_bytes.windows(4).any(|w| w == b"acTL"));
    assert!(apng_bytes.windows(4).any(|w| w == b"fcTL"));
    assert!(apng_bytes.windows(4).any(|w| w == b"fdAT"));

    let seq_pdf_path = dir.path().join("short-seq.pdf");
    export_workspace_to_path(&mut ws_seq, StudioExportFormat::VectorPdf, &seq_pdf_path)
      .expect("export multi-page sequence pdf");
    let seq_pdf_bytes = std::fs::read(&seq_pdf_path).expect("read sequence pdf");
    let seq_pages =
      codecard_core::export::pdf::inspect_pdf_pages(&seq_pdf_bytes).expect("inspect seq pdf");
    assert_eq!(seq_pages.len(), 2, "2-step sequence PDF must have 2 pages");
    assert!(
      !seq_pdf_bytes
        .windows(b"/Subtype /Image".len())
        .any(|w| w == b"/Subtype /Image"),
      "multi-page sequence PDF must stay 100% vector"
    );

    // Background snapshot export runs off-thread and resolves the oneshot cleanly.
    let bg_png_path = dir.path().join("bg-card.png");
    let snap = ExportSnapshot::from_workspace(&ws_ppt);
    let rx = export_snapshot_in_background(snap, StudioExportFormat::Png2x, bg_png_path.clone());
    let bg_msg = rx
      .blocking_recv()
      .expect("background channel")
      .expect("background export succeeds");
    assert!(bg_msg.contains("PNG"));
    assert!(bg_png_path.exists());
  }
}
