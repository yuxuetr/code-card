//! CLI subcommands for real execution-trace compilation (`codecard trace import|schema`).

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use codecard_core::IrFormat;
use codecard_core::ir::{Backdrop, BackdropPreset, ThemePreset};
use codecard_core::source::{infer_language_from_path, slice_lines};
use codecard_core::trace::{
  TraceCompileOptions, TraceCompileResult, compile_trace_jsonl, trace_schema_spec,
};
use serde_json::json;

use crate::IrFormatArg;
use crate::mcp::{parse_canvas_preset, write_file_creating_parents};

#[derive(Debug, Subcommand)]
pub(crate) enum TraceCommand {
  /// Compiles a `trace.jsonl` execution trace into a lint-clean `.codecard.yaml` / `.codecard.json`.
  Import(Box<TraceImportArgs>),
  /// Prints the `trace.jsonl` specification and 10-line Python / JS / Rust emitter snippets.
  Schema {
    /// Emit pure JSON specification (default prints a concise human-readable guide + snippets).
    #[arg(long)]
    json: bool,
  },
}

#[derive(Debug, Args)]
pub(crate) struct TraceImportArgs {
  /// Input `trace.jsonl` file path (or `-` to read from stdin).
  pub input: PathBuf,
  /// Optional source code file to display (auto-infers filename & syntax language).
  #[arg(long)]
  pub source: Option<PathBuf>,
  /// Optional 1-based inclusive line slice on `--source` (e.g. `1..=20`, `5:22`, `5-22`).
  #[arg(long)]
  pub lines: Option<String>,
  /// Override export slug.
  #[arg(long)]
  pub slug: Option<String>,
  /// Override card headline title.
  #[arg(long)]
  pub title: Option<String>,
  /// Override canvas preset (`ppt-16x9`, `video-16x9`, `social-3x4`, `auto`, ...).
  #[arg(long)]
  pub preset: Option<String>,
  /// Optional gradient backdrop preset (`midnight`, `sunset`, `ocean`, ...).
  #[arg(long)]
  pub backdrop: Option<String>,
  /// Cap emitted execution steps while preserving opening, closing, and key mutations.
  #[arg(long)]
  pub max_steps: Option<usize>,
  /// Deduplicate consecutive steps with identical line, vars, visual state, and note.
  #[arg(long)]
  pub dedup: bool,
  /// Prepend a typographic cover slide step (`CoverSpec`) for social carousels / video intros.
  #[arg(long)]
  pub with_cover: bool,
  /// Default per-step hold duration in milliseconds (default 2400).
  #[arg(long)]
  pub step_duration_ms: Option<u32>,
  /// Output IR serialization format (`yaml` or `json`).
  #[arg(long, value_enum, default_value_t = IrFormatArg::Yaml)]
  pub format: IrFormatArg,
  /// Write compiled IR to a file instead of stdout.
  #[arg(short, long)]
  pub output: Option<PathBuf>,
  /// Emit machine-readable JSON compilation summary (when writing `-o <file>` or inspecting).
  #[arg(long)]
  pub json: bool,
}

pub(crate) fn run_trace(
  action: TraceCommand,
  font_override: Option<&str>,
  theme_default: Option<ThemePreset>,
) -> Result<Option<String>, String> {
  match action {
    TraceCommand::Schema { json: as_json } => {
      let spec = trace_schema_spec();
      if as_json {
        return Ok(Some(
          serde_json::to_string_pretty(&spec).map_err(|e| e.to_string())?,
        ));
      }
      let py = spec["snippets"]["python"].as_str().unwrap_or("");
      let js = spec["snippets"]["javascript"].as_str().unwrap_or("");
      let rs = spec["snippets"]["rust"].as_str().unwrap_or("");
      let out = format!(
        "CodeCard trace.jsonl Specification (Zero-Hallucination Algorithm Execution Trace)\n\
         ===============================================================================\n\
         Format: Newline-delimited JSON — 1 optional `kind: \"meta\"` header + 1..N step objects.\n\
         Widgets: `array`, `matrix`, `stack`, `queue`, `map`, `list`, `tree`, `graph` (JSON numbers/bools auto-stringified).\n\
         Compiler: Auto-diffs consecutive `vars` (`old -> new` pills) & visual cells (`changed: true`),\n\
                   synthesizes verified semantic `match` anchors + `cursor` from 1-based `line`.\n\n\
         --- Python (10-line emitter) ---\n{py}\n\n\
         --- JavaScript / TypeScript ---\n{js}\n\n\
         --- Rust ---\n{rs}\n\n\
         Tip: Run `codecard trace schema --json` for full machine-readable schema.\n\
         Import: `codecard trace import trace.jsonl --source algo.py --dedup -o algo.codecard.yaml`\n"
      );
      Ok(Some(out))
    }
    TraceCommand::Import(args) => run_trace_import(*args, font_override, theme_default),
  }
}

