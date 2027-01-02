//! Minimal zero-dependency stdio JSON-RPC 2.0 MCP Server (`codecard mcp`).
//!
//! Reuses a single long-lived [`TextEngine`] across tool calls and exposes 11 tools:
//! - `codecard_schema`: IR v0.1 JSON Schema + presets/themes/modes summary
//! - `codecard_init`: generate a 0-lint starter `.codecard.yaml` / `.codecard.json`
//! - `codecard_from_file`: deterministically extract a real source file slice, Git diff, or Git history sequence into IR
//! - `codecard_trace`: compile real algorithm execution traces (`trace.jsonl`) into verified CodeCard IR or return the trace schema & snippets
//! - `codecard_validate`: parse + run all deterministic lint gates (supports `path`, `srt_path`, `tts_json_path`, `fix`, `strict`)
//! - `codecard_render`: render SVG / PNG / PDF (step or multi-page) / PPTX + optional `include_png_preview: true` multimodal image
//! - `codecard_format`: canonicalize YAML/JSON formatting and optionally prune orphan overrides
//! - `codecard_pptx`: scan existing `.pptx` placeholders, export multi-card decks, or inject cards in-place
//! - `codecard_pdf`: inspect existing PDF pages or overlay a pure-vector code card Form XObject onto whitespace
//! - `codecard_md`: incrementally render (`write`) or CI-verify (`check`) fenced ` ```codecard ` blocks in Markdown/Slidev/Marp docs
//! - `codecard_video`: render parallel transparent code animations (`prores-alpha`, `webm-alpha`, `mp4`, `gif`, `png-seq`) with optional SRT/TTS sync or composite onto a base video

use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use base64::Engine as _;
use codecard_core::animate::{
  CompiledStoryboard, DEFAULT_FRAME_BATCH_SIZE, apply_schedule_to_storyboard, build_storyboard,
};
use codecard_core::diagnostics::ValidationReport;
use codecard_core::export::html_player::{HtmlPlayerOptions, export_document_html_player};
use codecard_core::export::pdf::{
  PdfCoordOrigin, PdfOverlayPlacement, inspect_pdf_pages, overlay_document_on_pdf,
};
use codecard_core::export::pptx::{
  export_document_pptx, export_pptx_slides, inject_pptx_placeholders, render_document_slides,
  scan_pptx_placeholders,
};
use codecard_core::ir::{Backdrop, BackdropPreset, CanvasPreset, Card, Document, ThemePreset};
use codecard_core::lint::{fix_document, validate_document};
use codecard_core::render::export::render_svg_to_pixmap_with_fontdb;
use codecard_core::render::{
  SvgTarget, render_document_all_steps_pdf, render_document_step_pdf, render_document_step_png,
  render_document_step_svg,
};
use codecard_core::text::{TextEngine, TextRenderMode};
use codecard_core::{IR_VERSION, IrFormat, detect_ir_format};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::from_file::{ExtractOptions, extract_document};
use crate::load_and_bind_external_timeline;
use crate::markdown::{MdArgs, MdAssetFormat, run_md};
use crate::templates::StarterKind;
use crate::trace::load_source_slice;
use crate::video::{
  CompositeLayout, NarrationRenderOptions, OverlayPosition, VideoFormat, composite_overlay,
  render_video_source_with_narration,
};

const SERVER_NAME: &str = "codecard";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
  #[allow(dead_code)]
  jsonrpc: Option<String>,
  id: Option<Value>,
  method: String,
  #[serde(default)]
  params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
  jsonrpc: &'static str,
  id: Value,
  #[serde(skip_serializing_if = "Option::is_none")]
  result: Option<Value>,
  #[serde(skip_serializing_if = "Option::is_none")]
  error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
  code: i32,
  message: String,
}

/// Runs the stdio JSON-RPC 2.0 loop reusing a pre-initialized [`TextEngine`].
pub fn serve_stdio<R: BufRead, W: Write>(
  mut reader: R,
  mut writer: W,
  mut engine: TextEngine,
) -> Result<(), String> {
  let mut line = String::new();
  loop {
    line.clear();
    let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
    if n == 0 {
      break;
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
      continue;
    }

    let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
      Ok(r) => r,
      Err(err) => {
        let resp = JsonRpcResponse {
          jsonrpc: "2.0",
          id: Value::Null,
          result: None,
          error: Some(JsonRpcError {
            code: -32700,
            message: format!("Parse error: {err}"),
          }),
        };
        write_response(&mut writer, &resp)?;
        continue;
      }
    };

    // JSON-RPC notifications omit `id` and expect no reply.
    let Some(id) = req.id else {
      continue;
    };

    let resp = dispatch_request(&mut engine, id, &req.method, &req.params);
    write_response(&mut writer, &resp)?;
  }
  Ok(())
}

fn write_response<W: Write>(writer: &mut W, resp: &JsonRpcResponse) -> Result<(), String> {
  let encoded = serde_json::to_string(resp).map_err(|e| e.to_string())?;
  writer
    .write_all(encoded.as_bytes())
    .and_then(|_| writer.write_all(b"\n"))
    .and_then(|_| writer.flush())
    .map_err(|e| e.to_string())
}

fn ok_resp(id: Value, result: Value) -> JsonRpcResponse {
  JsonRpcResponse {
    jsonrpc: "2.0",
    id,
    result: Some(result),
    error: None,
  }
}

fn err_resp(id: Value, code: i32, message: impl Into<String>) -> JsonRpcResponse {
  JsonRpcResponse {
    jsonrpc: "2.0",
    id,
    result: None,
    error: Some(JsonRpcError {
      code,
      message: message.into(),
    }),
  }
}

fn tool_ok(payload: Value) -> Value {
  let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
  json!({
    "content": [{ "type": "text", "text": text }],
    "isError": false
  })
}

fn tool_err(message: impl Into<String>) -> Value {
  json!({
    "content": [{ "type": "text", "text": message.into() }],
    "isError": true
  })
}

fn dispatch_request(
  engine: &mut TextEngine,
  id: Value,
  method: &str,
  params: &Value,
) -> JsonRpcResponse {
  match method {
    "initialize" => {
      let proto = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_PROTOCOL_VERSION);
      ok_resp(
        id,
        json!({
          "protocolVersion": proto,
          "capabilities": { "tools": { "listChanged": false } },
          "serverInfo": {
            "name": SERVER_NAME,
            "version": SERVER_VERSION
          }
        }),
      )
    }
    "ping" => ok_resp(id, json!({})),
    "tools/list" => ok_resp(id, json!({ "tools": tool_definitions() })),
    "tools/call" => {
      let Some(name) = params.get("name").and_then(Value::as_str) else {
        return err_resp(id, -32602, "missing tool `name`");
      };
      let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
      let result = handle_tool_call(engine, name, &args);
      ok_resp(id, result)
    }
    other => err_resp(id, -32601, format!("Method not found: {other}")),
  }
}

