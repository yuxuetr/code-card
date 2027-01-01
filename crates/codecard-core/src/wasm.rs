//! Zero-dependency, zero-`wasm-bindgen` standard WebAssembly C-ABI bridge for `codecard-core`.
//!
//! Compiled with `--no-default-features --features wasm --profile wasm-release --target wasm32-unknown-unknown`
//! (`< 3 MiB` optimized `.wasm`), strictly CSP-safe (zero `'unsafe-eval'`), and immune to
//! `wasm-bindgen-cli` schema-version drift.
//!
//! Calling convention (all functions return UTF-8 JSON packed as `(ptr << 32) | len`):
//! 1. Host calls `codecard_alloc(len)` and writes input UTF-8 bytes into linear memory.
//! 2. Host invokes `codecard_validate_ir` / `codecard_render_svg` / `codecard_render_sequence_frame`.
//! 3. Host frees input with `codecard_dealloc(in_ptr, in_len)`, decodes output slice
//!    `(out_ptr, out_len)` via `TextDecoder`, and frees output with `codecard_dealloc(out_ptr, out_len)`.

use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use serde_json::json;

use crate::animate::{CompiledStoryboard, build_storyboard, export_animated_svg};
use crate::export::html_player::{HtmlPlayerOptions, export_document_html_player};
use crate::ir::{CanvasPreset, Card, Document, ThemePreset};
use crate::lint::{
  fix_document, fix_source_hygiene, validate_document, validate_source,
  validate_source_with_options,
};
use crate::render::{SvgTarget, render_layout_svg};
use crate::text::{FontBundle, TextEngine, TextRenderMode};
use crate::trace::{TraceCompileOptions, compile_trace_jsonl};
use crate::{IrFormat, detect_ir_format};

static WASM_ENGINE: OnceLock<Mutex<TextEngine>> = OnceLock::new();

fn with_engine<R>(f: impl FnOnce(&mut TextEngine) -> R) -> R {
  let lock = WASM_ENGINE.get_or_init(|| Mutex::new(TextEngine::new(FontBundle::default_bundle())));
  match lock.lock() {
    Ok(mut guard) => f(&mut guard),
    Err(poisoned) => f(&mut poisoned.into_inner()),
  }
}

/// Returns JSON metadata about the compiled `codecard-core` engine.
#[must_use]
pub fn engine_info_json() -> String {
  let caps = crate::engine_capabilities();
  let font_faces = with_engine(|engine| engine.bundle().faces().len());
  let themes: Vec<_> = crate::theme::builtin_themes()
    .into_iter()
    .map(|t| {
      json!({
        "id": t.id,
        "label": t.label,
        "category": match t.category {
          crate::theme::ThemeCategory::Dark => "dark",
          crate::theme::ThemeCategory::Light => "light",
        },
      })
    })
    .collect();
  let backdrops: Vec<_> = crate::theme::builtin_backdrops()
    .into_iter()
    .map(|b| json!({ "id": b.id, "label": b.label }))
    .collect();
  json!({
    "version": caps.version,
    "ir_version": caps.ir_version,
    "syntax_count": caps.syntax_count,
    "pure_rust_regex": caps.pure_rust_regex,
    "loaded_font_faces": font_faces,
    "themes": themes,
    "backdrops": backdrops,
  })
  .to_string()
}

/// Registers an external `.ttf`/`.otf` font buffer and returns total loaded font faces.
pub fn register_font_bytes(bytes: &[u8]) -> usize {
  with_engine(|engine| {
    let mut bundle = engine.bundle().clone();
    bundle.push_font_bytes(bytes.to_vec());
    let count = bundle.faces().len();
    *engine = TextEngine::new(bundle);
    count
  })
}

/// Resets the engine back to its default font bundle.
pub fn clear_registered_fonts() {
  with_engine(|engine| {
    *engine = TextEngine::new(FontBundle::default_bundle());
  });
}

