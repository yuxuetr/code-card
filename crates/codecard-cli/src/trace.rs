//! CLI subcommands for real execution-trace compilation (`codecard trace import|record|schema`).

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::{Args, Subcommand};
use codecard_core::IrFormat;
use codecard_core::ir::{Backdrop, BackdropPreset, ThemePreset};
use codecard_core::source::{infer_language_from_path, slice_lines};
use codecard_core::trace::{
  TraceCompileOptions, TraceCompileResult, compile_trace_jsonl, trace_schema_spec,
};
use serde_json::{Value, json};

use crate::IrFormatArg;
use crate::mcp::{parse_canvas_preset, write_file_creating_parents};

#[derive(Debug, Subcommand)]
pub(crate) enum TraceCommand {
  /// Compiles a `trace.jsonl` execution trace into a lint-clean `.codecard.yaml` / `.codecard.json`.
  Import(Box<TraceImportArgs>),
  /// Zero-instrumentation Python algorithm recorder (`sys.settrace`) -> verified `.codecard.yaml`.
  Record(Box<TraceRecordArgs>),
  /// Prints the `trace.jsonl` specification and 10-line Python / JS / Rust emitter snippets.
  Schema {
    /// Emit pure JSON specification (default prints a concise human-readable guide + snippets).
    #[arg(long)]
    json: bool,
  },
}

#[derive(Debug, Args)]
pub(crate) struct TraceRecordArgs {
  /// Target Python script (`.py`) executed unmodified via stdlib `sys.settrace`.
  pub script: PathBuf,
  /// Function name inside `<script>` to trace and invoke (omit to trace top-level execution).
  #[arg(long = "fn")]
  pub fn_name: Option<String>,
  /// Arguments passed to `--fn` as JSON array (`[[1,3,5,7], 7]`), JSON object (`{"nums":[1,3]}`), or Python literal.
  #[arg(long)]
  pub args: Option<String>,
  /// Comma-separated local scalar variable names to display as Live Value Lenses.
  #[arg(long)]
  pub watch: Option<String>,
  /// Repeatable visual widget bindings: `array:nums(lo,mid,hi)`, `matrix:dp(i,c)`, `stack:st`, `queue:q`, `map:freq`, `list:nodes(cur)`, `tree:heap(i,p)`.
  #[arg(long = "visual")]
  pub visuals: Vec<String>,
  /// Python interpreter executable (auto-detects `python3` then `python` if omitted).
  #[arg(long)]
  pub python: Option<String>,
  /// Optional path to also save the raw captured `trace.jsonl`.
  #[arg(long)]
  pub emit_trace: Option<PathBuf>,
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
  /// Cap emitted execution steps while preserving opening, closing, and key mutations (default 8).
  #[arg(long)]
  pub max_steps: Option<usize>,
  /// Deduplicate consecutive steps with identical line, vars, visual state, and note (enabled by default in `record`).
  #[arg(long)]
  pub dedup: bool,
  /// Prepend a typographic cover slide step (`CoverSpec`).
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
  /// Emit machine-readable JSON compilation summary.
  #[arg(long)]
  pub json: bool,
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
    TraceCommand::Record(args) => run_trace_record(*args, font_override, theme_default),
  }
}

/// Zero-dependency Python stdlib `sys.settrace` recorder harness.
/// Captures post-execution local snapshots for every executed line inside the target
/// function (or script) without modifying a single byte of the user's source file.
const PYTHON_TRACE_HARNESS: &str = r#"
import ast, collections, inspect, json, os, sys

cfg = json.loads(sys.argv[1])
script_path = os.path.abspath(cfg["script"])
fn_name = cfg.get("fn_name")
args_raw = cfg.get("args")
watch_vars = [w.strip() for w in (cfg.get("watch") or []) if w.strip()]
visual_specs = cfg.get("visuals") or []
max_events = int(cfg.get("max_events") or 4000)

TONES = ["info", "accent", "warning", "success"]