pub(crate) fn parse_trace_line_range(raw: &str) -> Result<(usize, usize), String> {
  let trimmed = raw.trim();
  let (s_str, e_str) = trimmed
    .split_once("..=")
    .or_else(|| trimmed.split_once(':'))
    .or_else(|| trimmed.split_once('-'))
    .ok_or_else(|| {
      format!("invalid line range '{trimmed}'; expected `start..=end`, `start:end`, or `start-end`")
    })?;
  let start = s_str
    .trim()
    .parse::<usize>()
    .map_err(|_| format!("invalid start line '{s_str}'"))?;
  let end = e_str
    .trim()
    .parse::<usize>()
    .map_err(|_| format!("invalid end line '{e_str}'"))?;
  if start == 0 || end < start {
    return Err(format!(
      "invalid line range {start}..={end}: start must be >= 1 and end >= start"
    ));
  }
  Ok((start, end))
}

pub(crate) fn load_source_slice(
  source_path: &Path,
  lines_spec: Option<&str>,
) -> Result<(String, String, &'static str, u32), String> {
  let raw = fs::read_to_string(source_path)
    .map_err(|e| format!("failed to read source '{}': {e}", source_path.display()))?;
  let range = match lines_spec {
    Some(spec) => Some(parse_trace_line_range(spec)?),
    None => None,
  };
  let (sliced, line_start) = slice_lines(&raw, range, true)?;
  let lang = infer_language_from_path(source_path);
  let display_name = source_path
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or("source")
    .to_string();
  Ok((sliced, display_name, lang, line_start))
}

fn run_trace_import(
  args: TraceImportArgs,
  font_override: Option<&str>,
  theme_default: Option<ThemePreset>,
) -> Result<Option<String>, String> {
  let trace_raw = if args.input == Path::new("-") {
    let mut buf = String::new();
    io::stdin()
      .read_to_string(&mut buf)
      .map_err(|e| format!("failed to read trace from stdin: {e}"))?;
    buf
  } else {
    fs::read_to_string(&args.input)
      .map_err(|e| format!("failed to read trace '{}': {e}", args.input.display()))?
  };

  let (source_code, source_filename, language, line_start) = if let Some(ref src_path) = args.source
  {
    let (code, name, lang, start) = load_source_slice(src_path, args.lines.as_deref())?;
    (Some(code), Some(name), Some(lang.to_string()), Some(start))
  } else {
    (None, None, None, None)
  };

  let preset = match args.preset.as_deref() {
    Some(raw) => {
      Some(parse_canvas_preset(raw).ok_or_else(|| format!("unknown canvas preset '{raw}'"))?)
    }
    None => None,
  };
  let backdrop = match args.backdrop.as_deref() {
    Some(raw) => {
      let b =
        BackdropPreset::parse(raw).ok_or_else(|| format!("unknown backdrop preset '{raw}'"))?;
      Some(Backdrop::Preset(b))
    }
    None => None,
  };

  let opts = TraceCompileOptions {
    source_code,
    source_filename,
    language,
    line_start,
    slug: args.slug,
    title: args.title,
    subtitle: None,
    preset,
    theme: theme_default,
    backdrop,
    font_family: font_override.map(ToOwned::to_owned),
    max_steps: args.max_steps,
    dedup: args.dedup,
    with_cover: args.with_cover,
    step_duration_ms: args.step_duration_ms,
  };

  let compiled: TraceCompileResult =
    compile_trace_jsonl(&trace_raw, &opts).map_err(|e| format!("trace compile failed: {e}"))?;

  let format: IrFormat = args.format.into();
  let serialized = match format {
    IrFormat::Yaml => compiled.document.to_yaml().map_err(|e| e.to_string())?,
    IrFormat::Json => compiled
      .document
      .to_json_pretty()
      .map_err(|e| e.to_string())?,
  };

  if let Some(ref out_path) = args.output {
    write_file_creating_parents(out_path, serialized.as_bytes())?;
    if args.json {
      let payload = json!({
        "ok": true,
        "output": out_path.display().to_string(),
        "slug": compiled.document.meta.slug,
        "original_steps": compiled.original_steps,
        "deduped_steps": compiled.deduped_steps,
        "emitted_steps": compiled.emitted_steps,
        "auto_changed_cells": compiled.auto_changed_cells,
        "semantic_anchors": compiled.semantic_anchors,
      });
      return Ok(Some(
        serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?,
      ));
    }
    return Ok(Some(format!(
      "compiled {} -> {} ({} raw -> {} emitted step(s), {} semantic anchor(s), {} auto-diff highlight(s))",
      args.input.display(),
      out_path.display(),
      compiled.original_steps,
      compiled.emitted_steps,
      compiled.semantic_anchors,
      compiled.auto_changed_cells
    )));
  }

  if args.json {
    let payload = json!({
      "ok": true,
      "slug": compiled.document.meta.slug,
      "original_steps": compiled.original_steps,
      "deduped_steps": compiled.deduped_steps,
      "emitted_steps": compiled.emitted_steps,
      "auto_changed_cells": compiled.auto_changed_cells,
      "semantic_anchors": compiled.semantic_anchors,
      "source": serialized,
    });
    return Ok(Some(
      serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?,
    ));
  }

  Ok(Some(serialized))
}

