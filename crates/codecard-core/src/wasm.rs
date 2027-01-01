//! Zero-dependency, zero-`wasm-bindgen` standard WebAssembly C-ABI bridge for `codecard-core`.
//!
//! Compiled with `--no-default-features --features wasm --profile wasm-release --target wasm32-unknown-unknown`
//! (`< 4 MiB` optimized `.wasm`), strictly CSP-safe (zero `'unsafe-eval'`), and immune to
//! `wasm-bindgen-cli` schema-version drift.
//!
//! Calling convention (all functions return UTF-8 JSON packed as `(ptr << 32) | len`):
//! 1. Host calls `codecard_alloc(len)` and writes input UTF-8 bytes into linear memory.
//! 2. Host invokes `codecard_validate_ir` / `codecard_render_svg` / `codecard_render_sequence_frame`.
//! 3. Host frees input with `codecard_dealloc(in_ptr, in_len)`, decodes output slice
//!    `(out_ptr, out_len)` via `TextDecoder`, and frees output with `codecard_dealloc(out_ptr, out_len)`.

use std::sync::{Mutex, OnceLock};

use serde_json::json;

use crate::animate::{CompiledStoryboard, build_storyboard, export_animated_svg};
use crate::export::html_player::{HtmlPlayerOptions, export_storyboard_html_player};
use crate::ir::{Card, Document};
use crate::lint::validate_document;
use crate::render::{SvgTarget, render_layout_svg};
use crate::text::{FontBundle, TextEngine, TextRenderMode};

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
  serde_json::to_string(&json!({
    "version": caps.version,
    "ir_version": caps.ir_version,
    "syntax_count": caps.syntax_count,
    "pure_rust_regex": caps.pure_rust_regex,
    "loaded_font_faces": font_faces,
    "themes": themes,
    "backdrops": backdrops,
  }))
  .unwrap_or_else(|_| "{}".to_owned())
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

/// Parses and validates IR source, returning a JSON [`crate::diagnostics::ValidationReport`].
#[must_use]
pub fn validate_ir_json(source: &str) -> String {
  let report = match Document::parse_with_diagnostics(source) {
    Ok(doc) => with_engine(|engine| validate_document(&doc, engine)),
    Err(err_report) => err_report,
  };
  serde_json::to_string(&report).unwrap_or_else(|_| r#"{"ok":false,"diagnostics":[]}"#.to_owned())
}

/// Renders an IR document (or specific step of a `sequence`) to a pure SVG JSON envelope.
#[must_use]
pub fn render_svg_json(source: &str, step_index: usize) -> String {
  let doc = match Document::parse_with_diagnostics(source) {
    Ok(doc) => doc,
    Err(report) => {
      let msg = report
        .diagnostics
        .first()
        .map(|d| d.message.clone())
        .unwrap_or_else(|| "IR parse error".to_owned());
      return json!({ "ok": false, "error": msg, "report": report }).to_string();
    }
  };

  with_engine(|engine| {
    let report = validate_document(&doc, engine);
    if matches!(doc.card, Card::Sequence(_)) {
      match build_storyboard(&doc, engine, TextRenderMode::BrowserClean) {
        Ok(sb) => {
          let clamped = step_index.min(sb.steps.len().saturating_sub(1));
          match sb.render_step_svg(clamped, TextRenderMode::BrowserClean, SvgTarget::Web) {
            Ok(svg) => json!({
              "ok": true,
              "svg": svg,
              "width": sb.canvas_width,
              "height": sb.canvas_height,
              "step_count": sb.steps.len(),
              "step_index": clamped,
              "total_duration_ms": sb.total_duration_ms,
              "report": report,
            })
            .to_string(),
            Err(err) => {
              json!({ "ok": false, "error": err.to_string(), "report": report }).to_string()
            }
          }
        }
        Err(err) => json!({ "ok": false, "error": err.to_string(), "report": report }).to_string(),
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
          json!({
            "ok": true,
            "svg": svg,
            "width": layout.canvas_width,
            "height": layout.canvas_height,
            "step_count": 1,
            "step_index": 0,
            "total_duration_ms": 0,
            "report": report,
          })
          .to_string()
        }
        Err(err) => json!({ "ok": false, "error": err.to_string(), "report": report }).to_string(),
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
  with_engine(
    |engine| match build_storyboard(&doc, engine, TextRenderMode::BrowserClean) {
      Ok(sb) => {
        let opts = HtmlPlayerOptions {
          embed,
          initial_step: 0,
          autoplay: false,
        };
        match export_storyboard_html_player(&doc, &sb, &opts) {
          Ok(html) => json!({
            "ok": true,
            "html": html,
            "width": sb.canvas_width,
            "height": sb.canvas_height,
            "step_count": sb.steps.len(),
            "slug": doc.meta.slug,
          })
          .to_string(),
          Err(err) => json!({ "ok": false, "error": err.to_string() }).to_string(),
        }
      }
      Err(err) => json!({ "ok": false, "error": err.to_string() }).to_string(),
    },
  )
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