/// Parses and validates IR source against all strict deterministic gates (including
/// pre-parse duplicate-key/hygiene checks and pure-SVG render invariant auditing).
#[must_use]
pub fn validate_ir_json(source: &str) -> String {
  let report = with_engine(|engine| validate_source_with_options(source, engine, true));
  serde_json::to_string(&report).unwrap_or_else(|_| r#"{"ok":false,"diagnostics":[]}"#.to_owned())
}

/// Applies safe, lossless raw-source hygiene fixes (stray Markdown fences, YAML structural tabs,
/// unquoted `version: 0.1`) followed by document-level safe fixes (`DEAD_FIELD`, `ORPHAN_OVERRIDE`,
/// overflow wrapping, annotation collisions) and returns the updated IR + validation report.
#[must_use]
pub fn fix_ir_json(source: &str) -> String {
  let (working, mut actions) = fix_source_hygiene(source);
  let fmt = detect_ir_format(&working);
  let mut doc = match Document::parse_with_diagnostics(&working) {
    Ok(d) => d,
    Err(report) => {
      return json!({
        "ok": false,
        "changed": working != source,
        "actions": actions,
        "fixed_source": working,
        "report": report,
      })
      .to_string();
    }
  };
  let fixed = with_engine(|engine| fix_document(&mut doc, engine));
  actions.extend(fixed.actions);
  let fixed_source = match fmt {
    IrFormat::Json => doc.to_json_pretty().unwrap_or_else(|_| working.clone()),
    IrFormat::Yaml => doc.to_yaml().unwrap_or_else(|_| working.clone()),
  };
  let final_report =
    with_engine(|engine| validate_source_with_options(&fixed_source, engine, true));
  json!({
    "ok": final_report.is_strict_ok(),
    "changed": fixed_source != source,
    "actions": actions,
    "fixed_source": fixed_source,
    "report": final_report,
  })
  .to_string()
}

#[derive(Serialize)]
struct WasmRenderEnvelope<'a> {
  ok: bool,
  #[serde(skip_serializing_if = "Option::is_none")]
  svg: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  width: Option<f32>,
  #[serde(skip_serializing_if = "Option::is_none")]
  height: Option<f32>,
  #[serde(skip_serializing_if = "Option::is_none")]
  step_count: Option<usize>,
  #[serde(skip_serializing_if = "Option::is_none")]
  step_index: Option<usize>,
  #[serde(skip_serializing_if = "Option::is_none")]
  total_duration_ms: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  error: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  report: Option<&'a crate::diagnostics::ValidationReport>,
}