fn tool_definitions() -> Value {
  let theme_ids: Vec<&'static str> = ThemePreset::ALL.iter().map(|p| p.id()).collect();
  let backdrop_ids: Vec<&'static str> = BackdropPreset::ALL.iter().map(|p| p.id()).collect();
  Value::Array(vec![
    json!({
      "name": "codecard_schema",
      "description": "Returns the CodeCard IR v1.0 JSON Schema (with permanent 0.1 compatibility) plus available presets, themes, backdrops, focus modes, and diagnostic codes.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "include_schema": {
            "type": "boolean",
            "description": "Include full JSON Schema object (default true)."
          }
        }
      }
    }),
    json!({
      "name": "codecard_init",
      "description": "Generates a valid, 0-lint starter CodeCard IR document (`single`, `split`, `diff`, `sequence`, algorithm presets `algorithm-trace`, `algorithm-binary-search`, `algorithm-dp-knapsack`, `algorithm-monotonic-stack`, `algorithm-binary-heap`, `algorithm-dijkstra`, or creative presets `prompt-compare`, `log-triage`, `social-carousel`, `multi-tab-flow`) in YAML or JSON.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "kind": { "type": "string", "enum": ["single", "split", "diff", "sequence", "algorithm-trace", "algorithm-binary-search", "algorithm-dp-knapsack", "algorithm-monotonic-stack", "algorithm-binary-heap", "algorithm-dijkstra", "prompt-compare", "log-triage", "social-carousel", "multi-tab-flow"] },
          "slug": { "type": "string" },
          "preset": { "type": "string", "enum": ["auto", "ppt-16x9", "ppt-half", "video-16x9", "video-9x16", "social-3x4", "square", "a4-print"] },
          "theme": { "type": "string", "enum": theme_ids },
          "backdrop": { "type": "string", "enum": backdrop_ids, "description": "Optional built-in pure-vector gradient wallpaper preset." },
          "font_family": { "type": "string", "description": "Optional custom monospace code font family (e.g. `Monaco`, `Monaco Nerd Font`, `Fira Code`)." },
          "format": { "type": "string", "enum": ["yaml", "json"] },
          "out_path": { "type": "string", "description": "Optional local path to write the starter file." }
        },
        "required": ["kind"]
      }
    }),
    json!({
      "name": "codecard_validate",
      "description": "Validates a CodeCard IR document (inline `source` or local `path`) against all 24 strict deterministic gates (including pre-parse DUPLICATE_KEY/hygiene, AMBIGUOUS_ANCHOR, PLACEHOLDER_CONTENT, DEAD_FIELD, REDUNDANT_STEP, optional `--verify-render` pure-SVG invariant audit, optional `--source-root` ground-truth SOURCE_MISMATCH check, optional `.srt`/TTS timeline binding, `--explain`, and lossless `--fix`).",
      "inputSchema": {
        "type": "object",
        "properties": {
          "source": { "type": "string", "description": "Inline YAML or JSON IR text." },
          "path": { "type": "string", "description": "Local file path to read IR from (preferred for large files)." },
          "verify_render": { "type": "boolean", "description": "Render all steps and transition midpoints to SVG and verify zero NaN/Infinity, zero <foreignObject>, unique DOM ids, and valid viewBox." },
          "source_root": { "type": "string", "description": "Repository root directory to verify card code & line_start against real source files (SOURCE_MISMATCH)." },
          "explain": { "type": "string", "description": "Explain a diagnostic code (e.g. `AMBIGUOUS_ANCHOR`) or `all` without validating a file." },
          "srt_path": { "type": "string", "description": "Optional `.srt` subtitle path to bind and validate against `sequence` steps." },
          "tts_json_path": { "type": "string", "description": "Optional TTS/ASR word or segment timestamp JSON path." },
          "fix": { "type": "boolean", "description": "Apply safe lossless fixes (stray Markdown fences, YAML tabs, unquoted version, dead cover fields, orphan overrides, overflow wrapping, annotation collisions)." },
          "strict": { "type": "boolean", "description": "Treat warnings as failure." },
          "write": { "type": "boolean", "description": "Write fixed IR back to `path` when `fix: true`." }
        }
      }
    }),
    json!({
      "name": "codecard_render",
      "description": "Validates and renders a CodeCard IR document (`source` or local `path`) to SVG, high-DPI PNG, pure-vector PDF, 16:9 PPTX, or a zero-CDN offline interactive HTML algorithm player (`html-player`). Set `include_png_preview: true` to receive a multimodal PNG image for visual self-inspection.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "source": { "type": "string" },
          "path": { "type": "string" },
          "formats": {
            "type": "array",
            "items": { "type": "string", "enum": ["svg", "png", "pdf", "pptx", "html-player"] },
            "description": "Output formats to produce (default [\"svg\", \"png\"])."
          },
          "out_dir": { "type": "string", "description": "Directory to write output files into." },
          "out_path": { "type": "string", "description": "Exact output file path when rendering a single format." },
          "scale": { "type": "number", "description": "PNG/PPTX raster scale factor (default 2.0)." },
          "step": { "type": "integer", "description": "0-based sequence step index (default 0)." },
          "all_steps": { "type": "boolean", "description": "For `sequence` cards with `pdf`, export all steps into one unified multi-page pure-vector PDF." },
          "embed": { "type": "boolean", "description": "Compact borderless mode for `html-player` blog / Slidev / docs `<iframe>` embeds." },
          "theme": { "type": "string", "enum": theme_ids, "description": "Optional theme preset override without modifying the IR source." },
          "backdrop": { "type": "string", "enum": backdrop_ids, "description": "Optional built-in pure-vector gradient backdrop override." },
          "font_family": { "type": "string", "description": "Optional custom code font family override (e.g. `Monaco`)." },
          "include_svg": { "type": "boolean", "description": "Return SVG text inline when true." },
          "include_html": { "type": "boolean", "description": "Return standalone `html-player` HTML inline when true." },
          "include_png_preview": { "type": "boolean", "description": "Attach rendered PNG as an MCP multimodal image block for visual QA." }
        }
      }
    }),
    json!({
      "name": "codecard_format",
      "description": "Canonicalizes a CodeCard IR document to YAML or JSON, optionally prunes orphan overrides, and optionally upgrades legacy `0.1` documents to canonical `1.0` (`upgrade_ir: true`).",
      "inputSchema": {
        "type": "object",
        "properties": {
          "source": { "type": "string" },
          "path": { "type": "string" },
          "to": { "type": "string", "enum": ["yaml", "json"] },
          "prune_overrides": { "type": "boolean" },
          "upgrade_ir": { "type": "boolean", "description": "Explicitly upgrade `version: \"0.1\"` to `\"1.0\"` (defaults to preserving original version)." },
          "write": { "type": "boolean" }
        }
      }
    }),
    json!({
      "name": "codecard_pptx",
      "description": "Scans an existing `.pptx` template for `{{code:<slug>}}`, `{{diagram:<slug>}}`, `{{asset:<slug>}}`, `descr=\"codecard:<slug>\"`, or `descr=\"specdraw:<slug>\"` placeholders, exports multi-card 16:9 PPTX decks, or injects rendered 300 DPI CodeCard + SpecDraw + PNG assets in-place.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "action": { "type": "string", "enum": ["scan", "export", "inject"] },
          "template_path": { "type": "string", "description": "Existing .pptx template path (for `scan` / `inject`)." },
          "card_paths": {
            "type": "array",
            "items": { "type": "string" },
            "description": "Local .codecard.yaml/.json file paths (for `export` / `inject`)."
          },
          "specdraw_paths": {
            "type": "array",
            "items": { "type": "string" },
            "description": "Optional `.specdraw.yaml`/`.json` paths (`<path>` or `<slug>=<path>`) rendered via local `specdraw` CLI (for `inject`)."
          },
          "specdraw_theme": {
            "type": "string",
            "description": "SpecDraw theme preset (`light`, `dark`, `doc`, `blueprint`, `academic`, `sketch`; default `light`)."
          },
          "assets": {
            "type": "array",
            "items": { "type": "string" },
            "description": "Optional pre-rendered PNG assets (`<slug>=<path.png>` or `<path.png>`) for `{{diagram:...}}` / `{{asset:...}}` slots (for `inject`)."
          },
          "out_path": { "type": "string", "description": "Output .pptx file path (for `export` / `inject`)." },
          "scale": { "type": "number", "description": "Render scale (default 3.0 for 300 DPI)." }
        },
        "required": ["action"]
      }
    }),
    json!({
      "name": "codecard_video",
      "description": "Renders a `sequence` CodeCard IR (`path` or `source`) into transparent alpha animations (`prores-alpha`, `webm-alpha`, `mp4`, `gif`, or zero-ffmpeg pure-Rust `svg-anim`, `apng`, `png-seq`) with optional SRT/TTS sync, or composites a transparent animation onto a base video (`action: \"composite\"`).",
      "inputSchema": {
        "type": "object",
        "properties": {
          "action": { "type": "string", "enum": ["render", "composite"], "description": "Action to perform (default `render`)." },
          "source": { "type": "string", "description": "Inline YAML or JSON IR text (for `render`)." },
          "path": { "type": "string", "description": "Local .codecard.yaml/.json file path (for `render`)." },
          "format": { "type": "string", "enum": ["prores-alpha", "webm-alpha", "mp4", "gif", "svg-anim", "apng", "png-seq"], "description": "Target format (default `webm-alpha`; `svg-anim`/`apng`/`png-seq` require zero ffmpeg)." },
          "out_path": { "type": "string", "description": "Output file path (or output directory for `png-seq`)." },
          "fps": { "type": "integer", "description": "Optional FPS override (default from `card.fps`, typically 30)." },
          "scale": { "type": "number", "description": "Scale multiplier (default 1.0)." },
          "srt_path": { "type": "string", "description": "Optional `.srt` subtitle file to align `sequence` steps." },
          "tts_json_path": { "type": "string", "description": "Optional TTS/ASR word or segment timestamp JSON." },
          "write_timeline": { "type": "boolean", "description": "When true with `path` and `srt_path`/`tts_json_path`, write synced `at`/`duration_ms` timings back to `path`." },
          "sfx": { "type": "string", "enum": ["none", "subtle", "mechanical"], "description": "Optional pure-Rust procedural royalty-free SFX track aligned to typewriter keystrokes and step switches." },
          "burn_subtitles": { "type": "boolean", "description": "When true with `srt_path`/`tts_json_path` or `step.narration`, burn pure-vector high-contrast subtitles into the bottom safe zone." },
          "emit_srt_path": { "type": "string", "description": "Optional output `.srt` path synthesized from `step.narration` or bound cues." },
          "emit_tts_manifest_path": { "type": "string", "description": "Optional output TTS manifest JSON path synthesized from `step.narration`." },
          "tts_cmd": { "type": "string", "description": "Optional external TTS command run per narration cue (`{text}`, `{out}`, `{step_id}`, `{index}`) and muxed via ffmpeg." },
          "theme": { "type": "string", "enum": theme_ids, "description": "Optional theme preset override." },
          "backdrop": { "type": "string", "enum": backdrop_ids, "description": "Optional built-in gradient backdrop override." },
          "strict": { "type": "boolean", "description": "Fail render if any lint warning exists." },
          "include_keyframe_preview": { "type": "boolean", "description": "Attach a mid-transition multimodal PNG preview frame for visual QA." },
          "preview_ms": { "type": "integer", "description": "Optional timestamp (ms) for keyframe preview (defaults to first transition midpoint)." },
          "base_path": { "type": "string", "description": "Base background video (`.mp4`), static image (`.png`/`.jpg`), or `.specdraw.yaml` diagram path (for `composite`)." },
          "overlay_path": { "type": "string", "description": "Transparent overlay `.mov` / `.webm` (or `.mp4`) path (for `composite`)." },
          "layout": { "type": "string", "enum": ["overlay", "pip", "split-h", "split-v"], "description": "Composite layout mode (default `overlay`; use `split-h`/`split-v`/`pip` for SpecDraw + CodeCard presentations)." },
          "audio_path": { "type": "string", "description": "Optional external narration/music audio file (`.mp3`/`.wav`/`.m4a`) to mux/mix (for `composite`)." },
          "specdraw_theme": { "type": "string", "description": "SpecDraw theme when `base_path` is a `.specdraw.yaml` diagram (default `dark`)." },
          "bg": { "type": "string", "description": "Optional `#RRGGBB` matte fill color for split-screen / static-image compositing." },
          "position": { "type": "string", "enum": ["center", "top-left", "top-right", "bottom-left", "bottom-right"] },
          "x": { "type": "string", "description": "Optional FFmpeg X expression." },
          "y": { "type": "string", "description": "Optional FFmpeg Y expression." },
          "start": { "type": "number", "description": "Optional start delay in seconds (for `composite`)." }
        },
        "required": ["out_path"]
      }
    }),
    json!({
      "name": "codecard_from_file",
      "description": "Deterministically extracts a real source file line slice (`single`), Git diff (`diff`), single-file Git commit history (`sequence`), or multi-file Git PR / commit storyboard (`multi_file: true`, Cover + IDE multi-file tabs + focused diffs) directly into CodeCard IR v1.0.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "file": { "type": "string", "description": "Local source file path (or Git repository directory when `multi_file: true`)." },
          "lines": { "type": "string", "description": "Optional 1-based inclusive line slice (e.g. `18..=28`)." },
          "git": { "type": "string", "description": "Optional Git ref/range (`HEAD~1..HEAD`, `STAGED`, `WORKTREE`)." },
          "sequence": { "type": "boolean", "description": "When true with `git`, emit a multi-step `sequence` across commits touching `file`." },
          "multi_file": { "type": "boolean", "description": "When true, synthesize a cross-file Git PR / commit storyboard (Cover + IDE multi-file tabs + focused diff hunks)." },
          "max_steps": { "type": "integer", "description": "Max commits or files for `sequence` / `multi_file` extraction (default 6)." },
          "focus": { "type": "array", "items": { "type": "string" }, "description": "Optional substrings to highlight as focus items." },
          "preset": { "type": "string", "description": "Optional canvas preset (`ppt-16x9`, `video-16x9`, `a4-print`, ...)." },
          "theme": { "type": "string", "enum": theme_ids, "description": "Optional theme preset (`tokyo-night`, `dracula`, `nord`, `academic-print`, ...)." },
          "backdrop": { "type": "string", "enum": backdrop_ids, "description": "Optional built-in pure-vector gradient backdrop preset." },
          "font_family": { "type": "string", "description": "Optional custom code font family (e.g. `Monaco`)." },
          "format": { "type": "string", "enum": ["yaml", "json"], "description": "Output IR format (default `yaml`)." },
          "out_path": { "type": "string", "description": "Optional output file path to write the extracted IR." }
        },
        "required": ["file"]
      }
    }),
    json!({
      "name": "codecard_pdf",
      "description": "Inspects an existing PDF's page dimensions (`action: \"info\"`) or losslessly overlays a CodeCard IR document as a 0-raster pure-vector Form XObject onto a target page whitespace box (`action: \"overlay\"`).",
      "inputSchema": {
        "type": "object",
        "properties": {
          "action": { "type": "string", "enum": ["info", "overlay"], "description": "Operation to perform." },
          "base_pdf": { "type": "string", "description": "Existing `.pdf` file path." },
          "path": { "type": "string", "description": "Local `.codecard.yaml` / `.json` file path (for `overlay`)." },
          "source": { "type": "string", "description": "Inline YAML/JSON IR source (alternative to `path` for `overlay`)." },
          "page": { "type": "integer", "description": "1-based target page number (default 1)." },
          "x": { "type": "number", "description": "Left offset in PDF points (`1 pt = 1/72 in`)." },
          "y": { "type": "number", "description": "Vertical offset in PDF points (from top edge by default; see `origin`)." },
          "width": { "type": "number", "description": "Target whitespace box width in PDF points." },
          "height": { "type": "number", "description": "Optional target whitespace box height in PDF points (defaults to card aspect ratio)." },
          "origin": { "type": "string", "enum": ["top-left", "bottom-left"], "description": "Coordinate origin (default `top-left`)." },
          "step": { "type": "integer", "description": "0-based step index when overlaying a `sequence` card (default 0)." },
          "theme": { "type": "string", "enum": theme_ids, "description": "Optional theme preset override." },
          "backdrop": { "type": "string", "enum": backdrop_ids, "description": "Optional built-in gradient backdrop override." },
          "out_path": { "type": "string", "description": "Output `.pdf` file path (required for `overlay`)." }
        },
        "required": ["action", "base_pdf"]
      }
    }),
    json!({
      "name": "codecard_md",
      "description": "Scans Markdown / MDX / Slidev / Marp files or directories for fenced ```codecard blocks, incrementally renders SVG/PNG/Animated-SVG/APNG/HTML-Player assets (with optional light/dark `dual_theme` `<picture>` output) in `mode: \"write\"`, or runs a zero-write CI freshness gate in `mode: \"check\"`.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "paths": {
            "type": "array",
            "items": { "type": "string" },
            "description": "One or more `.md`/`.mdx` files or directories to scan recursively."
          },
          "mode": { "type": "string", "enum": ["write", "check"], "description": "Whether to render & update Markdown links (`write`) or verify freshness (`check`)." },
          "assets_dir": { "type": "string", "description": "Relative asset output directory next to each Markdown file (default `codecards`)." },
          "format": { "type": "string", "enum": ["svg", "png", "svg-anim", "apng", "html-player"], "description": "Default asset format (default `svg`)." },
          "dual_theme": { "type": "boolean", "description": "Render `.light` + `.dark` asset pairs and emit `<picture>` with `prefers-color-scheme: dark`." },
          "light_theme": { "type": "string", "enum": theme_ids, "description": "Light theme preset for `dual_theme` (default `github-light`)." },
          "dark_theme": { "type": "string", "enum": theme_ids, "description": "Dark theme preset for `dual_theme` (default `tokyo-night`)." },
          "scale": { "type": "number", "description": "PNG/APNG scale factor (default 2.0)." },
          "assets_only": { "type": "boolean", "description": "Export assets without inserting or modifying Markdown image/embed links." },
          "strict": { "type": "boolean", "description": "Fail when any block emits lint warnings." },
          "theme": { "type": "string", "enum": theme_ids, "description": "Optional theme preset override." }
        },
        "required": ["paths", "mode"]
      }
    }),
    json!({
      "name": "codecard_trace",
      "description": "Compiles a real execution trace (`trace.jsonl`, via `action: \"import\"`), records an unmodified Python (`.py`), JavaScript/TypeScript (`.js`/`.mjs`/`.cjs`/`.ts`/`.mts`), or Go/Rust/C++ stdio DAP (`dap_cmd`) script via zero-instrumentation hooks (`action: \"record\"`), or returns the `trace.jsonl` schema and Python/JS/Rust emitter snippets (`action: \"schema\"`).",
      "inputSchema": {
        "type": "object",
        "properties": {
          "action": { "type": "string", "enum": ["import", "record", "schema"], "description": "Action to perform (default `import`)." },
          "path": { "type": "string", "description": "Local path to a `trace.jsonl` file (`import`)." },
          "trace_jsonl": { "type": "string", "description": "Inline `trace.jsonl` text (`import`)." },
          "script_path": { "type": "string", "description": "Local source file path (`.py`, `.js`/`.ts`, or Go/Rust/C++ source with `dap_cmd`) to trace unmodified (`record`)." },
          "runtime": { "type": "string", "enum": ["auto", "python", "node", "dap"], "description": "Optional recorder runtime override (`record`; defaults to `auto` from `dap_cmd` or file extension)." },
          "python_bin": { "type": "string", "description": "Optional Python executable path (`record`)." },
          "node_bin": { "type": "string", "description": "Optional Node.js executable path (`record`)." },
          "dap_cmd": { "type": "string", "description": "Optional standard stdio DAP adapter command line (e.g. `lldb-dap`, `dlv dap`, `python3 -m debugpy.adapter`) for `record`." },
          "dap_program": { "type": "string", "description": "Optional executable/program path for DAP `launch.program` (defaults to `script_path`)." },
          "dap_launch_json": { "type": "string", "description": "Optional JSON object merged into DAP `launch` arguments." },
          "fn_name": { "type": "string", "description": "Function name in `script_path` to invoke and trace (`record`)." },
          "args_json": { "type": "string", "description": "JSON array/object arguments passed to `fn_name` (`record`)." },
          "watch": { "type": "array", "items": { "type": "string" }, "description": "Scalar local variable names to emit as Value Lenses (`record`)." },
          "visual": { "type": "array", "items": { "type": "string" }, "description": "Visual widget bindings like `array:nums(lo,mid,hi)` or `tree:heap(i,p)` (`record`)." },
          "source_path": { "type": "string", "description": "Optional local source code file (auto-infers filename & language)." },
          "source_code": { "type": "string", "description": "Optional inline source code string." },
          "lines": { "type": "string", "description": "Optional 1-based line slice on `source_path` (e.g. `1..=25` or `5:22`)." },
          "slug": { "type": "string" },
          "title": { "type": "string" },
          "preset": { "type": "string", "enum": ["auto", "ppt-16x9", "ppt-half", "video-16x9", "video-9x16", "social-3x4", "square", "a4-print"] },
          "theme": { "type": "string", "enum": theme_ids },
          "backdrop": { "type": "string", "enum": backdrop_ids },
          "font_family": { "type": "string" },
          "max_steps": { "type": "integer", "minimum": 2 },
          "dedup": { "type": "boolean" },
          "with_cover": { "type": "boolean" },
          "step_duration_ms": { "type": "integer", "minimum": 600 },
          "format": { "type": "string", "enum": ["yaml", "json"] },
          "out_path": { "type": "string", "description": "Optional local path to write the compiled IR file." }
        }
      }
    }),
  ])
}