def parse_visual_spec(raw):
    if ":" not in raw:
        raise ValueError(f"invalid --visual spec '{raw}'; expected kind:var or kind:var(p1,p2)")
    kind, rest = raw.split(":", 1)
    kind = kind.strip().lower()
    if kind not in ("array", "matrix", "stack", "queue", "map", "list", "tree"):
        raise ValueError(f"unsupported visual kind '{kind}' in '{raw}'")
    ptrs = []
    var_name = rest.strip()
    if "(" in var_name and var_name.endswith(")"):
        var_name, inner = var_name.split("(", 1)
        var_name = var_name.strip()
        ptrs = [p.strip() for p in inner[:-1].split(",") if p.strip()]
    if not var_name:
        raise ValueError(f"missing variable name in --visual spec '{raw}'")
    return {"kind": kind, "var": var_name, "ptrs": ptrs}

parsed_visuals = [parse_visual_spec(s) for s in visual_specs]
visual_var_names = {v["var"] for v in parsed_visuals}

def is_scalar(v):
    return isinstance(v, (int, float, bool, str)) and not isinstance(v, type)

def fmt_scalar(v):
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, float):
        return f"{v:.4g}"
    s = str(v)
    return s if len(s) <= 24 else s[:21] + "..."

def build_visuals(locs):
    out = []
    for spec in parsed_visuals:
        var = spec["var"]
        if var not in locs:
            continue
        val = locs[var]
        kind = spec["kind"]
        ptrs = spec["ptrs"]
        if kind == "array" and isinstance(val, (list, tuple)):
            arr = [fmt_scalar(x) for x in list(val)[:16]]
            p_list = []
            for idx_p, pname in enumerate(ptrs[:6]):
                pv = locs.get(pname)
                if isinstance(pv, int) and not isinstance(pv, bool) and 0 <= pv < len(arr):
                    p_list.append({"name": pname, "index": pv, "tone": TONES[idx_p % len(TONES)]})
            item = {"kind": "array", "label": var, "values": arr, "show_indices": True}
            if p_list:
                item["pointers"] = p_list
            out.append(item)
        elif kind == "matrix" and isinstance(val, (list, tuple)) and val and all(isinstance(r, (list, tuple)) for r in val):
            rows = [[fmt_scalar(c) for c in list(r)[:10]] for r in list(val)[:8]]
            item = {"kind": "matrix", "label": var, "rows": rows}
            if len(ptrs) >= 2:
                ri, ci = locs.get(ptrs[0]), locs.get(ptrs[1])
                if isinstance(ri, int) and isinstance(ci, int) and 0 <= ri < len(rows) and rows and 0 <= ci < len(rows[ri]):
                    item["active"] = {"row": ri, "col": ci}
            out.append(item)
        elif kind == "stack" and isinstance(val, (list, tuple, collections.deque)):
            out.append({"kind": "stack", "label": var, "items": [fmt_scalar(x) for x in list(val)[:12]]})
        elif kind == "queue" and isinstance(val, (list, tuple, collections.deque)):
            out.append({"kind": "queue", "label": var, "items": [fmt_scalar(x) for x in list(val)[:12]]})
        elif kind == "map" and isinstance(val, dict):
            entries = [{"key": fmt_scalar(k), "value": fmt_scalar(v)} for k, v in list(val.items())[:12]]
            out.append({"kind": "map", "label": var, "entries": entries})
        elif kind == "list" and isinstance(val, (list, tuple)):
            nodes = [fmt_scalar(x) for x in list(val)[:10]]
            p_list = []
            for idx_p, pname in enumerate(ptrs[:4]):
                pv = locs.get(pname)
                if isinstance(pv, int) and not isinstance(pv, bool) and 0 <= pv < len(nodes):
                    p_list.append({"name": pname, "index": pv, "tone": TONES[idx_p % len(TONES)]})
            item = {"kind": "list", "label": var, "nodes": nodes, "show_null": True}
            if p_list:
                item["pointers"] = p_list
            out.append(item)
        elif kind == "tree" and isinstance(val, (list, tuple)):
            nodes = [None if x is None else fmt_scalar(x) for x in list(val)[:15]]
            p_list = []
            active_edges = []
            for idx_p, pname in enumerate(ptrs[:4]):
                pv = locs.get(pname)
                if isinstance(pv, int) and not isinstance(pv, bool) and 0 <= pv < len(nodes) and nodes[pv] is not None:
                    p_list.append({"name": pname, "index": pv, "tone": TONES[idx_p % len(TONES)]})
                    if pv > 0 and nodes[(pv - 1) // 2] is not None and pv not in active_edges:
                        active_edges.append(pv)
            item = {"kind": "tree", "label": var, "nodes": nodes, "show_indices": True}
            if p_list:
                item["pointers"] = p_list
            if active_edges:
                item["active_edges"] = active_edges[:2]
            out.append(item)
    return out

def snapshot_vars(locs):
    names = watch_vars if watch_vars else [
        k for k, v in locs.items()
        if not k.startswith("_") and k not in visual_var_names and is_scalar(v)
    ][:4]
    out = {}
    for name in names:
        if name in locs and is_scalar(locs[name]):
            out[name] = fmt_scalar(locs[name])
    return out

with open(script_path, "r", encoding="utf-8") as fh:
    full_source = fh.read()

script_dir = os.path.dirname(script_path)
if script_dir and script_dir not in sys.path:
    sys.path.insert(0, script_dir)

ns = {"__name__": "__codecard_trace__", "__file__": script_path}
code_obj = compile(full_source, script_path, "exec")

target_fn = None
line_start = 1
line_end = len(full_source.splitlines())
display_code = full_source

if fn_name:
    exec(code_obj, ns, ns)
    target_fn = ns.get(fn_name)
    if target_fn is None or not callable(target_fn):
        raise SystemExit(f"function '{fn_name}' not found or not callable in {script_path}")
    src_lines, start_no = inspect.getsourcelines(target_fn)
    line_start = int(start_no)
    line_end = line_start + len(src_lines) - 1
    display_code = "".join(src_lines)

events = []
pending = [None]
target_code = target_fn.__code__ if target_fn is not None else None

def flush_pending(locs, ret_note=None):
    if pending[0] is None:
        return
    ln = pending[0]
    pending[0] = None
    if not (line_start <= ln <= line_end):
        return
    if len(events) >= max_events:
        return
    step = {"line": ln}
    vmap = snapshot_vars(locs)
    if vmap:
        step["vars"] = vmap
    vis = build_visuals(locs)
    if vis:
        step["visual"] = vis
    if ret_note:
        step["note"] = ret_note
    events.append(step)

def tracer(frame, event, arg):
    if os.path.abspath(frame.f_code.co_filename) != script_path:
        return None
    if target_code is not None and frame.f_code is not target_code:
        return None
    if event == "line":
        flush_pending(frame.f_locals)
        pending[0] = frame.f_lineno
    elif event == "return":
        note = None if arg is None else f"Return {fmt_scalar(arg)}"
        flush_pending(frame.f_locals, ret_note=note)
    return tracer

def parse_call_args(raw):
    if raw is None or not str(raw).strip():
        return [], {}
    text = str(raw).strip()
    try:
        parsed = json.loads(text)
    except Exception:
        parsed = ast.literal_eval(text)
    if isinstance(parsed, dict):
        return [], parsed
    if isinstance(parsed, (list, tuple)):
        return list(parsed), {}
    return [parsed], {}

sys.settrace(tracer)
try:
    if target_fn is not None:
        call_args, call_kwargs = parse_call_args(args_raw)
        target_fn(*call_args, **call_kwargs)
    else:
        ns["__name__"] = "__main__"
        exec(code_obj, ns, ns)
finally:
    sys.settrace(None)

rel_name = cfg.get("display_filename") or os.path.basename(script_path)
title = cfg.get("title") or (f"{fn_name}() Execution Trace" if fn_name else f"{os.path.basename(script_path)} Trace")
meta = {
    "kind": "meta",
    "filename": rel_name,
    "language": "python",
    "line_start": line_start,
    "title": title,
    "code": display_code,
}
print(json.dumps(meta, ensure_ascii=False))
for idx, st in enumerate(events):
    st["title"] = f"Step {idx + 1} · L{st['line']}"
    print(json.dumps(st, ensure_ascii=False))
"#;

/// Options shared between CLI `codecard trace record` and MCP `codecard_trace(action="record")`.
pub(crate) struct PythonRecordOptions {
  pub script: PathBuf,
  pub fn_name: Option<String>,
  pub args: Option<String>,
  pub watch: Vec<String>,
  pub visuals: Vec<String>,
  pub python_bin: Option<String>,
  pub title: Option<String>,
}

/// Runs the zero-instrumentation Python `sys.settrace` recorder on `opts.script`
/// and returns the raw `trace.jsonl` output.
pub(crate) fn record_python_trace(opts: &PythonRecordOptions) -> Result<String, String> {
  if !opts.script.is_file() {
    return Err(format!(
      "Python script '{}' does not exist",
      opts.script.display()
    ));
  }

  let python_bin = resolve_python_binary(opts.python_bin.as_deref())?;
  let display_filename = opts
    .script
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or("script.py")
    .to_string();

  let cfg = json!({
    "script": opts.script.display().to_string(),
    "display_filename": display_filename,
    "fn_name": opts.fn_name,
    "args": opts.args,
    "watch": opts.watch,
    "visuals": opts.visuals,
    "title": opts.title,
    "max_events": 4000,
  });

  let output = Command::new(&python_bin)
    .arg("-c")
    .arg(PYTHON_TRACE_HARNESS)
    .arg(cfg.to_string())
    .output()
    .map_err(|e| format!("failed to launch '{python_bin}': {e}"))?;

  if !output.status.success() {
    let stderr = String::from_utf8_lossy(&output.stderr);
    return Err(format!(
      "Python trace recording failed (exit {:?}): {}",
      output.status.code(),
      stderr.trim()
    ));
  }

  let trace_jsonl = String::from_utf8(output.stdout)
    .map_err(|e| format!("recorded trace output was not valid UTF-8: {e}"))?;
  if trace_jsonl.lines().count() < 2 {
    return Err(format!(
      "Python trace recorder captured 0 execution steps for '{}'; verify `--fn` and `--args` execute at least 2 lines",
      opts.script.display()
    ));
  }
  Ok(trace_jsonl)
}

fn resolve_python_binary(explicit: Option<&str>) -> Result<String, String> {
  if let Some(bin) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
    return Ok(bin.to_string());
  }
  for candidate in ["python3", "python"] {
    if Command::new(candidate)
      .arg("--version")
      .output()
      .is_ok_and(|out| out.status.success())
    {
      return Ok(candidate.to_string());
    }
  }
  Err("Python 3 interpreter not found (`python3` / `python`); install Python 3 or pass `--python <path>`".to_string())
}