/// Renders an IR document (or specific step of a `sequence`) to a pure SVG JSON envelope.
#[must_use]
pub fn render_svg_json(source: &str, step_index: usize) -> String {
  let to_json = |env: &WasmRenderEnvelope<'_>| {
    serde_json::to_string(env).unwrap_or_else(|_| r#"{"ok":false,"error":"serialize"}"#.to_owned())
  };
  let doc = match Document::parse_with_diagnostics(source) {
    Ok(doc) => doc,
    Err(report) => {
      let msg = report
        .diagnostics
        .first()
        .map(|d| d.message.clone())
        .unwrap_or_else(|| "IR parse error".to_owned());
      return to_json(&WasmRenderEnvelope {
        ok: false,
        svg: None,
        width: None,
        height: None,
        step_count: None,
        step_index: None,
        total_duration_ms: None,
        error: Some(msg),
        report: Some(&report),
      });
    }
  };

  with_engine(|engine| {
    let report = validate_source(source, engine);
    if matches!(doc.card, Card::Sequence(_)) {
      match build_storyboard(&doc, engine, TextRenderMode::BrowserClean) {
        Ok(sb) => {
          let clamped = step_index.min(sb.steps.len().saturating_sub(1));
          match sb.render_step_svg(clamped, TextRenderMode::BrowserClean, SvgTarget::Web) {
            Ok(svg) => to_json(&WasmRenderEnvelope {
              ok: true,
              svg: Some(svg),
              width: Some(sb.canvas_width),
              height: Some(sb.canvas_height),
              step_count: Some(sb.steps.len()),
              step_index: Some(clamped),
              total_duration_ms: Some(sb.total_duration_ms),
              error: None,
              report: Some(&report),
            }),
            Err(err) => to_json(&WasmRenderEnvelope {
              ok: false,
              svg: None,
              width: None,
              height: None,
              step_count: None,
              step_index: None,
              total_duration_ms: None,
              error: Some(err.to_string()),
              report: Some(&report),
            }),
          }
        }
        Err(err) => to_json(&WasmRenderEnvelope {
          ok: false,
          svg: None,
          width: None,
          height: None,
          step_count: None,
          step_index: None,
          total_duration_ms: None,
          error: Some(err.to_string()),
          report: Some(&report),
        }),
      }
    } else {
      match crate::layout::layout_document_step(&doc, 0, engine, TextRenderMode::BrowserClean) {
        Ok(layout) => {
          let svg = render_layout_svg(
            &layout,
            &doc.meta.title,
            &doc.effective_alt(),
            TextRenderMode::BrowserClean,
            SvgTarget::Web,
          );
          to_json(&WasmRenderEnvelope {
            ok: true,
            svg: Some(svg),
            width: Some(layout.canvas_width),
            height: Some(layout.canvas_height),
            step_count: Some(1),
            step_index: Some(0),
            total_duration_ms: Some(0),
            error: None,
            report: Some(&report),
          })
        }
        Err(err) => to_json(&WasmRenderEnvelope {
          ok: false,
          svg: None,
          width: None,
          height: None,
          step_count: None,
          step_index: None,
          total_duration_ms: None,
          error: Some(err.to_string()),
          report: Some(&report),
        }),
      }
    }
  })
}

/// Evaluates an arbitrary timestamp `time_ms` on a `sequence` timeline to pure SVG JSON.
#[must_use]
pub fn render_sequence_frame_json(source: &str, time_ms: u32) -> String {
  let doc = match Document::parse_with_diagnostics(source) {
    Ok(doc) => doc,
    Err(report) => {
      let msg = report
        .diagnostics
        .first()
        .map(|d| d.message.clone())
        .unwrap_or_else(|| "IR parse error".to_owned());
      return json!({ "ok": false, "error": msg }).to_string();
    }
  };
  with_engine(
    |engine| match build_storyboard(&doc, engine, TextRenderMode::BrowserClean) {
      Ok(sb) => {
        let total = sb.total_duration_ms;
        let width = sb.canvas_width;
        let height = sb.canvas_height;
        let step_count = sb.steps.len();
        let compiled = CompiledStoryboard::compile(sb);
        let svg = compiled.render_svg_at(
          u64::from(time_ms).min(total),
          TextRenderMode::BrowserClean,
          SvgTarget::Web,
        );
        json!({
          "ok": true,
          "svg": svg,
          "width": width,
          "height": height,
          "step_count": step_count,
          "total_duration_ms": total,
        })
        .to_string()
      }
      Err(err) => json!({ "ok": false, "error": err.to_string() }).to_string(),
    },
  )
}

/// Exports a `sequence` (or single) IR document as a self-contained, zero-JS animated SVG JSON.
#[must_use]
pub fn export_animated_svg_json(source: &str) -> String {
  let doc = match Document::parse_with_diagnostics(source) {
    Ok(doc) => doc,
    Err(report) => {
      let msg = report
        .diagnostics
        .first()
        .map(|d| d.message.clone())
        .unwrap_or_else(|| "IR parse error".to_owned());
      return json!({ "ok": false, "error": msg }).to_string();
    }
  };
  with_engine(
    |engine| match build_storyboard(&doc, engine, TextRenderMode::BrowserClean) {
      Ok(sb) => {
        let svg = export_animated_svg(&sb);
        json!({
          "ok": true,
          "svg": svg,
          "width": sb.canvas_width,
          "height": sb.canvas_height,
          "step_count": sb.steps.len(),
          "total_duration_ms": sb.total_duration_ms,
        })
        .to_string()
      }
      Err(err) => json!({ "ok": false, "error": err.to_string() }).to_string(),
    },
  )
}