fn handle_tool_call(engine: &mut TextEngine, name: &str, args: &Value) -> Value {
  match name {
    "codecard_schema" => tool_schema(args),
    "codecard_init" => tool_init(args),
    "codecard_from_file" => tool_from_file(args),
    "codecard_validate" => tool_validate(engine, args),
    "codecard_render" => tool_render(engine, args),
    "codecard_format" => tool_format(args),
    "codecard_pptx" => tool_pptx(engine, args),
    "codecard_pdf" => tool_pdf(engine, args),
    "codecard_md" => tool_md(engine, args),
    "codecard_video" => tool_video(engine, args),
    "codecard_trace" => tool_trace(engine, args),
    other => tool_err(format!("Unknown tool '{other}'")),
  }
}

fn load_source(args: &Value) -> Result<(String, Option<PathBuf>), String> {
  if let Some(path_str) = args.get("path").and_then(Value::as_str) {
    let path = PathBuf::from(path_str);
    let content =
      fs::read_to_string(&path).map_err(|e| format!("failed to read '{}': {e}", path.display()))?;
    return Ok((content, Some(path)));
  }
  if let Some(src) = args.get("source").and_then(Value::as_str) {
    return Ok((src.to_string(), None));
  }
  Err("provide either `path` (recommended) or inline `source`".to_string())
}

fn tool_schema(args: &Value) -> Value {
  let include_schema = args
    .get("include_schema")
    .and_then(Value::as_bool)
    .unwrap_or(true);
  let schema_val = if include_schema {
    serde_json::to_value(Document::json_schema()).ok()
  } else {
    None
  };
  let theme_ids: Vec<&'static str> = ThemePreset::ALL.iter().map(|p| p.id()).collect();
  let backdrop_ids: Vec<&'static str> = BackdropPreset::ALL.iter().map(|p| p.id()).collect();
  let starter_ids: Vec<&'static str> = StarterKind::ALL.iter().map(|k| k.as_str()).collect();
  tool_ok(json!({
    "ir_version": IR_VERSION,
    "presets": ["auto", "ppt-16x9", "ppt-half", "video-16x9", "video-9x16", "social-3x4", "square", "a4-print"],
    "themes": theme_ids,
    "backdrops": backdrop_ids,
    "focus_modes": ["spotlight", "band", "box", "popout"],
    "card_kinds": ["single", "split", "diff", "sequence"],
    "visual_widgets": ["array", "matrix", "stack", "queue", "map", "list"],
    "starter_templates": starter_ids,
    "schema": schema_val
  }))
}

fn tool_init(args: &Value) -> Value {
  let kind = match args.get("kind").and_then(Value::as_str).unwrap_or("single") {
    "single" => StarterKind::Single,
    "split" => StarterKind::Split,
    "diff" => StarterKind::Diff,
    "sequence" => StarterKind::Sequence,
    "algorithm-trace" => StarterKind::AlgorithmTrace,
    "algorithm-binary-search" => StarterKind::AlgorithmBinarySearch,
    "algorithm-dp-knapsack" => StarterKind::AlgorithmDpKnapsack,
    "algorithm-monotonic-stack" => StarterKind::AlgorithmMonotonicStack,
    "algorithm-binary-heap" => StarterKind::AlgorithmBinaryHeap,
    "algorithm-dijkstra" => StarterKind::AlgorithmDijkstra,
    "prompt-compare" => StarterKind::PromptCompare,
    "log-triage" => StarterKind::LogTriage,
    "social-carousel" => StarterKind::SocialCarousel,
    "multi-tab-flow" => StarterKind::MultiTabFlow,
    other => {
      return tool_err(format!(
        "invalid kind '{other}'; expected single|split|diff|sequence|algorithm-trace|algorithm-binary-search|algorithm-dp-knapsack|algorithm-monotonic-stack|algorithm-binary-heap|algorithm-dijkstra|prompt-compare|log-triage|social-carousel|multi-tab-flow"
      ));
    }
  };
  let slug = args
    .get("slug")
    .and_then(Value::as_str)
    .unwrap_or("code-card");
  let preset = args
    .get("preset")
    .and_then(Value::as_str)
    .and_then(parse_canvas_preset);
  let theme_arg = args.get("theme").and_then(Value::as_str);
  let theme_policy = match crate::ThemePolicy::resolve(theme_arg) {
    Ok(p) => p,
    Err(e) => return tool_err(e),
  };
  let backdrop = match args.get("backdrop").and_then(Value::as_str) {
    Some(raw) => match BackdropPreset::parse(raw) {
      Some(bp) => Some(Backdrop::Preset(bp)),
      None => return tool_err(format!("unknown backdrop preset '{raw}'")),
    },
    None => None,
  };
  let font_family = args.get("font_family").and_then(Value::as_str);
  let fmt = match args.get("format").and_then(Value::as_str).unwrap_or("yaml") {
    "json" => IrFormat::Json,
    _ => IrFormat::Yaml,
  };

  let mut doc =
    crate::templates::starter_document(kind, slug, preset, theme_policy.default_for_generator());
  if let Some(font) = font_family.map(str::trim).filter(|s| !s.is_empty()) {
    doc.theme.font_family = Some(font.to_owned());
  }
  if let Some(bd) = backdrop {
    doc.canvas.backdrop = Some(bd);
  }
  let content = match fmt {
    IrFormat::Yaml => doc.to_yaml().map_err(|e| e.to_string()),
    IrFormat::Json => doc.to_json_pretty().map_err(|e| e.to_string()),
  };
  let content = match content {
    Ok(c) => c,
    Err(e) => return tool_err(e),
  };

  if let Some(out_path) = args.get("out_path").and_then(Value::as_str) {
    if let Err(e) = write_file_creating_parents(&PathBuf::from(out_path), content.as_bytes()) {
      return tool_err(e);
    }
    return tool_ok(json!({ "ok": true, "written": out_path, "source": content }));
  }

  tool_ok(json!({ "ok": true, "source": content }))
}