fn run_trace_record(
  args: TraceRecordArgs,
  font_override: Option<&str>,
  theme_default: Option<ThemePreset>,
) -> Result<Option<String>, String> {
  let watch: Vec<String> = args
    .watch
    .as_deref()
    .map(|raw| {
      raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
    })
    .unwrap_or_default();

  let rec_opts = PythonRecordOptions {
    script: args.script.clone(),
    fn_name: args.fn_name.clone(),
    args: args.args.clone(),
    watch,
    visuals: args.visuals.clone(),
    python_bin: args.python.clone(),
    title: args.title.clone(),
  };
  let trace_jsonl = record_python_trace(&rec_opts)?;

  if let Some(ref trace_out) = args.emit_trace {
    write_file_creating_parents(trace_out, trace_jsonl.as_bytes())?;
  }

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

  let compile_opts = TraceCompileOptions {
    source_code: None,
    source_filename: None,
    language: None,
    line_start: None,
    slug: args.slug,
    title: args.title,
    subtitle: None,
    preset,
    theme: theme_default,
    backdrop,
    font_family: font_override.map(ToOwned::to_owned),
    max_steps: Some(args.max_steps.unwrap_or(8).max(2)),
    // Always deduplicate identical consecutive snapshots during auto-recording to avoid REDUNDANT_STEP.
    dedup: true,
    with_cover: args.with_cover,
    step_duration_ms: args.step_duration_ms,
  };
  let _ = args.dedup;

  let compiled: TraceCompileResult = compile_trace_jsonl(&trace_jsonl, &compile_opts)
    .map_err(|e| format!("recorded trace compile failed: {e}"))?;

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
      let payload: Value = json!({
        "ok": true,
        "script": args.script.display().to_string(),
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
      "recorded {} -> {} ({} raw -> {} emitted step(s), {} semantic anchor(s), {} auto-diff highlight(s))",
      args.script.display(),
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
      "script": args.script.display().to_string(),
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

  #[test]
  fn cli_trace_record_captures_real_python_algorithm_and_passes_strict_verify_render() {
    if resolve_python_binary(None).is_err() {
      return;
    }
    let tmp = std::env::temp_dir().join(format!("codecard-cli-pyrec-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    let py_path = tmp.join("bsearch_algo.py");
    let py_src = "\
def binary_search(nums, target):
  lo, hi = 0, len(nums) - 1
  while lo <= hi:
    mid = (lo + hi) // 2
    if nums[mid] == target:
      return mid
    if nums[mid] < target:
      lo = mid + 1
    else:
      hi = mid - 1
  return -1
";
    fs::write(&py_path, py_src).expect("write py");
    let out_yaml = tmp.join("bsearch.codecard.yaml");
    let raw_trace = tmp.join("raw.trace.jsonl");

    let summary = run_trace(
      TraceCommand::Record(Box::new(TraceRecordArgs {
        script: py_path.clone(),
        fn_name: Some("binary_search".to_string()),
        args: Some("[[1, 3, 5, 7, 9, 11], 7]".to_string()),
        watch: Some("lo,mid,hi".to_string()),
        visuals: vec!["array:nums(lo,mid,hi)".to_string()],
        python: None,
        emit_trace: Some(raw_trace.clone()),
        slug: Some("py-rec-bsearch".to_string()),
        title: Some("Binary Search · Auto-Recorded Python Trace".to_string()),
        preset: Some("ppt-16x9".to_string()),
        backdrop: Some("midnight".to_string()),
        max_steps: Some(6),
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
    .expect("trace record ok")
    .expect("summary");
    assert!(summary.contains("emitted step(s)"), "unexpected: {summary}");
    assert!(raw_trace.is_file(), "expected raw trace.jsonl emitted");

    // Verify zero modification of original Python source file!
    assert_eq!(fs::read_to_string(&py_path).expect("re-read py"), py_src);

    // Verify compiled IR passes all 24 strict gates + --verify-render + --source-root!
    let compiled_raw = fs::read_to_string(&out_yaml).expect("read yaml");
    let mut engine = TextEngine::with_default_fonts();
    let report =
      codecard_core::lint::validate_source_with_options(&compiled_raw, &mut engine, true);
    assert!(
      report.is_strict_ok(),
      "auto-recorded IR must pass strict + verify-render: {:?}",
      report.diagnostics
    );

    let doc = Document::from_yaml(&compiled_raw).expect("parse recorded yaml");
    let src_diags = crate::validate::verify_document_against_source_root(&doc, &tmp);
    assert!(
      src_diags.is_empty(),
      "auto-recorded IR must match real Python file under --source-root: {src_diags:?}"
    );

    let _ = fs::remove_dir_all(&tmp);
  }
}