/// Exports a `sequence` (or single) IR document as a zero-CDN single-file offline interactive HTML player JSON.
#[must_use]
pub fn export_html_player_json(source: &str, embed: bool) -> String {
  let doc = match Document::parse_with_diagnostics(source) {
    Ok(doc) => doc,
    Err(report) => {
      let msg = report
        .diagnostics
        .first()
        .map(|d| d.message.clone())
        .unwrap_or_else(|| "IR parse error".to_owned());
      return json!({ "ok": false, "error": msg }).to_string();
    }
  };
  with_engine(|engine| {
    let opts = HtmlPlayerOptions {
      embed,
      initial_step: 0,
      autoplay: false,
    };
    let step_count = match &doc.card {
      Card::Sequence(seq) => seq.steps.len().max(1),
      _ => 1,
    };
    match export_document_html_player(&doc, engine, &opts) {
      Ok(html) => json!({
        "ok": true,
        "html": html,
        "step_count": step_count,
        "slug": doc.meta.slug,
      })
      .to_string(),
      Err(err) => json!({ "ok": false, "error": err.to_string() }).to_string(),
    }
  })
}

/// Compiles a `trace.jsonl` stream (with optional JSON compiler options) directly into
/// a validated CodeCard IR string inside the browser/WASM sandbox.
#[must_use]
pub fn compile_trace_jsonl_json(trace_jsonl: &str, opts_json: &str) -> String {
  let mut opts = TraceCompileOptions {
    dedup: true,
    ..TraceCompileOptions::default()
  };
  if !opts_json.trim().is_empty()
    && let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(opts_json)
  {
    opts.source_code = map
      .get("source_code")
      .and_then(serde_json::Value::as_str)
      .filter(|s| !s.trim().is_empty())
      .map(ToOwned::to_owned);
    opts.source_filename = map
      .get("source_filename")
      .and_then(serde_json::Value::as_str)
      .filter(|s| !s.trim().is_empty())
      .map(ToOwned::to_owned);
    opts.language = map
      .get("language")
      .and_then(serde_json::Value::as_str)
      .filter(|s| !s.trim().is_empty())
      .map(ToOwned::to_owned);
    opts.preset = map
      .get("preset")
      .and_then(serde_json::Value::as_str)
      .and_then(|raw| match raw.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(CanvasPreset::Auto),
        "ppt-16x9" => Some(CanvasPreset::Ppt16x9),
        "ppt-half" => Some(CanvasPreset::PptHalf),
        "video-16x9" => Some(CanvasPreset::Video16x9),
        "video-9x16" => Some(CanvasPreset::Video9x16),
        "social-3x4" => Some(CanvasPreset::Social3x4),
        "square" => Some(CanvasPreset::Square),
        "a4-print" => Some(CanvasPreset::A4Print),
        _ => None,
      });
    opts.theme = map
      .get("theme")
      .and_then(serde_json::Value::as_str)
      .and_then(ThemePreset::parse);
    if let Some(d) = map.get("dedup").and_then(serde_json::Value::as_bool) {
      opts.dedup = d;
    }
    if let Some(m) = map.get("max_steps").and_then(serde_json::Value::as_u64) {
      opts.max_steps = usize::try_from(m).ok().filter(|&v| v >= 2);
    }
    if let Some(c) = map.get("with_cover").and_then(serde_json::Value::as_bool) {
      opts.with_cover = c;
    }
  }

  let compiled = match compile_trace_jsonl(trace_jsonl, &opts) {
    Ok(res) => res,
    Err(err) => return json!({ "ok": false, "error": err.to_string() }).to_string(),
  };

  let ir_text = match serde_json::to_string(&compiled.document) {
    Ok(js) => js,
    Err(err) => return json!({ "ok": false, "error": err.to_string() }).to_string(),
  };

  #[derive(Serialize)]
  struct TraceStats {
    original_steps: usize,
    deduped_steps: usize,
    emitted_steps: usize,
    auto_changed_cells: usize,
    semantic_anchors: usize,
  }
  #[derive(Serialize)]
  struct TraceEnvelope<'a> {
    ok: bool,
    ir: String,
    format: &'static str,
    stats: TraceStats,
    report: &'a crate::diagnostics::ValidationReport,
  }

  let report = with_engine(|engine| validate_document(&compiled.document, engine));
  serde_json::to_string(&TraceEnvelope {
    ok: true,
    ir: ir_text,
    format: "json",
    stats: TraceStats {
      original_steps: compiled.original_steps,
      deduped_steps: compiled.deduped_steps,
      emitted_steps: compiled.emitted_steps,
      auto_changed_cells: compiled.auto_changed_cells,
      semantic_anchors: compiled.semantic_anchors,
    },
    report: &report,
  })
  .unwrap_or_else(|_| r#"{"ok":false,"error":"serialize"}"#.to_owned())
}