fn tool_from_file(args: &Value) -> Value {
  let Some(file_str) = args.get("file").and_then(Value::as_str) else {
    return tool_err("missing required argument `file`");
  };
  let focus: Vec<String> = args
    .get("focus")
    .and_then(Value::as_array)
    .map(|arr| {
      arr
        .iter()
        .filter_map(Value::as_str)
        .map(ToOwned::to_owned)
        .collect()
    })
    .unwrap_or_default();
  let theme_policy = match crate::ThemePolicy::resolve(args.get("theme").and_then(Value::as_str)) {
    Ok(p) => p,
    Err(e) => return tool_err(e),
  };
  let backdrop = match args.get("backdrop").and_then(Value::as_str) {
    Some(raw) => match BackdropPreset::parse(raw) {
      Some(bp) => Some(Backdrop::Preset(bp)),
      None => return tool_err(format!("unknown backdrop preset '{raw}'")),
    },
    None => None,
  };
  let opts = ExtractOptions {
    file: PathBuf::from(file_str),
    lines: args
      .get("lines")
      .and_then(Value::as_str)
      .map(ToOwned::to_owned),
    git: args
      .get("git")
      .and_then(Value::as_str)
      .map(ToOwned::to_owned),
    sequence: args
      .get("sequence")
      .and_then(Value::as_bool)
      .unwrap_or(false),
    multi_file: args
      .get("multi_file")
      .and_then(Value::as_bool)
      .unwrap_or(false),
    max_steps: args
      .get("max_steps")
      .and_then(Value::as_u64)
      .map_or(6, |n| (n as usize).clamp(1, 20)),
    focus,
    focus_mode: codecard_core::ir::FocusMode::Spotlight,
    lang: args
      .get("lang")
      .and_then(Value::as_str)
      .map(ToOwned::to_owned),
    slug: args
      .get("slug")
      .and_then(Value::as_str)
      .map(ToOwned::to_owned),
    title: args
      .get("title")
      .and_then(Value::as_str)
      .map(ToOwned::to_owned),
    preset: args
      .get("preset")
      .and_then(Value::as_str)
      .and_then(parse_canvas_preset),
    theme: theme_policy.default_for_generator(),
    font_family: args
      .get("font_family")
      .and_then(Value::as_str)
      .map(ToOwned::to_owned),
    dedent: true,
  };
  let mut doc = match extract_document(&opts) {
    Ok(d) => d,
    Err(e) => return tool_err(e),
  };
  if let Some(bd) = backdrop {
    doc.canvas.backdrop = Some(bd);
  }
  let fmt = match args.get("format").and_then(Value::as_str).unwrap_or("yaml") {
    "json" => IrFormat::Json,
    _ => IrFormat::Yaml,
  };
  let serialized = match fmt {
    IrFormat::Yaml => doc.to_yaml(),
    IrFormat::Json => doc.to_json_pretty(),
  };
  let content = match serialized {
    Ok(c) => c,
    Err(e) => return tool_err(e.to_string()),
  };
  if let Some(out_path) = args.get("out_path").and_then(Value::as_str) {
    if let Err(e) = write_file_creating_parents(&PathBuf::from(out_path), content.as_bytes()) {
      return tool_err(e);
    }
    return tool_ok(json!({
      "ok": true,
      "kind": doc.card.kind_str(),
      "slug": doc.meta.slug,
      "written": out_path,
      "source": content
    }));
  }
  tool_ok(json!({
    "ok": true,
    "kind": doc.card.kind_str(),
    "slug": doc.meta.slug,
    "source": content
  }))
}

fn tool_validate(engine: &mut TextEngine, args: &Value) -> Value {
  if let Some(explain_code) = args.get("explain").and_then(Value::as_str) {
    if explain_code.trim().eq_ignore_ascii_case("all") {
      let all = codecard_core::diagnostics::all_diagnostic_codes();
      return tool_ok(json!({ "ok": true, "count": all.len(), "codes": all }));
    }
    return match codecard_core::diagnostics::explain_diagnostic_code(explain_code) {
      Some(info) => tool_ok(json!({ "ok": true, "diagnostic": info })),
      None => tool_err(format!("unknown diagnostic code '{explain_code}'")),
    };
  }

  let (source, path) = match load_source(args) {
    Ok(v) => v,
    Err(e) => return tool_err(e),
  };
  let do_fix = args.get("fix").and_then(Value::as_bool).unwrap_or(false);
  let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(false);
  let write = args.get("write").and_then(Value::as_bool).unwrap_or(false);
  let verify_render = args
    .get("verify_render")
    .and_then(Value::as_bool)
    .unwrap_or(false);
  let source_root = args
    .get("source_root")
    .and_then(Value::as_str)
    .map(PathBuf::from);
  let srt_path = args
    .get("srt_path")
    .and_then(Value::as_str)
    .map(PathBuf::from);
  let tts_json_path = args
    .get("tts_json_path")
    .and_then(Value::as_str)
    .map(PathBuf::from);

  let (working_source, hygiene_actions) = if do_fix {
    codecard_core::lint::fix_source_hygiene(&source)
  } else {
    (source.clone(), Vec::new())
  };

  let prescan_warnings: Vec<_> = codecard_core::ir::prescan_ir_source(&working_source)
    .into_iter()
    .filter(|d| d.severity == codecard_core::diagnostics::DiagnosticSeverity::Warning)
    .collect();

  let mut doc = match Document::parse_with_diagnostics(&working_source) {
    Ok(d) => d,
    Err(report) => return tool_ok(serde_json::to_value(&report).unwrap_or_else(|_| json!({}))),
  };

  let merge_external =
    |base: ValidationReport, doc: &Document, include_prescan: bool| -> ValidationReport {
      let mut diags = Vec::new();
      if include_prescan {
        diags.extend(prescan_warnings.clone());
      }
      diags.extend(base.diagnostics);
      if srt_path.is_some() || tts_json_path.is_some() {
        match load_and_bind_external_timeline(doc, srt_path.as_deref(), tts_json_path.as_deref()) {
          Ok(sched) => diags.extend(sched.diagnostics),
          Err(err_diag) => diags.push(err_diag),
        }
      }
      if let Some(ref root) = source_root {
        diags.extend(crate::validate::verify_document_against_source_root(
          doc, root,
        ));
      }
      ValidationReport::from_diagnostics(diags)
    };

  if do_fix {
    let mut fixed = fix_document(&mut doc, engine);
    let mut all_actions = hygiene_actions;
    all_actions.extend(fixed.actions);
    if verify_render
      && !fixed
        .report
        .diagnostics
        .iter()
        .any(|d| d.severity == codecard_core::diagnostics::DiagnosticSeverity::Error)
    {
      let mut diags = fixed.report.diagnostics;
      diags.extend(codecard_core::lint::verify_document_render(&doc, engine));
      fixed.report = ValidationReport::from_diagnostics(diags);
    }
    let report = merge_external(fixed.report, &doc, false);
    let serialized = match detect_ir_format(&working_source) {
      IrFormat::Json => doc.to_json_pretty(),
      IrFormat::Yaml => doc.to_yaml(),
    };
    let fixed_source = match serialized {
      Ok(s) => s,
      Err(e) => return tool_err(e.to_string()),
    };
    if write
      && let Some(ref p) = path
      && let Err(e) = fs::write(p, &fixed_source)
    {
      return tool_err(format!("failed to write '{}': {e}", p.display()));
    }
    let ok = if strict {
      report.is_strict_ok()
    } else {
      report.ok
    };
    return tool_ok(json!({
      "ok": ok,
      "actions": all_actions,
      "report": report,
      "fixed_source": fixed_source
    }));
  }

  let base = codecard_core::lint::validate_document_with_options(&doc, engine, verify_render);
  let report = merge_external(base, &doc, true);
  let ok = if strict {
    report.is_strict_ok()
  } else {
    report.ok
  };
  let repair_hints: Vec<String> = report
    .diagnostics
    .iter()
    .filter_map(|d| d.suggestion.clone())
    .collect();
  tool_ok(json!({
    "ok": ok,
    "error_count": report.error_count,
    "warning_count": report.warning_count,
    "summary": report.summary,
    "diagnostics": report.diagnostics,
    "repair_hints": repair_hints
  }))
}

fn tool_render(engine: &mut TextEngine, args: &Value) -> Value {
  let started = Instant::now();
  let (source, _path) = match load_source(args) {
    Ok(v) => v,
    Err(e) => return tool_err(e),
  };
  let mut doc = match Document::parse_with_diagnostics(&source) {
    Ok(d) => d,
    Err(report) => {
      return tool_ok(json!({
        "ok": false,
        "report": report
      }));
    }
  };
  let theme_policy = match crate::ThemePolicy::resolve(args.get("theme").and_then(Value::as_str)) {
    Ok(p) => p,
    Err(e) => return tool_err(e),
  };
  theme_policy.apply(&mut doc, &source);
  if let Some(bd_str) = args.get("backdrop").and_then(Value::as_str) {
    match BackdropPreset::parse(bd_str) {
      Some(bp) => doc.canvas.backdrop = Some(Backdrop::Preset(bp)),
      None => return tool_err(format!("unknown backdrop preset '{bd_str}'")),
    }
  }
  if let Some(font) = args
    .get("font_family")
    .and_then(Value::as_str)
    .map(str::trim)
    .filter(|s| !s.is_empty())
  {
    doc.theme.font_family = Some(font.to_owned());
  }
  let report = validate_document(&doc, engine);
  if !report.ok {
    return tool_ok(json!({
      "ok": false,
      "report": report
    }));
  }

  let formats: Vec<String> = args
    .get("formats")
    .and_then(Value::as_array)
    .map(|arr| {
      arr
        .iter()
        .filter_map(Value::as_str)
        .map(|s| s.to_ascii_lowercase())
        .collect()
    })
    .filter(|v: &Vec<String>| !v.is_empty())
    .unwrap_or_else(|| vec!["svg".to_string(), "png".to_string()]);

  let scale = args
    .get("scale")
    .and_then(Value::as_f64)
    .map_or(2.0f32, |v| (v as f32).clamp(0.25, 6.0));
  let step = args
    .get("step")
    .and_then(Value::as_u64)
    .map_or(0usize, |v| v as usize);
  let all_steps = args
    .get("all_steps")
    .and_then(Value::as_bool)
    .unwrap_or(false);
  let embed_html = args.get("embed").and_then(Value::as_bool).unwrap_or(false);
  let out_dir = args
    .get("out_dir")
    .and_then(Value::as_str)
    .map(PathBuf::from);
  let out_path = args
    .get("out_path")
    .and_then(Value::as_str)
    .map(PathBuf::from);
  let include_svg = args
    .get("include_svg")
    .and_then(Value::as_bool)
    .unwrap_or(false);
  let include_html = args
    .get("include_html")
    .and_then(Value::as_bool)
    .unwrap_or(false);
  let include_png_preview = args
    .get("include_png_preview")
    .and_then(Value::as_bool)
    .unwrap_or(false);

  let mut written_files: Vec<String> = Vec::new();
  let mut inline_svg: Option<String> = None;
  let mut inline_html: Option<String> = None;
  let mut preview_png: Option<Vec<u8>> = None;

  for fmt in &formats {
    let ext = match fmt.as_str() {
      "html-player" | "html" => "html",
      other => other,
    };
    let target_file = resolve_output_file(
      out_path.as_ref(),
      out_dir.as_ref(),
      &doc.meta.slug,
      ext,
      formats.len() == 1,
    );
    match fmt.as_str() {
      "svg" => {
        let svg = match render_document_step_svg(&doc, step, engine, SvgTarget::Web) {
          Ok(s) => s,
          Err(e) => return tool_err(e.to_string()),
        };
        if let Some(path) = target_file {
          if let Err(e) = write_file_creating_parents(&path, svg.as_bytes()) {
            return tool_err(e);
          }
          written_files.push(path.display().to_string());
        }
        if include_svg {
          inline_svg = Some(svg);
        }
      }
      "png" => {
        let png = match render_document_step_png(&doc, step, engine, scale) {
          Ok(p) => p,
          Err(e) => return tool_err(e.to_string()),
        };
        if let Some(path) = target_file {
          if let Err(e) = write_file_creating_parents(&path, &png) {
            return tool_err(e);
          }
          written_files.push(path.display().to_string());
        }
        if include_png_preview {
          preview_png = Some(png);
        }
      }
      "pdf" => {
        let pdf_res = if all_steps && matches!(doc.card, Card::Sequence(_)) {
          render_document_all_steps_pdf(&doc, engine)
        } else {
          render_document_step_pdf(&doc, step, engine)
        };
        let pdf = match pdf_res {
          Ok(p) => p,
          Err(e) => return tool_err(e.to_string()),
        };
        if let Some(path) = target_file {
          if let Err(e) = write_file_creating_parents(&path, &pdf) {
            return tool_err(e);
          }
          written_files.push(path.display().to_string());
        }
      }
      "pptx" => {
        let pptx = match export_document_pptx(&doc, engine, scale.max(2.0)) {
          Ok(p) => p,
          Err(e) => return tool_err(e.to_string()),
        };
        if let Some(path) = target_file {
          if let Err(e) = write_file_creating_parents(&path, &pptx) {
            return tool_err(e);
          }
          written_files.push(path.display().to_string());
        }
      }
      "html-player" | "html" => {
        let opts = HtmlPlayerOptions {
          embed: embed_html,
          initial_step: step,
          autoplay: false,
        };
        let html = match export_document_html_player(&doc, engine, &opts) {
          Ok(h) => h,
          Err(e) => return tool_err(e.to_string()),
        };
        if let Some(path) = target_file {
          if let Err(e) = write_file_creating_parents(&path, html.as_bytes()) {
            return tool_err(e);
          }
          written_files.push(path.display().to_string());
        }
        if include_html {
          inline_html = Some(html);
        }
      }
      other => return tool_err(format!("unsupported format '{other}'")),
    }
  }

  if include_png_preview && preview_png.is_none() {
    match render_document_step_png(&doc, step, engine, scale.min(2.0)) {
      Ok(p) => preview_png = Some(p),
      Err(e) => return tool_err(e.to_string()),
    }
  }

  let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
  let summary_json = json!({
    "ok": true,
    "slug": doc.meta.slug,
    "formats": formats,
    "written_files": written_files,
    "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
    "report": report,
    "svg": inline_svg,
    "html": inline_html
  });

  let mut content = vec![json!({
    "type": "text",
    "text": serde_json::to_string_pretty(&summary_json).unwrap_or_else(|_| summary_json.to_string())
  })];
  if let Some(png_bytes) = preview_png {
    let encoded = base64::engine::general_purpose::STANDARD.encode(png_bytes);
    content.push(json!({
      "type": "image",
      "data": encoded,
      "mimeType": "image/png"
    }));
  }

  json!({
    "content": content,
    "isError": false
  })
}