#[cfg(test)]
mod tests {
  use super::*;
  use codecard_core::ir::Document;
  use codecard_core::lint::validate_document;
  use codecard_core::text::TextEngine;

  #[test]
  fn cli_trace_import_compiles_real_source_and_passes_strict_validation() {
    let tmp = std::env::temp_dir().join(format!("codecard-cli-trace-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    let src_path = tmp.join("bsearch.py");
    fs::write(
      &src_path,
      "def bsearch(nums, target):\n  lo, hi = 0, len(nums) - 1\n  while lo <= hi:\n    mid = (lo + hi) // 2\n    if nums[mid] == target:\n      return mid\n    if nums[mid] < target:\n      lo = mid + 1\n    else:\n      hi = mid - 1\n  return -1\n",
    )
    .expect("write py");

    let trace_path = tmp.join("trace.jsonl");
    fs::write(
      &trace_path,
      r#"{"kind":"meta","slug":"py-bsearch","title":"Binary Search (Python Trace)","badges":[{"text":"Time O(log n)","tone":"success"},{"text":"Space O(1)","tone":"info"}]}
{"line":4,"title":"Check mid=2 (5 < 7)","note":"Advance lo = mid + 1","vars":{"lo":0,"mid":2,"hi":5},"visual":[{"kind":"array","label":"nums","values":[1,3,5,7,9,11],"pointers":[{"name":"lo","index":0,"tone":"info"},{"name":"mid","index":2,"tone":"accent"},{"name":"hi","index":5,"tone":"warning"}],"ranges":[{"start":0,"end":5,"label":"search","tone":"info"}]}]}
{"line":6,"title":"Found target=7 at mid=3","note":"Exact hit at index 3","vars":{"lo":3,"mid":3,"hi":5},"visual":[{"kind":"array","label":"nums","values":[1,3,5,7,9,11],"pointers":[{"name":"lo","index":3,"tone":"info"},{"name":"mid","index":3,"tone":"accent"},{"name":"hi","index":5,"tone":"warning"}],"highlights":[{"index":3,"tone":"success","changed":true}]}]}
"#,
    )
    .expect("write trace");

    let out_yaml = tmp.join("bsearch.codecard.yaml");
    let msg = run_trace(
      TraceCommand::Import(Box::new(TraceImportArgs {
        input: trace_path,
        source: Some(src_path),
        lines: None,
        slug: None,
        title: None,
        preset: Some("ppt-16x9".to_string()),
        backdrop: None,
        max_steps: None,
        dedup: true,
        with_cover: false,
        step_duration_ms: None,
        format: IrFormatArg::Yaml,
        output: Some(out_yaml.clone()),
        json: false,
      })),
      None,
      None,
    )
    .expect("trace import ok")
    .expect("summary msg");
    assert!(msg.contains("2 emitted step(s)"));

    let compiled_raw = fs::read_to_string(&out_yaml).expect("read yaml");
    let doc = Document::from_yaml(&compiled_raw).expect("parse compiled yaml");
    let mut engine = TextEngine::with_default_fonts();
    let report = validate_document(&doc, &mut engine);
    assert!(
      report.is_strict_ok(),
      "compiled trace must pass strict lint: {:?}",
      report.diagnostics
    );

    let schema_out = run_trace(TraceCommand::Schema { json: true }, None, None)
      .expect("schema ok")
      .expect("schema json");
    assert!(schema_out.contains("auto_compiler_features"));
    let _ = fs::remove_dir_all(&tmp);
  }
}