#[cfg(target_arch = "wasm32")]
mod abi {
  use super::*;

  fn pack_string(s: String) -> u64 {
    let mut bytes = s.into_bytes().into_boxed_slice();
    let len = bytes.len();
    let ptr = bytes.as_mut_ptr();
    std::mem::forget(bytes);
    ((ptr as u32 as u64) << 32) | (len as u32 as u64)
  }

  fn read_utf8(ptr: *const u8, len: usize) -> String {
    if ptr.is_null() || len == 0 {
      return String::new();
    }
    // SAFETY: Caller allocated `len` bytes in WASM linear memory via `codecard_alloc`.
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    String::from_utf8_lossy(slice).into_owned()
  }

  /// Allocates `len` bytes in WASM linear memory; pair with [`codecard_dealloc`].
  #[unsafe(no_mangle)]
  pub extern "C" fn codecard_alloc(len: usize) -> *mut u8 {
    let mut buf = vec![0u8; len].into_boxed_slice();
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
  }

  /// Frees a buffer previously allocated by [`codecard_alloc`] or returned by a `codecard_*` call.
  #[unsafe(no_mangle)]
  pub extern "C" fn codecard_dealloc(ptr: *mut u8, len: usize) {
    if ptr.is_null() || len == 0 {
      return;
    }
    // SAFETY: `ptr` and `len` match an exact boxed slice forgotten by `codecard_alloc`/`pack_string`.
    unsafe {
      let _ = Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len));
    }
  }

  #[unsafe(no_mangle)]
  pub extern "C" fn codecard_engine_info() -> u64 {
    pack_string(engine_info_json())
  }

  #[unsafe(no_mangle)]
  pub extern "C" fn codecard_validate_ir(ptr: *const u8, len: usize) -> u64 {
    let src = read_utf8(ptr, len);
    pack_string(validate_ir_json(&src))
  }

  #[unsafe(no_mangle)]
  pub extern "C" fn codecard_fix_ir(ptr: *const u8, len: usize) -> u64 {
    let src = read_utf8(ptr, len);
    pack_string(fix_ir_json(&src))
  }

  #[unsafe(no_mangle)]
  pub extern "C" fn codecard_render_svg(ptr: *const u8, len: usize, step_index: usize) -> u64 {
    let src = read_utf8(ptr, len);
    pack_string(render_svg_json(&src, step_index))
  }

  #[unsafe(no_mangle)]
  pub extern "C" fn codecard_render_sequence_frame(
    ptr: *const u8,
    len: usize,
    time_ms: u32,
  ) -> u64 {
    let src = read_utf8(ptr, len);
    pack_string(render_sequence_frame_json(&src, time_ms))
  }

  #[unsafe(no_mangle)]
  pub extern "C" fn codecard_export_animated_svg(ptr: *const u8, len: usize) -> u64 {
    let src = read_utf8(ptr, len);
    pack_string(export_animated_svg_json(&src))
  }

  #[unsafe(no_mangle)]
  pub extern "C" fn codecard_export_html_player(ptr: *const u8, len: usize, embed: u32) -> u64 {
    let src = read_utf8(ptr, len);
    pack_string(export_html_player_json(&src, embed != 0))
  }

  #[unsafe(no_mangle)]
  pub extern "C" fn codecard_compile_trace_jsonl(
    trace_ptr: *const u8,
    trace_len: usize,
    opts_ptr: *const u8,
    opts_len: usize,
  ) -> u64 {
    let trace = read_utf8(trace_ptr, trace_len);
    let opts = read_utf8(opts_ptr, opts_len);
    pack_string(compile_trace_jsonl_json(&trace, &opts))
  }

  #[unsafe(no_mangle)]
  pub extern "C" fn codecard_register_font(ptr: *const u8, len: usize) -> usize {
    if ptr.is_null() || len == 0 {
      return 0;
    }
    // SAFETY: Caller populated `len` font bytes via `codecard_alloc`.
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    register_font_bytes(bytes)
  }

  #[unsafe(no_mangle)]
  pub extern "C" fn codecard_clear_fonts() {
    clear_registered_fonts();
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn wasm_compile_trace_jsonl_returns_valid_ir_and_stats() {
    let trace = r#"{"kind":"meta","title":"Heap Trace","language":"python","code":"heap[i], heap[p] = heap[p], heap[i]\n"}
{"line":1,"title":"Step 1","vars":{"i":3},"visual":[{"kind":"tree","label":"heap","nodes":[2,5,4,1],"show_indices":true,"pointers":[{"name":"i","index":3}]}]}
{"line":1,"title":"Step 2","vars":{"i":1},"visual":[{"kind":"tree","label":"heap","nodes":[2,1,4,5],"show_indices":true,"pointers":[{"name":"i","index":1}]}]}
"#;
    let raw = compile_trace_jsonl_json(trace, r#"{"dedup":true}"#);
    let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
    assert_eq!(parsed["ok"], true, "compile failed: {raw}");
    assert_eq!(parsed["stats"]["emitted_steps"], 2);
    assert!(parsed["stats"]["auto_changed_cells"].as_u64().unwrap_or(0) >= 2);
    let ir = parsed["ir"].as_str().expect("ir string");
    let rendered = render_svg_json(ir, 1);
    let rval: serde_json::Value = serde_json::from_str(&rendered).expect("valid render json");
    assert_eq!(rval["ok"], true, "render compiled ir failed: {rendered}");
    assert!(rval["svg"].as_str().unwrap_or("").contains("visual-tree"));
  }

  #[test]
  fn wasm_validate_and_fix_ir_repair_hygiene_and_dead_fields() {
    let broken = "```yaml\nversion: 0.1\nmeta:\n  slug: \"fix-demo\"\n  title: \"Fix Demo\"\ncard:\n  kind: \"sequence\"\n  language: \"rust\"\n  steps:\n    - id: \"cover\"\n      cover:\n        title: \"Cover\"\n      code: \"let ignored = 1;\"\n    - id: \"s1\"\n      code: \"let ok = 1;\"\n```\n";
    let pre_raw = validate_ir_json(broken);
    let pre: serde_json::Value = serde_json::from_str(&pre_raw).expect("valid json");
    assert_eq!(pre["ok"], false);

    let fixed_raw = fix_ir_json(broken);
    let fixed: serde_json::Value = serde_json::from_str(&fixed_raw).expect("valid fix json");
    assert_eq!(fixed["ok"], true, "fix failed: {fixed_raw}");
    assert_eq!(fixed["changed"], true);
    assert!(
      fixed["actions"].as_array().map_or(0, Vec::len) >= 2,
      "expected hygiene + dead-field fix actions: {fixed_raw}"
    );
  }
}