fn tool_format(args: &Value) -> Value {
  let (source, path) = match load_source(args) {
    Ok(v) => v,
    Err(e) => return tool_err(e),
  };
  let mut doc = match Document::parse_with_diagnostics(&source) {
    Ok(d) => d,
    Err(report) => return tool_ok(serde_json::to_value(&report).unwrap_or_else(|_| json!({}))),
  };
  let prune = args
    .get("prune_overrides")
    .and_then(Value::as_bool)
    .unwrap_or(false);
  let removed = if prune {
    doc.prune_orphan_overrides()
  } else {
    Vec::new()
  };
  if args
    .get("upgrade_ir")
    .and_then(Value::as_bool)
    .unwrap_or(false)
  {
    doc.version = IR_VERSION.to_string();
  }

  let target_fmt = match args.get("to").and_then(Value::as_str) {
    Some("json") => IrFormat::Json,
    Some("yaml") => IrFormat::Yaml,
    _ => detect_ir_format(&source),
  };
  let formatted = match target_fmt {
    IrFormat::Json => doc.to_json_pretty(),
    IrFormat::Yaml => doc.to_yaml(),
  };
  let formatted = match formatted {
    Ok(s) => s,
    Err(e) => return tool_err(e.to_string()),
  };

  if args.get("write").and_then(Value::as_bool).unwrap_or(false)
    && let Some(ref p) = path
    && let Err(e) = fs::write(p, &formatted)
  {
    return tool_err(format!("failed to write '{}': {e}", p.display()));
  }

  tool_ok(json!({
    "ok": true,
    "removed_overrides": removed,
    "source": formatted
  }))
}

fn tool_pptx(engine: &mut TextEngine, args: &Value) -> Value {
  let action = args.get("action").and_then(Value::as_str).unwrap_or("scan");
  let scale = args
    .get("scale")
    .and_then(Value::as_f64)
    .map_or(3.0f32, |v| (v as f32).clamp(1.0, 6.0));

  match action {
    "scan" => {
      let Some(tpl) = args.get("template_path").and_then(Value::as_str) else {
        return tool_err("`template_path` is required for `scan`");
      };
      let bytes = match fs::read(tpl) {
        Ok(b) => b,
        Err(e) => return tool_err(format!("failed to read '{tpl}': {e}")),
      };
      match scan_pptx_placeholders(&bytes) {
        Ok(slots) => {
          tool_ok(json!({ "ok": true, "placeholder_count": slots.len(), "placeholders": slots }))
        }
        Err(e) => tool_err(e.to_string()),
      }
    }
    "export" => {
      let Some(out_path) = args.get("out_path").and_then(Value::as_str) else {
        return tool_err("`out_path` is required for `export`");
      };
      let paths: Vec<String> = args
        .get("card_paths")
        .and_then(Value::as_array)
        .map(|a| {
          a.iter()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect()
        })
        .unwrap_or_default();
      if paths.is_empty() {
        return tool_err("`card_paths` must contain at least one IR file path");
      }

      let mut slides = Vec::new();
      for p in &paths {
        let raw = match fs::read_to_string(p) {
          Ok(s) => s,
          Err(e) => return tool_err(format!("failed to read '{p}': {e}")),
        };
        let doc = match Document::parse(&raw) {
          Ok(d) => d,
          Err(e) => return tool_err(format!("invalid IR '{p}': {e}")),
        };
        match render_document_slides(&doc, engine, scale) {
          Ok(doc_slides) => slides.extend(doc_slides),
          Err(e) => return tool_err(e.to_string()),
        }
      }
      let pptx_bytes = match export_pptx_slides(&slides) {
        Ok(b) => b,
        Err(e) => return tool_err(e.to_string()),
      };
      if let Err(e) = write_file_creating_parents(&PathBuf::from(out_path), &pptx_bytes) {
        return tool_err(e);
      }
      tool_ok(json!({
        "ok": true,
        "out_path": out_path,
        "slide_count": slides.len(),
        "bytes": pptx_bytes.len()
      }))
    }
    "inject" => {
      let Some(tpl) = args.get("template_path").and_then(Value::as_str) else {
        return tool_err("`template_path` is required for `inject`");
      };
      let Some(out_path) = args.get("out_path").and_then(Value::as_str) else {
        return tool_err("`out_path` is required for `inject`");
      };
      let tpl_bytes = match fs::read(tpl) {
        Ok(b) => b,
        Err(e) => return tool_err(format!("failed to read '{tpl}': {e}")),
      };
      let card_paths: Vec<PathBuf> = args
        .get("card_paths")
        .and_then(Value::as_array)
        .map(|a| {
          a.iter()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .collect()
        })
        .unwrap_or_default();
      let specdraw_paths: Vec<String> = args
        .get("specdraw_paths")
        .and_then(Value::as_array)
        .map(|a| {
          a.iter()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect()
        })
        .unwrap_or_default();
      let assets: Vec<String> = args
        .get("assets")
        .and_then(Value::as_array)
        .map(|a| {
          a.iter()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect()
        })
        .unwrap_or_default();
      let specdraw_theme = args
        .get("specdraw_theme")
        .and_then(Value::as_str)
        .unwrap_or("light");
      if card_paths.is_empty() && specdraw_paths.is_empty() && assets.is_empty() {
        return tool_err(
          "provide at least one entry in `card_paths`, `specdraw_paths`, or `assets`",
        );
      }
      let (cards, specdraw_version) = match crate::load_pptx_inject_payloads(
        &card_paths,
        &specdraw_paths,
        specdraw_theme,
        &assets,
        scale,
        crate::ThemePolicy::default(),
        engine,
      ) {
        Ok(v) => v,
        Err(e) => return tool_err(e),
      };

      match inject_pptx_placeholders(&tpl_bytes, &cards) {
        Ok(res) => {
          if let Err(e) = write_file_creating_parents(&PathBuf::from(out_path), &res.pptx_bytes) {
            return tool_err(e);
          }
          tool_ok(json!({
            "ok": true,
            "out_path": out_path,
            "specdraw": specdraw_version,
            "injected": res.injected,
            "unmatched_placeholders": res.unmatched_placeholders,
            "unused_cards": res.unused_cards
          }))
        }
        Err(e) => tool_err(e.to_string()),
      }
    }
    other => tool_err(format!(
      "unknown pptx action '{other}'; expected scan|export|inject"
    )),
  }
}

fn tool_video(engine: &mut TextEngine, args: &Value) -> Value {
  let action = args
    .get("action")
    .and_then(Value::as_str)
    .unwrap_or("render");
  let Some(out_path_str) = args.get("out_path").and_then(Value::as_str) else {
    return tool_err("`out_path` is required for `codecard_video`");
  };
  let out_path = PathBuf::from(out_path_str);

  match action {
    "render" => {
      let (source, source_path) = match load_source(args) {
        Ok(v) => v,
        Err(e) => return tool_err(e),
      };
      let fmt_str = args
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or("webm-alpha");
      let Some(format) = VideoFormat::parse_name(fmt_str) else {
        return tool_err(format!(
          "unsupported video format '{fmt_str}'; expected prores-alpha|webm-alpha|mp4|gif|svg-anim|apng|png-seq"
        ));
      };
      let sfx_str = args.get("sfx").and_then(Value::as_str).unwrap_or("none");
      let Some(sfx) = codecard_core::animate::SfxPreset::parse_name(sfx_str) else {
        return tool_err(format!(
          "unsupported sfx preset '{sfx_str}'; expected none|subtle|mechanical"
        ));
      };
      let burn_subtitles = args
        .get("burn_subtitles")
        .and_then(Value::as_bool)
        .unwrap_or(false);
      let fps = args
        .get("fps")
        .and_then(Value::as_u64)
        .map(|v| v.clamp(1, 120) as u16);
      let scale = args
        .get("scale")
        .and_then(Value::as_f64)
        .map_or(1.0f32, |v| (v as f32).clamp(0.25, 4.0));
      let srt_path = args
        .get("srt_path")
        .and_then(Value::as_str)
        .map(PathBuf::from);
      let tts_json_path = args
        .get("tts_json_path")
        .and_then(Value::as_str)
        .map(PathBuf::from);
      let write_timeline = args
        .get("write_timeline")
        .and_then(Value::as_bool)
        .unwrap_or(false);
      let write_timeline_path = if write_timeline {
        source_path.as_deref()
      } else {
        None
      };
      let theme_policy =
        match crate::ThemePolicy::resolve(args.get("theme").and_then(Value::as_str)) {
          Ok(p) => p,
          Err(e) => return tool_err(e),
        };
      let backdrop = match args.get("backdrop").and_then(Value::as_str) {
        Some(raw) => match BackdropPreset::parse(raw) {
          Some(bp) => Some(Backdrop::Preset(bp)),
          None => return tool_err(format!("unknown backdrop preset '{raw}'")),
        },
        None => None,
      };
      let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(false);
      let include_preview = args
        .get("include_keyframe_preview")
        .and_then(Value::as_bool)
        .unwrap_or(false);
      let preview_ms_arg = args.get("preview_ms").and_then(Value::as_u64);

      let emit_srt_path = args
        .get("emit_srt_path")
        .and_then(Value::as_str)
        .map(PathBuf::from);
      let emit_tts_manifest_path = args
        .get("emit_tts_manifest_path")
        .and_then(Value::as_str)
        .map(PathBuf::from);
      let tts_cmd = args.get("tts_cmd").and_then(Value::as_str);

      let summary = match render_video_source_with_narration(
        &source,
        format,
        &out_path,
        fps,
        scale,
        srt_path.as_deref(),
        tts_json_path.as_deref(),
        write_timeline_path,
        sfx,
        burn_subtitles,
        NarrationRenderOptions {
          emit_srt: emit_srt_path.as_deref(),
          emit_tts_manifest: emit_tts_manifest_path.as_deref(),
          tts_cmd,
        },
        DEFAULT_FRAME_BATCH_SIZE,
        strict,
        theme_policy,
        backdrop.clone(),
        engine,
      ) {
        Ok(val) => val,
        Err(e) => return tool_err(e),
      };

      let mut content = vec![json!({
        "type": "text",
        "text": serde_json::to_string_pretty(&summary).unwrap_or_else(|_| summary.to_string())
      })];

      if include_preview
        && let Ok(png_bytes) = render_video_preview_png(
          &source,
          srt_path.as_deref(),
          tts_json_path.as_deref(),
          burn_subtitles,
          preview_ms_arg,
          theme_policy,
          backdrop,
          engine,
        )
      {
        let encoded = base64::engine::general_purpose::STANDARD.encode(png_bytes);
        content.push(json!({
          "type": "image",
          "data": encoded,
          "mimeType": "image/png"
        }));
      }

      json!({
        "content": content,
        "isError": false
      })
    }
    "composite" => {
      let Some(base) = args.get("base_path").and_then(Value::as_str) else {
        return tool_err("`base_path` is required for `action: \"composite\"`");
      };
      let Some(overlay) = args.get("overlay_path").and_then(Value::as_str) else {
        return tool_err("`overlay_path` is required for `action: \"composite\"`");
      };
      let layout = args
        .get("layout")
        .and_then(Value::as_str)
        .and_then(CompositeLayout::parse_name)
        .unwrap_or_default();
      let audio_path = args
        .get("audio_path")
        .and_then(Value::as_str)
        .map(PathBuf::from);
      let specdraw_theme = args
        .get("specdraw_theme")
        .and_then(Value::as_str)
        .unwrap_or("dark");
      let bg = args.get("bg").and_then(Value::as_str);
      let position = args
        .get("position")
        .and_then(Value::as_str)
        .and_then(OverlayPosition::parse_name)
        .unwrap_or_default();
      let x = args.get("x").and_then(Value::as_str);
      let y = args.get("y").and_then(Value::as_str);
      let scale = args
        .get("scale")
        .and_then(Value::as_f64)
        .map_or(1.0f32, |v| v as f32);
      let start = args
        .get("start")
        .and_then(Value::as_f64)
        .map_or(0.0f32, |v| v as f32);

      match composite_overlay(
        Path::new(base),
        Path::new(overlay),
        &out_path,
        layout,
        audio_path.as_deref(),
        specdraw_theme,
        bg,
        position,
        x,
        y,
        scale,
        start,
      ) {
        Ok(val) => tool_ok(val),
        Err(e) => tool_err(e),
      }
    }
    other => tool_err(format!(
      "unknown video action '{other}'; expected render|composite"
    )),
  }
}

fn tool_pdf(engine: &mut TextEngine, args: &Value) -> Value {
  let Some(action) = args.get("action").and_then(Value::as_str) else {
    return tool_err("`action` is required (`info` or `overlay`)");
  };
  let Some(base_pdf_str) = args.get("base_pdf").and_then(Value::as_str) else {
    return tool_err("`base_pdf` is required");
  };
  let base_bytes = match fs::read(base_pdf_str) {
    Ok(b) => b,
    Err(e) => return tool_err(format!("failed to read '{base_pdf_str}': {e}")),
  };

  match action {
    "info" => match inspect_pdf_pages(&base_bytes) {
      Ok(pages) => tool_ok(json!({
        "ok": true,
        "base_pdf": base_pdf_str,
        "page_count": pages.len(),
        "pages": pages,
      })),
      Err(e) => tool_err(e.to_string()),
    },
    "overlay" => {
      let (source, _path) = match load_source(args) {
        Ok(v) => v,
        Err(e) => return tool_err(e),
      };
      let Some(out_path_str) = args.get("out_path").and_then(Value::as_str) else {
        return tool_err("`out_path` is required for `action: \"overlay\"`");
      };
      let Some(x) = args.get("x").and_then(Value::as_f64) else {
        return tool_err("`x` (pt) is required for `action: \"overlay\"`");
      };
      let Some(y) = args.get("y").and_then(Value::as_f64) else {
        return tool_err("`y` (pt) is required for `action: \"overlay\"`");
      };
      let Some(width) = args.get("width").and_then(Value::as_f64) else {
        return tool_err("`width` (pt) is required for `action: \"overlay\"`");
      };
      let height = args.get("height").and_then(Value::as_f64).map(|v| v as f32);
      let page = args
        .get("page")
        .and_then(Value::as_u64)
        .map_or(1u32, |v| v as u32);
      let step = args
        .get("step")
        .and_then(Value::as_u64)
        .map_or(0usize, |v| v as usize);
      let origin = match args
        .get("origin")
        .and_then(Value::as_str)
        .unwrap_or("top-left")
      {
        "top-left" => PdfCoordOrigin::TopLeft,
        "bottom-left" => PdfCoordOrigin::BottomLeft,
        other => {
          return tool_err(format!(
            "invalid origin '{other}'; expected top-left|bottom-left"
          ));
        }
      };

      let mut doc = match Document::parse_with_diagnostics(&source) {
        Ok(d) => d,
        Err(report) => return tool_ok(json!({ "ok": false, "report": report })),
      };
      let theme_policy =
        match crate::ThemePolicy::resolve(args.get("theme").and_then(Value::as_str)) {
          Ok(p) => p,
          Err(e) => return tool_err(e),
        };
      theme_policy.apply(&mut doc, &source);
      if let Some(bd_str) = args.get("backdrop").and_then(Value::as_str) {
        match BackdropPreset::parse(bd_str) {
          Some(bp) => doc.canvas.backdrop = Some(Backdrop::Preset(bp)),
          None => return tool_err(format!("unknown backdrop preset '{bd_str}'")),
        }
      }
      let report = validate_document(&doc, engine);
      if !report.ok {
        return tool_ok(json!({ "ok": false, "report": report }));
      }

      let placement = PdfOverlayPlacement {
        page,
        x_pt: x as f32,
        y_pt: y as f32,
        width_pt: width as f32,
        height_pt: height,
        origin,
      };
      let (out_pdf, summary) =
        match overlay_document_on_pdf(&base_bytes, &doc, step, engine, &placement) {
          Ok(v) => v,
          Err(e) => return tool_err(e.to_string()),
        };
      let out_path = PathBuf::from(out_path_str);
      if let Err(e) = write_file_creating_parents(&out_path, &out_pdf) {
        return tool_err(e);
      }
      tool_ok(json!({
        "ok": true,
        "output": out_path_str,
        "bytes": out_pdf.len(),
        "placement": summary,
      }))
    }
    other => tool_err(format!(
      "unknown pdf action '{other}'; expected info|overlay"
    )),
  }
}

fn tool_md(engine: &mut TextEngine, args: &Value) -> Value {
  let Some(paths_arr) = args.get("paths").and_then(Value::as_array) else {
    return tool_err("`paths` array is required for `codecard_md`");
  };
  let paths: Vec<PathBuf> = paths_arr
    .iter()
    .filter_map(Value::as_str)
    .map(PathBuf::from)
    .collect();
  if paths.is_empty() {
    return tool_err("`paths` must contain at least one Markdown file or directory");
  }
  let mode = args.get("mode").and_then(Value::as_str).unwrap_or("write");
  let (write, check) = match mode {
    "write" => (true, false),
    "check" => (false, true),
    other => return tool_err(format!("invalid mode '{other}'; expected write|check")),
  };
  let format =
    match MdAssetFormat::parse_str(args.get("format").and_then(Value::as_str).unwrap_or("svg")) {
      Some(f) => f,
      None => {
        return tool_err("invalid format; expected svg|png|svg-anim|apng|html-player");
      }
    };
  let theme_policy = match crate::ThemePolicy::resolve(args.get("theme").and_then(Value::as_str)) {
    Ok(p) => p,
    Err(e) => return tool_err(e),
  };
  let md_args = MdArgs {
    paths,
    write,
    check,
    assets_dir: args
      .get("assets_dir")
      .and_then(Value::as_str)
      .unwrap_or("codecards")
      .to_owned(),
    format,
    dual_theme: args
      .get("dual_theme")
      .and_then(Value::as_bool)
      .unwrap_or(false),
    light_theme: args
      .get("light_theme")
      .and_then(Value::as_str)
      .unwrap_or("github-light")
      .to_owned(),
    dark_theme: args
      .get("dark_theme")
      .and_then(Value::as_str)
      .unwrap_or("tokyo-night")
      .to_owned(),
    scale: args
      .get("scale")
      .and_then(Value::as_f64)
      .map_or(2.0f32, |v| (v as f32).clamp(0.25, 6.0)),
    assets_only: args
      .get("assets_only")
      .and_then(Value::as_bool)
      .unwrap_or(false),
    strict: args.get("strict").and_then(Value::as_bool).unwrap_or(false),
    json: true,
  };

  match run_md(md_args, theme_policy, engine) {
    Ok(Some(json_str)) => match serde_json::from_str::<Value>(&json_str) {
      Ok(val) => tool_ok(val),
      Err(_) => tool_ok(json!({ "ok": true, "output": json_str })),
    },
    Ok(None) => tool_ok(json!({ "ok": true })),
    Err(err_msg) => match serde_json::from_str::<Value>(&err_msg) {
      Ok(val) => tool_ok(val),
      Err(_) => tool_err(err_msg),
    },
  }
}

#[allow(clippy::too_many_arguments)]
fn render_video_preview_png(
  source: &str,
  srt_path: Option<&Path>,
  tts_json_path: Option<&Path>,
  burn_subtitles: bool,
  preview_ms: Option<u64>,
  theme_policy: crate::ThemePolicy,
  backdrop: Option<Backdrop>,
  engine: &mut TextEngine,
) -> Result<Vec<u8>, String> {
  let mut doc = Document::parse(source).map_err(|e| e.to_string())?;
  theme_policy.apply(&mut doc, source);
  if let Some(bd) = backdrop {
    doc.canvas.backdrop = Some(bd);
  }
  let mut sb =
    build_storyboard(&doc, engine, TextRenderMode::UsvgExact).map_err(|e| e.to_string())?;
  let mut prepared_subs = Vec::new();
  if srt_path.is_some() || tts_json_path.is_some() {
    let cues = crate::load_external_cues(srt_path, tts_json_path).map_err(|d| d.message)?;
    let sched =
      codecard_core::animate::bind_cues_to_document(&doc, &cues).map_err(|e| e.to_string())?;
    apply_schedule_to_storyboard(&mut sb, &sched).map_err(|e| e.to_string())?;
    if burn_subtitles {
      prepared_subs = codecard_core::animate::prepare_subtitles(
        &cues,
        sb.canvas_width,
        sb.canvas_height,
        TextRenderMode::UsvgExact,
        engine,
      );
    }
  }
  let target_ms = preview_ms.unwrap_or_else(|| {
    sb.steps
      .iter()
      .find(|s| s.transition_ms > 0)
      .map_or(0, |s| s.start_ms + u64::from(s.transition_ms) / 2)
  });
  let compiled = CompiledStoryboard::compile(sb).with_subtitles(prepared_subs);
  let svg = compiled.render_svg_at(target_ms, TextRenderMode::UsvgExact, SvgTarget::Raster);
  let pix = render_svg_to_pixmap_with_fontdb(&svg, engine.usvg_fontdb(), 0.75)
    .map_err(|e| e.to_string())?;
  pix.encode_png().map_err(|e| e.to_string())
}

fn tool_trace(engine: &mut TextEngine, args: &Value) -> Value {
  let action = args
    .get("action")
    .and_then(Value::as_str)
    .unwrap_or("import");

  if action == "schema" {
    return tool_ok(codecard_core::trace::trace_schema_spec());
  }
  if action != "import" && action != "record" {
    return tool_err(format!(
      "unknown action '{action}' for `codecard_trace` (expected `import`, `record`, or `schema`)"
    ));
  }

  let trace_raw = if action == "record" {
    let Some(script_str) = args.get("script_path").and_then(Value::as_str) else {
      return tool_err("`script_path` is required for `codecard_trace` with `action: \"record\"`");
    };
    let watch: Vec<String> = args
      .get("watch")
      .and_then(Value::as_array)
      .map(|a| {
        a.iter()
          .filter_map(Value::as_str)
          .map(ToOwned::to_owned)
          .collect()
      })
      .unwrap_or_default();
    let visuals: Vec<String> = args
      .get("visual")
      .and_then(Value::as_array)
      .map(|a| {
        a.iter()
          .filter_map(Value::as_str)
          .map(ToOwned::to_owned)
          .collect()
      })
      .unwrap_or_default();
    let runtime = match args.get("runtime").and_then(Value::as_str) {
      Some(raw) => match crate::trace::TraceRuntimeArg::parse_str(raw) {
        Ok(r) => r,
        Err(e) => return tool_err(e),
      },
      None => crate::trace::TraceRuntimeArg::Auto,
    };
    let rec_opts = crate::trace::ScriptRecordOptions {
      script: PathBuf::from(script_str),
      runtime,
      fn_name: args
        .get("fn_name")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned),
      args: args
        .get("args_json")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned),
      watch,
      visuals,
      python_bin: args
        .get("python_bin")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned),
      node_bin: args
        .get("node_bin")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned),
      dap_cmd: args
        .get("dap_cmd")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned),
      dap_program: args
        .get("dap_program")
        .and_then(Value::as_str)
        .map(PathBuf::from),
      dap_launch_json: args
        .get("dap_launch_json")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned),
      title: args
        .get("title")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned),
    };
    match crate::trace::record_script_trace(&rec_opts) {
      Ok(raw) => raw,
      Err(e) => return tool_err(e),
    }
  } else if let Some(path_str) = args.get("path").and_then(Value::as_str) {
    match fs::read_to_string(path_str) {
      Ok(s) => s,
      Err(e) => return tool_err(format!("failed to read trace '{path_str}': {e}")),
    }
  } else if let Some(inline) = args.get("trace_jsonl").and_then(Value::as_str) {
    inline.to_string()
  } else {
    return tool_err("provide either `path` or inline `trace_jsonl` for `codecard_trace`");
  };

  let (source_code, source_filename, language, line_start) =
    if let Some(src_str) = args.get("source_path").and_then(Value::as_str) {
      match load_source_slice(
        Path::new(src_str),
        args.get("lines").and_then(Value::as_str),
      ) {
        Ok((code, name, lang, start)) => {
          (Some(code), Some(name), Some(lang.to_string()), Some(start))
        }
        Err(e) => return tool_err(e),
      }
    } else if let Some(inline_code) = args.get("source_code").and_then(Value::as_str) {
      (Some(inline_code.to_string()), None, None, None)
    } else {
      (None, None, None, None)
    };

  let preset = match args.get("preset").and_then(Value::as_str) {
    Some(raw) => match parse_canvas_preset(raw) {
      Some(p) => Some(p),
      None => return tool_err(format!("unknown canvas preset '{raw}'")),
    },
    None => None,
  };
  let theme = match args.get("theme").and_then(Value::as_str) {
    Some(raw) => match parse_theme_preset(raw) {
      Some(t) => Some(t),
      None => return tool_err(format!("unknown theme preset '{raw}'")),
    },
    None => None,
  };
  let backdrop = match args.get("backdrop").and_then(Value::as_str) {
    Some(raw) => match BackdropPreset::parse(raw) {
      Some(b) => Some(Backdrop::Preset(b)),
      None => return tool_err(format!("unknown backdrop preset '{raw}'")),
    },
    None => None,
  };

  let opts = codecard_core::trace::TraceCompileOptions {
    source_code,
    source_filename,
    language,
    line_start,
    slug: args
      .get("slug")
      .and_then(Value::as_str)
      .map(ToOwned::to_owned),
    title: args
      .get("title")
      .and_then(Value::as_str)
      .map(ToOwned::to_owned),
    subtitle: None,
    preset,
    theme,
    backdrop,
    font_family: args
      .get("font_family")
      .and_then(Value::as_str)
      .map(ToOwned::to_owned),
    max_steps: args
      .get("max_steps")
      .and_then(Value::as_u64)
      .map(|v| v as usize)
      .or_else(|| (action == "record").then_some(8)),
    dedup: args
      .get("dedup")
      .and_then(Value::as_bool)
      .unwrap_or(action == "record"),
    with_cover: args
      .get("with_cover")
      .and_then(Value::as_bool)
      .unwrap_or(false),
    step_duration_ms: args
      .get("step_duration_ms")
      .and_then(Value::as_u64)
      .and_then(|v| u32::try_from(v).ok()),
  };

  let compiled = match codecard_core::trace::compile_trace_jsonl(&trace_raw, &opts) {
    Ok(res) => res,
    Err(err) => return tool_err(format!("trace compile failed: {err}")),
  };

  let report = validate_document(&compiled.document, engine);
  let format = match args.get("format").and_then(Value::as_str) {
    Some("json") => IrFormat::Json,
    _ => IrFormat::Yaml,
  };
  let serialized = match format {
    IrFormat::Yaml => match compiled.document.to_yaml() {
      Ok(s) => s,
      Err(e) => return tool_err(e.to_string()),
    },
    IrFormat::Json => match compiled.document.to_json_pretty() {
      Ok(s) => s,
      Err(e) => return tool_err(e.to_string()),
    },
  };

  let out_path_written = if let Some(out_str) = args.get("out_path").and_then(Value::as_str) {
    let p = PathBuf::from(out_str);
    if let Err(e) = write_file_creating_parents(&p, serialized.as_bytes()) {
      return tool_err(e);
    }
    Some(p.display().to_string())
  } else {
    None
  };

  tool_ok(json!({
    "ok": report.is_strict_ok(),
    "slug": compiled.document.meta.slug,
    "out_path": out_path_written,
    "stats": {
      "original_steps": compiled.original_steps,
      "deduped_steps": compiled.deduped_steps,
      "emitted_steps": compiled.emitted_steps,
      "auto_changed_cells": compiled.auto_changed_cells,
      "semantic_anchors": compiled.semantic_anchors,
    },
    "report": report,
    "source": serialized,
  }))
}

pub(crate) fn parse_canvas_preset(raw: &str) -> Option<CanvasPreset> {
  match raw.trim().to_ascii_lowercase().as_str() {
    "auto" => Some(CanvasPreset::Auto),
    "ppt-16x9" => Some(CanvasPreset::Ppt16x9),
    "ppt-half" => Some(CanvasPreset::PptHalf),
    "video-16x9" => Some(CanvasPreset::Video16x9),
    "video-9x16" => Some(CanvasPreset::Video9x16),
    "social-3x4" => Some(CanvasPreset::Social3x4),
    "square" => Some(CanvasPreset::Square),
    "a4-print" => Some(CanvasPreset::A4Print),
    _ => None,
  }
}

pub(crate) fn parse_theme_preset(raw: &str) -> Option<ThemePreset> {
  ThemePreset::parse(raw)
}

fn resolve_output_file(
  out_path: Option<&PathBuf>,
  out_dir: Option<&PathBuf>,
  slug: &str,
  ext: &str,
  single_format: bool,
) -> Option<PathBuf> {
  if single_format && let Some(p) = out_path {
    return Some(p.clone());
  }
  out_dir.map(|dir| dir.join(format!("{slug}.{ext}")))
}

pub(crate) fn write_file_creating_parents(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
  if let Some(parent) = path.parent()
    && !parent.as_os_str().is_empty()
  {
    fs::create_dir_all(parent)
      .map_err(|e| format!("failed to create directory '{}': {e}", parent.display()))?;
  }
  fs::write(path, bytes).map_err(|e| format!("failed to write '{}': {e}", path.display()))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::Cursor;

  #[test]
  fn mcp_initialize_list_validate_and_render_with_png_preview() {
    let init_req =
      r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#;
    let list_req = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;
    let starter_req = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"codecard_init","arguments":{"kind":"single","slug":"mcp-demo"}}}"#;

    let input = format!("{init_req}\n{list_req}\n{starter_req}\n");
    let mut output = Vec::new();
    serve_stdio(
      Cursor::new(input.as_bytes()),
      &mut output,
      TextEngine::with_default_fonts(),
    )
    .expect("serve stdio");

    let text = String::from_utf8(output).expect("utf8");
    let lines: Vec<Value> = text
      .lines()
      .map(|l| serde_json::from_str(l).expect("valid jsonrpc"))
      .collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "codecard");
    assert_eq!(
      lines[1]["result"]["tools"].as_array().expect("tools").len(),
      11
    );

    // Extract starter YAML and invoke codecard_render with include_png_preview: true!
    let starter_payload: Value = serde_json::from_str(
      lines[2]["result"]["content"][0]["text"]
        .as_str()
        .expect("starter text"),
    )
    .expect("starter json");
    let yaml_src = starter_payload["source"].as_str().expect("yaml");

    let render_req = json!({
      "jsonrpc": "2.0",
      "id": 4,
      "method": "tools/call",
      "params": {
        "name": "codecard_render",
        "arguments": {
          "source": yaml_src,
          "formats": ["svg"],
          "include_svg": true,
          "include_png_preview": true
        }
      }
    });
    let mut out2 = Vec::new();
    serve_stdio(
      Cursor::new(format!("{render_req}\n").into_bytes()),
      &mut out2,
      TextEngine::with_default_fonts(),
    )
    .expect("render stdio");
    let resp: Value = serde_json::from_slice(&out2).expect("parse render response");
    let content = resp["result"]["content"].as_array().expect("content array");
    assert_eq!(
      content.len(),
      2,
      "expected text summary + multimodal PNG image"
    );
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["mimeType"], "image/png");
    let png_b64 = content[1]["data"].as_str().expect("base64 data");
    let decoded = base64::engine::general_purpose::STANDARD
      .decode(png_b64)
      .expect("decode base64 png");
    assert!(decoded.starts_with(&[0x89, b'P', b'N', b'G']));

    // Verify `codecard_video` renders a PNG sequence and attaches a multimodal keyframe preview.
    let tmp_frames =
      std::env::temp_dir().join(format!("codecard-mcp-video-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp_frames);
    let seq_fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("tests/fixtures/video-auth-refactor.codecard.json");
    let video_req = json!({
      "jsonrpc": "2.0",
      "id": 5,
      "method": "tools/call",
      "params": {
        "name": "codecard_video",
        "arguments": {
          "action": "render",
          "path": seq_fixture.to_str().expect("str"),
          "format": "png-seq",
          "out_path": tmp_frames.to_str().expect("str"),
          "fps": 2,
          "scale": 0.25,
          "include_keyframe_preview": true
        }
      }
    });
    let mut out3 = Vec::new();
    serve_stdio(
      Cursor::new(format!("{video_req}\n").into_bytes()),
      &mut out3,
      TextEngine::with_default_fonts(),
    )
    .expect("video mcp stdio");
    let vresp: Value = serde_json::from_slice(&out3).expect("parse video mcp resp");
    let vcontent = vresp["result"]["content"]
      .as_array()
      .expect("video content array");
    assert_eq!(vcontent.len(), 2, "expected summary + keyframe PNG preview");
    assert_eq!(vcontent[1]["type"], "image");
    assert!(tmp_frames.join("00001.png").exists());
    let _ = fs::remove_dir_all(&tmp_frames);

    // Verify 11th MCP tool `codecard_trace` (schema + inline import -> strict valid IR).
    let trace_schema_req = json!({
      "jsonrpc": "2.0",
      "id": 6,
      "method": "tools/call",
      "params": {
        "name": "codecard_trace",
        "arguments": { "action": "schema" }
      }
    });
    let trace_import_req = json!({
      "jsonrpc": "2.0",
      "id": 7,
      "method": "tools/call",
      "params": {
        "name": "codecard_trace",
        "arguments": {
          "action": "import",
          "trace_jsonl": "{\"kind\":\"meta\",\"title\":\"MCP Trace\",\"language\":\"python\",\"code\":\"x = 1\\nx = 2\\n\"}\n{\"line\":1,\"vars\":{\"x\":1},\"visual\":[{\"kind\":\"array\",\"label\":\"a\",\"values\":[1,2]}]}\n{\"line\":2,\"vars\":{\"x\":2},\"visual\":[{\"kind\":\"array\",\"label\":\"a\",\"values\":[1,9]}]}\n",
          "dedup": true
        }
      }
    });
    let trace_input = format!("{trace_schema_req}\n{trace_import_req}\n");
    let mut trace_out = Vec::new();
    serve_stdio(
      Cursor::new(trace_input.as_bytes()),
      &mut trace_out,
      TextEngine::with_default_fonts(),
    )
    .expect("serve trace");
    let trace_lines: Vec<Value> = String::from_utf8(trace_out)
      .expect("utf8")
      .lines()
      .map(|l| serde_json::from_str(l).expect("json"))
      .collect();
    assert_eq!(trace_lines.len(), 2);
    assert_eq!(trace_lines[0]["result"]["isError"], false);
    let import_payload: Value = serde_json::from_str(
      trace_lines[1]["result"]["content"][0]["text"]
        .as_str()
        .expect("import text"),
    )
    .expect("import json");
    assert_eq!(import_payload["ok"], true);
    assert_eq!(import_payload["stats"]["auto_changed_cells"], 1);
  }

  #[test]
  fn mcp_pdf_overlay_and_md_pipeline_work_end_to_end() {
    let tmp = std::env::temp_dir().join(format!("codecard-mcp-pdf-md-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    // 1. Render a clean base single-page PDF via codecard_render, inspect via codecard_pdf(info),
    //    then overlay another card losslessly via codecard_pdf(overlay) with 0 raster XObjects.
    let ppt_fixture =
      Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ppt-tokio-mutex.codecard.yaml");
    let diff_fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("tests/fixtures/diff-auth-constant-time.codecard.yaml");
    let base_pdf = tmp.join("base.pdf");
    let overlaid_pdf = tmp.join("overlaid.pdf");

    let reqs = format!(
      "{}\n{}\n{}\n",
      json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "tools/call",
        "params": {
          "name": "codecard_render",
          "arguments": {
            "path": ppt_fixture.to_str().expect("str"),
            "formats": ["pdf"],
            "out_path": base_pdf.to_str().expect("str")
          }
        }
      }),
      json!({
        "jsonrpc": "2.0",
        "id": 11,
        "method": "tools/call",
        "params": {
          "name": "codecard_pdf",
          "arguments": {
            "action": "info",
            "base_pdf": base_pdf.to_str().expect("str")
          }
        }
      }),
      json!({
        "jsonrpc": "2.0",
        "id": 12,
        "method": "tools/call",
        "params": {
          "name": "codecard_pdf",
          "arguments": {
            "action": "overlay",
            "base_pdf": base_pdf.to_str().expect("str"),
            "path": diff_fixture.to_str().expect("str"),
            "page": 1,
            "x": 24.0,
            "y": 24.0,
            "width": 260.0,
            "out_path": overlaid_pdf.to_str().expect("str")
          }
        }
      })
    );
    let mut out = Vec::new();
    serve_stdio(
      Cursor::new(reqs.into_bytes()),
      &mut out,
      TextEngine::with_default_fonts(),
    )
    .expect("serve pdf mcp");
    let responses: Vec<Value> = String::from_utf8(out)
      .expect("utf8")
      .lines()
      .map(|l| serde_json::from_str(l).expect("jsonrpc"))
      .collect();
    assert_eq!(responses.len(), 3);
    let info_payload: Value = serde_json::from_str(
      responses[1]["result"]["content"][0]["text"]
        .as_str()
        .expect("info text"),
    )
    .expect("info json");
    assert_eq!(info_payload["ok"], true);
    assert_eq!(info_payload["page_count"], 1);

    let overlay_payload: Value = serde_json::from_str(
      responses[2]["result"]["content"][0]["text"]
        .as_str()
        .expect("overlay text"),
    )
    .expect("overlay json");
    assert_eq!(overlay_payload["ok"], true);
    let overlaid_bytes = fs::read(&overlaid_pdf).expect("read overlaid pdf");
    assert!(overlaid_bytes.starts_with(b"%PDF-"));
    assert!(
      !overlaid_bytes
        .windows(b"/Subtype /Image".len())
        .any(|w| w == b"/Subtype /Image"),
      "MCP PDF overlay must contain 0 raster images"
    );

    // 2. Run `codecard_md` in `write` mode, verify `check` passes, then mutate asset and verify `check` catches drift.
    let doc_path = tmp.join("guide.md");
    let md_src = r#"# Guide

```codecard
version: "0.1"
meta:
  slug: "mcp-md-demo"
  title: "MCP Markdown Card"
canvas:
  preset: "auto"
card:
  kind: "single"
  language: "rust"
  code: |
    fn add(a: i32, b: i32) -> i32 {
      a + b
    }
```
"#;
    fs::write(&doc_path, md_src).expect("write md");

    let md_reqs = format!(
      "{}\n{}\n",
      json!({
        "jsonrpc": "2.0",
        "id": 20,
        "method": "tools/call",
        "params": {
          "name": "codecard_md",
          "arguments": {
            "paths": [doc_path.to_str().expect("str")],
            "mode": "write",
            "strict": true
          }
        }
      }),
      json!({
        "jsonrpc": "2.0",
        "id": 21,
        "method": "tools/call",
        "params": {
          "name": "codecard_md",
          "arguments": {
            "paths": [doc_path.to_str().expect("str")],
            "mode": "check",
            "strict": true
          }
        }
      })
    );
    let mut md_out = Vec::new();
    serve_stdio(
      Cursor::new(md_reqs.into_bytes()),
      &mut md_out,
      TextEngine::with_default_fonts(),
    )
    .expect("serve md mcp");
    let md_resps: Vec<Value> = String::from_utf8(md_out)
      .expect("utf8")
      .lines()
      .map(|l| serde_json::from_str(l).expect("jsonrpc"))
      .collect();
    assert_eq!(md_resps.len(), 2);
    let write_json: Value = serde_json::from_str(
      md_resps[0]["result"]["content"][0]["text"]
        .as_str()
        .expect("write text"),
    )
    .expect("write json");
    assert_eq!(write_json["ok"], true);
    let check_json: Value = serde_json::from_str(
      md_resps[1]["result"]["content"][0]["text"]
        .as_str()
        .expect("check text"),
    )
    .expect("check json");
    assert_eq!(check_json["ok"], true);
    assert!(tmp.join("codecards/mcp-md-demo.svg").exists());

    // Tamper with generated SVG asset and verify `codecard_md(check)` reports ok=false.
    fs::write(tmp.join("codecards/mcp-md-demo.svg"), "<svg/>").expect("tamper svg");
    let stale_req = json!({
      "jsonrpc": "2.0",
      "id": 22,
      "method": "tools/call",
      "params": {
        "name": "codecard_md",
        "arguments": {
          "paths": [doc_path.to_str().expect("str")],
          "mode": "check",
          "strict": true
        }
      }
    });
    let mut stale_out = Vec::new();
    serve_stdio(
      Cursor::new(format!("{stale_req}\n").into_bytes()),
      &mut stale_out,
      TextEngine::with_default_fonts(),
    )
    .expect("serve stale md check");
    let stale_resp: Value = serde_json::from_slice(&stale_out).expect("stale jsonrpc");
    let stale_json: Value = serde_json::from_str(
      stale_resp["result"]["content"][0]["text"]
        .as_str()
        .expect("stale text"),
    )
    .expect("stale json");
    assert_eq!(stale_json["ok"], false);

    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn mcp_validate_supports_verify_render_source_root_explain_and_hygiene_fix() {
    let tmp = std::env::temp_dir().join(format!("codecard-mcp-val-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(tmp.join("src")).expect("mkdir");
    fs::write(
      tmp.join("src/demo.rs"),
      "pub fn answer() -> u32 {\n  42\n}\n",
    )
    .expect("write rs");

    let fenced_yaml = "```yaml\nversion: 0.1\nmeta:\n  slug: \"mcp-healed\"\n  title: \"MCP Healed\"\ncard:\n  kind: \"single\"\n  filename: \"src/demo.rs\"\n  language: \"rust\"\n  code: |\n    pub fn answer() -> u32 {\n      42\n    }\n```\n";
    let reqs = [
      json!({
        "jsonrpc": "2.0",
        "id": 31,
        "method": "tools/call",
        "params": {
          "name": "codecard_validate",
          "arguments": { "explain": "SOURCE_MISMATCH" }
        }
      }),
      json!({
        "jsonrpc": "2.0",
        "id": 32,
        "method": "tools/call",
        "params": {
          "name": "codecard_validate",
          "arguments": {
            "source": fenced_yaml,
            "fix": true,
            "strict": true,
            "verify_render": true,
            "source_root": tmp.to_str().expect("utf8")
          }
        }
      }),
    ];
    let payload: String = reqs.iter().map(|r| format!("{r}\n")).collect();
    let mut out = Vec::new();
    serve_stdio(
      Cursor::new(payload.into_bytes()),
      &mut out,
      TextEngine::with_default_fonts(),
    )
    .expect("serve mcp validate");
    let resps: Vec<Value> = String::from_utf8(out)
      .expect("utf8")
      .lines()
      .map(|l| serde_json::from_str(l).expect("jsonrpc"))
      .collect();
    assert_eq!(resps.len(), 2);

    let exp_json: Value = serde_json::from_str(
      resps[0]["result"]["content"][0]["text"]
        .as_str()
        .expect("t"),
    )
    .expect("exp json");
    assert_eq!(exp_json["ok"], true);
    assert_eq!(exp_json["diagnostic"]["code"], "SOURCE_MISMATCH");

    let fix_json: Value = serde_json::from_str(
      resps[1]["result"]["content"][0]["text"]
        .as_str()
        .expect("t"),
    )
    .expect("fix json");
    assert_eq!(fix_json["ok"], true, "MCP fix failed: {fix_json}");
    assert!(
      fix_json["actions"].as_array().is_some_and(|a| a.len() >= 2),
      "expected fence + version fix actions: {fix_json}"
    );

    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn mcp_trace_record_auto_routes_typescript_script_to_node_inspector() {
    if std::process::Command::new("node")
      .arg("--version")
      .output()
      .is_err_and(|_| true)
    {
      return;
    }
    let tmp = std::env::temp_dir().join(format!("codecard-mcp-tsrec-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");
    let ts_file = tmp.join("mono_stack.ts");
    fs::write(
      &ts_file,
      "export function nextGreater(nums: number[]): number[] {\n  const st: number[] = [];\n  const ans: number[] = nums.map(() => -1);\n  for (let i = 0; i < nums.length; i++) {\n    while (st.length > 0 && nums[st[st.length - 1]] < nums[i]) {\n      ans[st.pop()!] = nums[i];\n    }\n    st.push(i);\n  }\n  return ans;\n}\n",
    )
    .expect("write ts");

    let req = json!({
      "jsonrpc": "2.0",
      "id": 41,
      "method": "tools/call",
      "params": {
        "name": "codecard_trace",
        "arguments": {
          "action": "record",
          "script_path": ts_file.to_str().expect("utf8"),
          "fn_name": "nextGreater",
          "args_json": "[[2, 1, 5, 3]]",
          "watch": ["i"],
          "visual": ["array:nums(i)", "stack:st"],
          "preset": "video-16x9",
          "max_steps": 5
        }
      }
    });
    let mut out = Vec::new();
    serve_stdio(
      Cursor::new(format!("{req}\n").into_bytes()),
      &mut out,
      TextEngine::with_default_fonts(),
    )
    .expect("serve mcp trace record");
    let resp: Value = serde_json::from_slice(&out).expect("jsonrpc");
    assert_eq!(resp["result"]["isError"], false, "mcp error: {resp}");
    let payload: Value = serde_json::from_str(
      resp["result"]["content"][0]["text"]
        .as_str()
        .expect("payload text"),
    )
    .expect("payload json");
    assert_eq!(payload["ok"], true, "strict lint failed: {payload}");
    assert!(
      payload["stats"]["emitted_steps"].as_u64().unwrap_or(0) >= 2,
      "expected >= 2 emitted steps: {payload}"
    );
    let _ = fs::remove_dir_all(&tmp);
  }
}
