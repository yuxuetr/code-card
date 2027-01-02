//! CLI subcommands for real execution-trace compilation (`codecard trace import|record|schema`).

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::{Args, Subcommand, ValueEnum};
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
  /// Zero-instrumentation Python (`sys.settrace`), Node.js JS/TS (`inspector`), or stdio DAP (`--dap-cmd`) recorder -> verified `.codecard.yaml`.
  Record(Box<TraceRecordArgs>),
  /// Prints the `trace.jsonl` specification and 10-line Python / JS / Rust emitter snippets.
  Schema {
    /// Emit pure JSON specification (default prints a concise human-readable guide + snippets).
    #[arg(long)]
    json: bool,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub(crate) enum TraceRuntimeArg {
  /// Auto-detect recorder runtime (`--dap-cmd` -> dap; `.py` -> python; `.js`/`.mjs`/`.cjs`/`.ts`/`.mts`/`.cts` -> node).
  #[default]
  Auto,
  /// Force Python stdlib `sys.settrace` recorder.
  Python,
  /// Force Node.js `worker_threads` + V8 `inspector` recorder (supports JS & native TS on Node 22.6+/24+).
  Node,
  /// Force standard stdio Debug Adapter Protocol (DAP) recorder via `--dap-cmd` (Go `dlv dap`, Rust/C++ `lldb-dap`, ...).
  Dap,
}

impl TraceRuntimeArg {
  pub(crate) fn parse_str(raw: &str) -> Result<Self, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
      "" | "auto" => Ok(Self::Auto),
      "python" | "py" => Ok(Self::Python),
      "node" | "nodejs" | "js" | "ts" | "javascript" | "typescript" => Ok(Self::Node),
      "dap" => Ok(Self::Dap),
      other => Err(format!(
        "unknown trace runtime '{other}'; expected `auto`, `python`, `node`, or `dap`"
      )),
    }
  }
}

#[derive(Debug, Args)]
pub(crate) struct TraceRecordArgs {
  /// Target source file (`.py`, `.js`/`.ts`, or any language when paired with `--dap-cmd`) executed unmodified.
  pub script: PathBuf,
  /// Recorder runtime (`auto`, `python`, `node`, or `dap`; defaults to `--dap-cmd` or extension auto-detection).
  #[arg(long, value_enum, default_value_t = TraceRuntimeArg::Auto)]
  pub runtime: TraceRuntimeArg,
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
  /// Node.js runtime executable (auto-detects `node` if omitted).
  #[arg(long)]
  pub node: Option<String>,
  /// Standard stdio DAP adapter command line (e.g. `lldb-dap`, `dlv dap`, `python3 -m debugpy.adapter`).
  #[arg(long = "dap-cmd")]
  pub dap_cmd: Option<String>,
  /// Executable/program path passed to DAP `launch.program` (defaults to `<script>` if omitted).
  #[arg(long = "dap-program")]
  pub dap_program: Option<PathBuf>,
  /// Optional JSON object merged into DAP `launch` arguments (e.g. `'{"mode":"debug"}'`).
  #[arg(long = "dap-launch-json")]
  pub dap_launch_json: Option<String>,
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
         Import: `codecard trace import trace.jsonl --source algo.py --dedup -o algo.codecard.yaml`\n\
         Zero-Instrumentation Record:\n\
           Python : `codecard trace record algo.py --fn bsearch --args '[[1,3,5,7],7]' --visual 'array:nums(lo,mid,hi)' -o algo.codecard.yaml`\n\
           JS / TS: `codecard trace record algo.ts --fn bsearch --args '[[1,3,5,7],7]' --visual 'array:nums(lo,mid,hi)' -o algo.codecard.yaml`\n\
           DAP    : `codecard trace record main.go --dap-cmd 'dlv dap' --dap-program ./main --fn bsearch --visual 'array:nums(lo,mid,hi)' -o algo.codecard.yaml`\n"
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

/// Zero-dependency, zero-port Node.js stdlib (`worker_threads` + `inspector.Session.connectToMainThread()`)
/// recorder harness for JavaScript (`.js`/`.mjs`/`.cjs`) and TypeScript (`.ts`/`.mts`/`.cts`).
/// Captures post-execution local snapshots and structured visual widgets without modifying
/// a single byte of the user's source file or opening any TCP port.
const NODE_TRACE_HARNESS: &str = r#"
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const modBuiltin = require("node:module");
const { pathToFileURL } = require("node:url");
const { Worker } = require("node:worker_threads");

const cfg = JSON.parse(process.env.CODECARD_TRACE_CFG || "{}");
const rawScriptPath = path.resolve(cfg.script);
const scriptPath = fs.existsSync(rawScriptPath) ? fs.realpathSync(rawScriptPath) : rawScriptPath;
const scriptUrl = pathToFileURL(scriptPath).href;
const ext = path.extname(scriptPath).toLowerCase();
const isTs = ext === ".ts" || ext === ".mts" || ext === ".cts";
const language = isTs ? "typescript" : "javascript";
const fnName = cfg.fn_name || null;
const fullSource = fs.readFileSync(scriptPath, "utf8");
const allLines = fullSource.split(/\r?\n/);
const effectiveLineCount =
  allLines.length > 0 && allLines[allLines.length - 1] === ""
    ? allLines.length - 1
    : allLines.length;

function escapeRegex(s) {
  return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function extractFunctionSlice(src, name) {
  const lines = src.split(/\r?\n/);
  const escaped = escapeRegex(name);
  const fnRe = new RegExp(
    `^\\s*(?:export\\s+(?:default\\s+)?)?(?:async\\s+)?function\\s*\\*?\\s*${escaped}\\b`
  );
  const varRe = new RegExp(
    `^\\s*(?:export\\s+)?(?:const|let|var)\\s+${escaped}\\b[^=]*=`
  );
  let startIdx = -1;
  for (let i = 0; i < lines.length; i++) {
    if (fnRe.test(lines[i]) || varRe.test(lines[i])) {
      startIdx = i;
      break;
    }
  }
  if (startIdx < 0) {
    return {
      lineStart: 1,
      lineEnd: Math.max(1, effectiveLineCount),
      code: src,
    };
  }

  let depth = 0;
  let sawBrace = false;
  let inSingle = false;
  let inDouble = false;
  let inTemplate = false;
  let inBlockComment = false;
  let endIdx = startIdx;

  for (let i = startIdx; i < lines.length; i++) {
    const line = lines[i];
    let inLineComment = false;
    for (let j = 0; j < line.length; j++) {
      const ch = line[j];
      const next = j + 1 < line.length ? line[j + 1] : "";
      if (inLineComment) break;
      if (inBlockComment) {
        if (ch === "*" && next === "/") {
          inBlockComment = false;
          j++;
        }
        continue;
      }
      if (inSingle) {
        if (ch === "\\") { j++; continue; }
        if (ch === "'") inSingle = false;
        continue;
      }
      if (inDouble) {
        if (ch === "\\") { j++; continue; }
        if (ch === '"') inDouble = false;
        continue;
      }
      if (inTemplate) {
        if (ch === "\\") { j++; continue; }
        if (ch === "`") inTemplate = false;
        continue;
      }
      if (ch === "/" && next === "/") { inLineComment = true; break; }
      if (ch === "/" && next === "*") { inBlockComment = true; j++; continue; }
      if (ch === "'") { inSingle = true; continue; }
      if (ch === '"') { inDouble = true; continue; }
      if (ch === "`") { inTemplate = true; continue; }
      if (ch === "{") { depth++; sawBrace = true; }
      else if (ch === "}") { depth--; }
    }
    endIdx = i;
    if (sawBrace && depth <= 0) break;
    if (!sawBrace && line.trimEnd().endsWith(";")) break;
  }

  const sliced = lines.slice(startIdx, endIdx + 1).join("\n") + "\n";
  return {
    lineStart: startIdx + 1,
    lineEnd: endIdx + 1,
    code: sliced,
  };
}

const slice = fnName
  ? extractFunctionSlice(fullSource, fnName)
  : { lineStart: 1, lineEnd: Math.max(1, effectiveLineCount), code: fullSource };

function parseCallArgs(raw) {
  if (raw == null || !String(raw).trim()) return [];
  const parsed = JSON.parse(String(raw).trim());
  return Array.isArray(parsed) ? parsed : [parsed];
}

const WORKER_CODE = String.raw`
const inspector = require("node:inspector");
const { parentPort, workerData } = require("node:worker_threads");

const {
  scriptPath,
  scriptUrl,
  fnName,
  lineStart,
  lineEnd,
  watchVars,
  visualSpecs,
  maxEvents,
} = workerData;

const TONES = ["info", "accent", "warning", "success"];

function parseVisualSpec(raw) {
  const idx = raw.indexOf(":");
  if (idx < 0) {
    throw new Error("invalid --visual spec '" + raw + "'; expected kind:var or kind:var(p1,p2)");
  }
  const kind = raw.slice(0, idx).trim().toLowerCase();
  if (!["array", "matrix", "stack", "queue", "map", "list", "tree"].includes(kind)) {
    throw new Error("unsupported visual kind '" + kind + "' in '" + raw + "'");
  }
  let rest = raw.slice(idx + 1).trim();
  let ptrs = [];
  const open = rest.indexOf("(");
  if (open >= 0 && rest.endsWith(")")) {
    ptrs = rest.slice(open + 1, -1).split(",").map((s) => s.trim()).filter(Boolean);
    rest = rest.slice(0, open).trim();
  }
  if (!rest) throw new Error("missing variable name in --visual spec '" + raw + "'");
  return { kind, varName: rest, ptrs };
}

const parsedVisuals = (visualSpecs || []).map(parseVisualSpec);
const visualVarNames = new Set(parsedVisuals.map((v) => v.varName));

const session = new inspector.Session();
session.connectToMainThread();
const post = (method, params = {}) =>
  new Promise((resolve, reject) => {
    session.post(method, params, (err, res) => (err ? reject(err) : resolve(res)));
  });

const scriptIdToUrl = new Map();
const events = [];
let pendingLine = null;
let lastSnap = { scalars: {}, rawNums: {}, visuals: [] };
let finished = false;

function matchesScript(url) {
  if (!url) return false;
  return url === scriptUrl || url === scriptPath;
}

function isRemoteScalar(val) {
  if (!val) return false;
  return (
    val.type === "number" ||
    val.type === "boolean" ||
    val.type === "bigint" ||
    val.type === "string"
  );
}

function fmtRemoteScalar(val) {
  if (!val) return "null";
  if (val.type === "boolean") return val.value ? "true" : "false";
  if (val.type === "number") {
    if (val.unserializableValue) return String(val.unserializableValue);
    if (Number.isInteger(val.value)) return String(val.value);
    return String(Number(val.value.toPrecision(4)));
  }
  if (val.type === "bigint") {
    return String(val.unserializableValue || val.description || "0").replace(/n$/, "");
  }
  if (val.type === "string") {
    const s = String(val.value);
    return s.length <= 24 ? s : s.slice(0, 21) + "...";
  }
  if (val.type === "object" && val.subtype === "null") return "null";
  if (val.description) {
    const s = String(val.description);
    return s.length <= 24 ? s : s.slice(0, 21) + "...";
  }
  return String(val.type);
}

async function readArrayElements(objectId, limit, allowNull) {
  const res = await post("Runtime.getProperties", {
    objectId,
    ownProperties: true,
    accessorPropertiesOnly: false,
  });
  const indexed = [];
  for (const prop of res.result || []) {
    if (/^\d+$/.test(prop.name)) {
      indexed.push([Number(prop.name), prop.value]);
    }
  }
  indexed.sort((a, b) => a[0] - b[0]);
  const out = [];
  for (const [, val] of indexed.slice(0, limit)) {
    if (!val || val.type === "undefined" || (val.type === "object" && val.subtype === "null")) {
      out.push(allowNull ? null : "null");
    } else {
      out.push(fmtRemoteScalar(val));
    }
  }
  return out;
}

async function readSetElements(objectId, limit) {
  const res = await post("Runtime.getProperties", { objectId, ownProperties: true });
  const entriesProp = (res.internalProperties || []).find((p) => p.name === "[[Entries]]");
  if (!entriesProp || !entriesProp.value || !entriesProp.value.objectId) return [];
  const itemsRes = await post("Runtime.getProperties", {
    objectId: entriesProp.value.objectId,
    ownProperties: true,
  });
  const out = [];
  for (const item of (itemsRes.result || []).filter((p) => /^\d+$/.test(p.name)).slice(0, limit)) {
    if (!item.value || !item.value.objectId) continue;
    const entryProps = await post("Runtime.getProperties", {
      objectId: item.value.objectId,
      ownProperties: true,
    });
    const valProp = (entryProps.result || []).find((p) => p.name === "value");
    if (valProp && valProp.value) out.push(fmtRemoteScalar(valProp.value));
  }
  return out;
}

async function readMatrixRows(objectId) {
  const res = await post("Runtime.getProperties", { objectId, ownProperties: true });
  const rowEntries = (res.result || [])
    .filter((p) => /^\d+$/.test(p.name))
    .sort((a, b) => Number(a.name) - Number(b.name))
    .slice(0, 8);
  const rows = [];
  for (const r of rowEntries) {
    if (!r.value || r.value.subtype !== "array" || !r.value.objectId) return null;
    rows.push(await readArrayElements(r.value.objectId, 10, false));
  }
  return rows.length > 0 ? rows : null;
}

async function readMapEntries(remoteObj) {
  const objectId = remoteObj.objectId;
  if (!objectId) return null;
  if (remoteObj.subtype === "map") {
    const res = await post("Runtime.getProperties", { objectId, ownProperties: true });
    const entriesProp = (res.internalProperties || []).find((p) => p.name === "[[Entries]]");
    if (!entriesProp || !entriesProp.value || !entriesProp.value.objectId) return [];
    const itemsRes = await post("Runtime.getProperties", {
      objectId: entriesProp.value.objectId,
      ownProperties: true,
    });
    const entries = [];
    for (const item of (itemsRes.result || []).filter((p) => /^\d+$/.test(p.name)).slice(0, 12)) {
      if (!item.value || !item.value.objectId) continue;
      const entryProps = await post("Runtime.getProperties", {
        objectId: item.value.objectId,
        ownProperties: true,
      });
      const k = (entryProps.result || []).find((p) => p.name === "key");
      const v = (entryProps.result || []).find((p) => p.name === "value");
      if (k && v) {
        entries.push({ key: fmtRemoteScalar(k.value), value: fmtRemoteScalar(v.value) });
      }
    }
    return entries;
  }
  if (remoteObj.type === "object" && !remoteObj.subtype) {
    const res = await post("Runtime.getProperties", { objectId, ownProperties: true });
    const entries = [];
    for (const p of (res.result || []).filter((p) => p.enumerable && p.value).slice(0, 12)) {
      entries.push({ key: p.name, value: fmtRemoteScalar(p.value) });
    }
    return entries;
  }
  return null;
}

async function captureFrameSnapshot(frame) {
  const seen = new Map();
  const allowedTypes = new Set(["block", "local", "closure", "script", "module"]);
  for (const scope of frame.scopeChain || []) {
    if (!allowedTypes.has(scope.type) || !scope.object || !scope.object.objectId) continue;
    let res;
    try {
      res = await post("Runtime.getProperties", {
        objectId: scope.object.objectId,
        ownProperties: true,
        accessorPropertiesOnly: false,
      });
    } catch {
      continue;
    }
    for (const prop of res.result || []) {
      if (!prop.name || seen.has(prop.name)) continue;
      if (!prop.value || prop.value.type === "undefined") continue;
      if (prop.name === "this" || prop.name === "arguments") continue;
      seen.set(prop.name, prop.value);
    }
  }

  const scalars = {};
  const rawNums = {};
  for (const [name, val] of seen.entries()) {
    if (isRemoteScalar(val)) {
      scalars[name] = fmtRemoteScalar(val);
      if (val.type === "number" && Number.isInteger(val.value)) {
        rawNums[name] = val.value;
      }
    }
  }

  const visuals = [];
  for (const spec of parsedVisuals) {
    const remote = seen.get(spec.varName);
    if (!remote || remote.type !== "object" || !remote.objectId) continue;
    const { kind, varName, ptrs } = spec;
    try {
      if (kind === "array" && (remote.subtype === "array" || remote.subtype === "set")) {
        const values =
          remote.subtype === "set"
            ? await readSetElements(remote.objectId, 16)
            : await readArrayElements(remote.objectId, 16, false);
        const pList = [];
        ptrs.slice(0, 6).forEach((pname, idxP) => {
          const pv = rawNums[pname];
          if (Number.isInteger(pv) && pv >= 0 && pv < values.length) {
            pList.push({ name: pname, index: pv, tone: TONES[idxP % TONES.length] });
          }
        });
        const item = { kind: "array", label: varName, values, show_indices: true };
        if (pList.length > 0) item.pointers = pList;
        visuals.push(item);
      } else if (kind === "matrix" && remote.subtype === "array") {
        const rows = await readMatrixRows(remote.objectId);
        if (rows) {
          const item = { kind: "matrix", label: varName, rows };
          if (ptrs.length >= 2) {
            const ri = rawNums[ptrs[0]];
            const ci = rawNums[ptrs[1]];
            if (
              Number.isInteger(ri) &&
              Number.isInteger(ci) &&
              ri >= 0 &&
              ri < rows.length &&
              ci >= 0 &&
              ci < rows[ri].length
            ) {
              item.active = { row: ri, col: ci };
            }
          }
          visuals.push(item);
        }
      } else if ((kind === "stack" || kind === "queue") && (remote.subtype === "array" || remote.subtype === "set")) {
        const items =
          remote.subtype === "set"
            ? await readSetElements(remote.objectId, 12)
            : await readArrayElements(remote.objectId, 12, false);
        visuals.push({ kind, label: varName, items });
      } else if (kind === "map") {
        const entries = await readMapEntries(remote);
        if (entries) visuals.push({ kind: "map", label: varName, entries });
      } else if (kind === "list" && remote.subtype === "array") {
        const nodes = await readArrayElements(remote.objectId, 10, false);
        const pList = [];
        ptrs.slice(0, 4).forEach((pname, idxP) => {
          const pv = rawNums[pname];
          if (Number.isInteger(pv) && pv >= 0 && pv < nodes.length) {
            pList.push({ name: pname, index: pv, tone: TONES[idxP % TONES.length] });
          }
        });
        const item = { kind: "list", label: varName, nodes, show_null: true };
        if (pList.length > 0) item.pointers = pList;
        visuals.push(item);
      } else if (kind === "tree" && remote.subtype === "array") {
        const nodes = await readArrayElements(remote.objectId, 15, true);
        const pList = [];
        const activeEdges = [];
        ptrs.slice(0, 4).forEach((pname, idxP) => {
          const pv = rawNums[pname];
          if (Number.isInteger(pv) && pv >= 0 && pv < nodes.length && nodes[pv] !== null) {
            pList.push({ name: pname, index: pv, tone: TONES[idxP % TONES.length] });
            const parentIdx = Math.floor((pv - 1) / 2);
            if (pv > 0 && nodes[parentIdx] !== null && !activeEdges.includes(pv)) {
              activeEdges.push(pv);
            }
          }
        });
        const item = { kind: "tree", label: varName, nodes, show_indices: true };
        if (pList.length > 0) item.pointers = pList;
        if (activeEdges.length > 0) item.active_edges = activeEdges.slice(0, 2);
        visuals.push(item);
      }
    } catch {
      // Ignore transient object inspection errors while variable is mid-init.
    }
  }

  return { scalars, rawNums, visuals };
}

function pickVars(scalars) {
  const names =
    watchVars && watchVars.length > 0
      ? watchVars
      : Object.keys(scalars)
          .filter((k) => !k.startsWith("_") && !visualVarNames.has(k) && k !== fnName)
          .slice(0, 4);
  const out = {};
  for (const name of names) {
    if (Object.prototype.hasOwnProperty.call(scalars, name)) {
      out[name] = scalars[name];
    }
  }
  return out;
}

function flushPending(snap, retNote) {
  if (pendingLine === null) return;
  const ln = pendingLine;
  pendingLine = null;
  if (ln < lineStart || ln > lineEnd) return;
  if (events.length >= maxEvents) return;
  const step = { line: ln };
  const vmap = pickVars(snap.scalars);
  if (Object.keys(vmap).length > 0) step.vars = vmap;
  if (snap.visuals && snap.visuals.length > 0) step.visual = snap.visuals;
  if (retNote) step.note = retNote;
  events.push(step);
}

session.on("Debugger.scriptParsed", (ev) => {
  if (ev && ev.params && ev.params.scriptId && ev.params.url) {
    scriptIdToUrl.set(ev.params.scriptId, ev.params.url);
  }
});

let pauseChain = Promise.resolve();

session.on("Debugger.paused", (ev) => {
  pauseChain = pauseChain.then(async () => {
    try {
      if (finished || events.length >= maxEvents) {
        await post("Debugger.resume");
        return;
      }
      const frames = (ev.params && ev.params.callFrames) || [];
      if (frames.length === 0) {
        await post("Debugger.resume");
        return;
      }
      const top = frames[0];
      const frameUrl = top.url || scriptIdToUrl.get(top.location && top.location.scriptId) || "";
      const line = (top.location ? top.location.lineNumber : -1) + 1;
      const inTarget = matchesScript(frameUrl) && line >= lineStart && line <= lineEnd;

      if (!inTarget) {
        if (pendingLine !== null) {
          flushPending(lastSnap, null);
        }
        await post("Debugger.resume");
        return;
      }

      const snap = await captureFrameSnapshot(top);
      lastSnap = snap;

      if (top.returnValue !== undefined) {
        const retNote =
          top.returnValue && top.returnValue.type !== "undefined"
            ? "Return " + fmtRemoteScalar(top.returnValue)
            : null;
        flushPending(snap, retNote);
        const hasOuterTarget = frames.slice(1).some((f) => {
          const u = f.url || scriptIdToUrl.get(f.location && f.location.scriptId) || "";
          const l = (f.location ? f.location.lineNumber : -1) + 1;
          return matchesScript(u) && l >= lineStart && l <= lineEnd;
        });
        await post(hasOuterTarget ? "Debugger.stepOver" : "Debugger.resume");
        return;
      }

      if (pendingLine !== null) {
        flushPending(snap, null);
      }
      pendingLine = line;
      await post("Debugger.stepOver");
    } catch {
      try { await post("Debugger.resume"); } catch {}
    }
  });
});

parentPort.on("message", (msg) => {
  if (msg && msg.type === "finish") {
    finished = true;
    pauseChain = pauseChain.then(async () => {
      if (pendingLine !== null) {
        flushPending(lastSnap, null);
      }
      try { await post("Debugger.disable"); } catch {}
      try { await post("Runtime.disable"); } catch {}
      try { session.disconnect(); } catch {}
      parentPort.postMessage({ type: "events", events });
      parentPort.close();
    });
  }
});

(async () => {
  await post("Debugger.enable");
  await post("Runtime.enable");
  const bpLine =
    fnName && lineEnd > lineStart ? lineStart : Math.max(0, lineStart - 1);
  try { await post("Debugger.setBreakpointByUrl", { lineNumber: bpLine, url: scriptUrl }); } catch {}
  try { await post("Debugger.setBreakpointByUrl", { lineNumber: bpLine, url: scriptPath }); } catch {}
  parentPort.postMessage({ type: "ready" });
})().catch((err) => {
  try { session.disconnect(); } catch {}
  parentPort.postMessage({ type: "error", message: String(err && err.stack ? err.stack : err) });
  parentPort.close();
});
`;

async function resolveTargetFunction() {
  let mod = null;
  try {
    mod = await import(scriptUrl);
  } catch {
    mod = null;
  }
  if (mod) {
    if (typeof mod[fnName] === "function") return mod[fnName];
    if (mod.default && typeof mod.default === "object" && typeof mod.default[fnName] === "function") {
      return mod.default[fnName];
    }
    if (typeof mod.default === "function" && (!mod.default.name || mod.default.name === fnName)) {
      return mod.default;
    }
  }
  if (typeof globalThis[fnName] === "function") return globalThis[fnName];

  let runnable = fullSource;
  if (isTs) {
    if (typeof modBuiltin.stripTypeScriptTypes === "function") {
      runnable = modBuiltin.stripTypeScriptTypes(fullSource, { mode: "strip" });
    } else {
      throw new Error(
        `function '${fnName}' is not exported in '${scriptPath}' and this Node.js version lacks module.stripTypeScriptTypes; export '${fnName}' or upgrade to Node 22.13+/24+`
      );
    }
  }
  const wrapped =
    runnable +
    `\n;globalThis.__codecard_target_fn = (typeof ${fnName} === "function" ? ${fnName} : undefined);`;
  const script = new vm.Script(wrapped, { filename: scriptPath });
  script.runInThisContext();
  const candidate = globalThis.__codecard_target_fn;
  delete globalThis.__codecard_target_fn;
  if (typeof candidate === "function") return candidate;
  throw new Error(`function '${fnName}' not found or not callable in ${scriptPath}`);
}

(async () => {
  // Redirect user console.log away from stdout just in case.
  console.log = (...a) => {
    process.stderr.write(a.map(String).join(" ") + "\n");
  };

  let targetFn = null;
  if (fnName) {
    targetFn = await resolveTargetFunction();
  }

  const worker = new Worker(WORKER_CODE, {
    eval: true,
    workerData: {
      scriptPath,
      scriptUrl,
      fnName,
      lineStart: slice.lineStart,
      lineEnd: slice.lineEnd,
      watchVars: (cfg.watch || []).map((s) => String(s).trim()).filter(Boolean),
      visualSpecs: cfg.visuals || [],
      maxEvents: Number(cfg.max_events || 4000),
    },
  });

  const workerExited = new Promise((resolveExit) => {
    worker.once("exit", () => resolveExit());
  });

  const events = await new Promise((resolve, reject) => {
    worker.on("error", reject);
    worker.on("message", async (msg) => {
      if (msg && msg.type === "error") {
        reject(new Error(msg.message));
        return;
      }
      if (msg && msg.type === "ready") {
        try {
          if (targetFn) {
            const callArgs = parseCallArgs(cfg.args);
            const res = targetFn(...callArgs);
            if (res && typeof res.then === "function") await res;
          } else {
            await import(scriptUrl);
          }
          worker.postMessage({ type: "finish" });
        } catch (err) {
          worker.terminate().catch(() => {});
          reject(err);
        }
      } else if (msg && msg.type === "events") {
        resolve(msg.events || []);
      }
    });
  });

  const exitGuard = setTimeout(() => {
    worker.terminate().catch(() => {});
  }, 2000);
  if (typeof exitGuard.unref === "function") exitGuard.unref();
  await workerExited;
  clearTimeout(exitGuard);

  const relName = cfg.display_filename || path.basename(scriptPath);
  const title =
    cfg.title ||
    (fnName ? `${fnName}() Execution Trace` : `${path.basename(scriptPath)} Trace`);
  const meta = {
    kind: "meta",
    filename: relName,
    language,
    line_start: slice.lineStart,
    title,
    code: slice.code,
  };
  const linesOut = [JSON.stringify(meta)];
  events.forEach((st, idx) => {
    st.title = `Step ${idx + 1} · L${st.line}`;
    linesOut.push(JSON.stringify(st));
  });
  const payload = linesOut.join("\n") + "\n";
  if (cfg.out_file) {
    fs.writeFileSync(cfg.out_file, payload, "utf8");
  } else {
    process.stdout.write(payload);
  }
})().catch((err) => {
  process.stderr.write(String(err && err.stack ? err.stack : err) + "\n");
  process.exit(1);
});
"#;

/// Options shared between CLI `codecard trace record` and MCP `codecard_trace(action="record")`.
pub(crate) struct ScriptRecordOptions {
  pub script: PathBuf,
  pub runtime: TraceRuntimeArg,
  pub fn_name: Option<String>,
  pub args: Option<String>,
  pub watch: Vec<String>,
  pub visuals: Vec<String>,
  pub python_bin: Option<String>,
  pub node_bin: Option<String>,
  pub dap_cmd: Option<String>,
  pub dap_program: Option<PathBuf>,
  pub dap_launch_json: Option<String>,
  pub title: Option<String>,
}

/// Resolves `TraceRuntimeArg::Auto` from `--dap-cmd` or target script extension.
pub(crate) fn resolve_record_runtime(
  script: &Path,
  requested: TraceRuntimeArg,
  has_dap_cmd: bool,
) -> Result<TraceRuntimeArg, String> {
  match requested {
    TraceRuntimeArg::Python => Ok(TraceRuntimeArg::Python),
    TraceRuntimeArg::Node => Ok(TraceRuntimeArg::Node),
    TraceRuntimeArg::Dap => Ok(TraceRuntimeArg::Dap),
    TraceRuntimeArg::Auto => {
      if has_dap_cmd {
        return Ok(TraceRuntimeArg::Dap);
      }
      match script
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
      {
        Some("py" | "pyw") => Ok(TraceRuntimeArg::Python),
        Some("js" | "mjs" | "cjs" | "ts" | "mts" | "cts") => Ok(TraceRuntimeArg::Node),
        other => Err(format!(
          "cannot auto-detect trace recorder runtime for '{}' (extension: {}); supported extensions: .py, .js, .mjs, .cjs, .ts, .mts, .cts — or pass `--dap-cmd <adapter>` / `--runtime python|node|dap`",
          script.display(),
          other.unwrap_or("<none>")
        )),
      }
    }
  }
}

/// Dispatches zero-instrumentation trace recording to Python (`sys.settrace`),
/// Node.js (`worker_threads` + V8 `inspector`), or any standard stdio DAP adapter.
pub(crate) fn record_script_trace(opts: &ScriptRecordOptions) -> Result<String, String> {
  let has_dap_cmd = opts
    .dap_cmd
    .as_deref()
    .is_some_and(|s| !s.trim().is_empty());
  match resolve_record_runtime(&opts.script, opts.runtime, has_dap_cmd)? {
    TraceRuntimeArg::Python => record_python_trace(opts),
    TraceRuntimeArg::Node => record_node_trace(opts),
    TraceRuntimeArg::Dap => {
      let Some(dap_cmd) = opts
        .dap_cmd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
      else {
        return Err(
          "`--dap-cmd <adapter>` is required when using DAP trace recording (e.g. `--dap-cmd \"lldb-dap\"` or `--dap-cmd \"dlv dap\"`)"
            .to_string(),
        );
      };
      crate::dap::record_dap_trace(&crate::dap::DapRecordOptions {
        script: opts.script.clone(),
        dap_cmd: dap_cmd.to_string(),
        dap_program: opts.dap_program.clone(),
        dap_launch_json: opts.dap_launch_json.clone(),
        fn_name: opts.fn_name.clone(),
        args: opts.args.clone(),
        watch: opts.watch.clone(),
        visuals: opts.visuals.clone(),
        title: opts.title.clone(),
      })
    }
    TraceRuntimeArg::Auto => {
      // `resolve_record_runtime` always resolves `Auto` to a concrete runtime.
      unreachable!("resolve_record_runtime never returns Auto")
    }
  }
}

/// Runs the zero-instrumentation Python `sys.settrace` recorder on `opts.script`
/// and returns the raw `trace.jsonl` output.
pub(crate) fn record_python_trace(opts: &ScriptRecordOptions) -> Result<String, String> {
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

/// Runs the zero-port, zero-dependency Node.js `worker_threads` + V8 `inspector`
/// recorder on `opts.script` (`.js`/`.mjs`/`.cjs`/`.ts`/`.mts`/`.cts`) and returns
/// the raw `trace.jsonl` output.
pub(crate) fn record_node_trace(opts: &ScriptRecordOptions) -> Result<String, String> {
  if !opts.script.is_file() {
    return Err(format!(
      "JavaScript/TypeScript script '{}' does not exist",
      opts.script.display()
    ));
  }

  let node_bin = resolve_node_binary(opts.node_bin.as_deref())?;
  let display_filename = opts
    .script
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or("script.js")
    .to_string();

  let unique_id = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map(|d| d.as_nanos())
    .unwrap_or(0);
  let out_file = std::env::temp_dir().join(format!(
    "codecard-node-trace-{}-{unique_id}.jsonl",
    std::process::id()
  ));

  let cfg = json!({
    "script": opts.script.display().to_string(),
    "display_filename": display_filename,
    "fn_name": opts.fn_name,
    "args": opts.args,
    "watch": opts.watch,
    "visuals": opts.visuals,
    "title": opts.title,
    "max_events": 4000,
    "out_file": out_file.display().to_string(),
  });

  let output = Command::new(&node_bin)
    .env("CODECARD_TRACE_CFG", cfg.to_string())
    .arg("-e")
    .arg(NODE_TRACE_HARNESS)
    .output()
    .map_err(|e| format!("failed to launch '{node_bin}': {e}"))?;

  let trace_read = fs::read_to_string(&out_file);
  let _ = fs::remove_file(&out_file);

  if !output.status.success() {
    let stderr = String::from_utf8_lossy(&output.stderr);
    #[cfg(unix)]
    let status_desc = {
      use std::os::unix::process::ExitStatusExt;
      match (output.status.code(), output.status.signal()) {
        (Some(code), _) => format!("exit {code}"),
        (None, Some(sig)) => format!("signal {sig}"),
        (None, None) => "exit None".to_string(),
      }
    };
    #[cfg(not(unix))]
    let status_desc = format!("exit {:?}", output.status.code());
    return Err(format!(
      "Node.js trace recording failed ({status_desc}): {}",
      stderr.trim()
    ));
  }

  let trace_jsonl = trace_read.map_err(|e| {
    let stderr = String::from_utf8_lossy(&output.stderr);
    format!(
      "Node.js trace recorder produced no trace output ({e}); stderr: {}",
      stderr.trim()
    )
  })?;
  if trace_jsonl.lines().count() < 2 {
    return Err(format!(
      "Node.js trace recorder captured 0 execution steps for '{}'; verify `--fn` and `--args` execute at least 2 lines",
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

fn resolve_node_binary(explicit: Option<&str>) -> Result<String, String> {
  if let Some(bin) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
    return Ok(bin.to_string());
  }
  if Command::new("node")
    .arg("--version")
    .output()
    .is_ok_and(|out| out.status.success())
  {
    return Ok("node".to_string());
  }
  Err(
    "Node.js runtime not found (`node`); install Node.js 20+ (22.6+/24+ for native .ts) or pass `--node <path>`"
      .to_string(),
  )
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

  let rec_opts = ScriptRecordOptions {
    script: args.script.clone(),
    runtime: args.runtime,
    fn_name: args.fn_name.clone(),
    args: args.args.clone(),
    watch,
    visuals: args.visuals.clone(),
    python_bin: args.python.clone(),
    node_bin: args.node.clone(),
    dap_cmd: args.dap_cmd.clone(),
    dap_program: args.dap_program.clone(),
    dap_launch_json: args.dap_launch_json.clone(),
    title: args.title.clone(),
  };
  let trace_jsonl = record_script_trace(&rec_opts)?;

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
        runtime: TraceRuntimeArg::Auto,
        fn_name: Some("binary_search".to_string()),
        args: Some("[[1, 3, 5, 7, 9, 11], 7]".to_string()),
        watch: Some("lo,mid,hi".to_string()),
        visuals: vec!["array:nums(lo,mid,hi)".to_string()],
        python: None,
        node: None,
        dap_cmd: None,
        dap_program: None,
        dap_launch_json: None,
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

  #[test]
  fn cli_trace_record_captures_real_js_and_ts_algorithms_and_passes_strict_verify_render() {
    if resolve_node_binary(None).is_err() {
      return;
    }
    let tmp = std::env::temp_dir().join(format!("codecard-cli-noderec-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    // 1. Plain unexported JS function with Map + Array visual widgets + user console.log noise.
    let js_path = tmp.join("two_sum.js");
    let js_src = "\
function twoSum(nums, target) {
  const seen = new Map();
  for (let i = 0; i < nums.length; i++) {
    const need = target - nums[i];
    if (seen.has(need)) {
      return [seen.get(need), i];
    }
    seen.set(nums[i], i);
  }
  return [];
}
";
    fs::write(&js_path, js_src).expect("write js");
    let out_js_yaml = tmp.join("two_sum.codecard.yaml");
    let raw_js_trace = tmp.join("two_sum.trace.jsonl");

    let js_summary = run_trace(
      TraceCommand::Record(Box::new(TraceRecordArgs {
        script: js_path.clone(),
        runtime: TraceRuntimeArg::Auto,
        fn_name: Some("twoSum".to_string()),
        args: Some("[[2, 7, 11, 15], 9]".to_string()),
        watch: Some("i,need".to_string()),
        visuals: vec!["array:nums(i)".to_string(), "map:seen".to_string()],
        python: None,
        node: None,
        dap_cmd: None,
        dap_program: None,
        dap_launch_json: None,
        emit_trace: Some(raw_js_trace.clone()),
        slug: Some("js-rec-two-sum".to_string()),
        title: Some("Two Sum · Auto-Recorded JS Trace".to_string()),
        preset: Some("ppt-16x9".to_string()),
        backdrop: Some("midnight".to_string()),
        max_steps: Some(6),
        dedup: true,
        with_cover: false,
        step_duration_ms: None,
        format: IrFormatArg::Yaml,
        output: Some(out_js_yaml.clone()),
        json: false,
      })),
      None,
      None,
    )
    .expect("JS trace record ok")
    .expect("summary");
    assert!(
      js_summary.contains("emitted step(s)"),
      "unexpected: {js_summary}"
    );
    assert!(raw_js_trace.is_file(), "expected raw JS trace.jsonl");
    assert_eq!(fs::read_to_string(&js_path).expect("re-read js"), js_src);

    let js_yaml = fs::read_to_string(&out_js_yaml).expect("read js yaml");
    assert!(
      js_yaml.contains("language: javascript") || js_yaml.contains("language: \"javascript\"")
    );
    let mut engine = TextEngine::with_default_fonts();
    let js_report = codecard_core::lint::validate_source_with_options(&js_yaml, &mut engine, true);
    assert!(
      js_report.is_strict_ok(),
      "auto-recorded JS IR must pass strict + verify-render: {:?}",
      js_report.diagnostics
    );
    let js_doc = Document::from_yaml(&js_yaml).expect("parse recorded js yaml");
    let js_src_diags = crate::validate::verify_document_against_source_root(&js_doc, &tmp);
    assert!(
      js_src_diags.is_empty(),
      "auto-recorded JS IR must match real JS file under --source-root: {js_src_diags:?}"
    );

    // 2. Native TypeScript (.ts) exported algorithm preserving TS type annotations & line numbers.
    let ts_path = tmp.join("bsearch.ts");
    let ts_src = "\
export function binarySearch(nums: number[], target: number): number {
  let lo: number = 0, hi: number = nums.length - 1;
  while (lo <= hi) {
    const mid: number = (lo + hi) >> 1;
    if (nums[mid] === target) return mid;
    if (nums[mid] < target) lo = mid + 1;
    else hi = mid - 1;
  }
  return -1;
}
";
    fs::write(&ts_path, ts_src).expect("write ts");
    let out_ts_yaml = tmp.join("bsearch_ts.codecard.yaml");

    let ts_summary = run_trace(
      TraceCommand::Record(Box::new(TraceRecordArgs {
        script: ts_path.clone(),
        runtime: TraceRuntimeArg::Auto,
        fn_name: Some("binarySearch".to_string()),
        args: Some("[[1, 3, 5, 7, 9, 11], 7]".to_string()),
        watch: Some("lo,mid,hi".to_string()),
        visuals: vec!["array:nums(lo,mid,hi)".to_string()],
        python: None,
        node: None,
        dap_cmd: None,
        dap_program: None,
        dap_launch_json: None,
        emit_trace: None,
        slug: Some("ts-rec-bsearch".to_string()),
        title: Some("Binary Search · Auto-Recorded TypeScript Trace".to_string()),
        preset: Some("video-16x9".to_string()),
        backdrop: Some("ocean".to_string()),
        max_steps: Some(6),
        dedup: true,
        with_cover: false,
        step_duration_ms: None,
        format: IrFormatArg::Yaml,
        output: Some(out_ts_yaml.clone()),
        json: false,
      })),
      None,
      None,
    )
    .expect("TS trace record ok")
    .expect("ts summary");
    assert!(
      ts_summary.contains("emitted step(s)"),
      "unexpected ts summary: {ts_summary}"
    );
    assert_eq!(fs::read_to_string(&ts_path).expect("re-read ts"), ts_src);

    let ts_yaml = fs::read_to_string(&out_ts_yaml).expect("read ts yaml");
    assert!(
      ts_yaml.contains("nums: number[]"),
      "TypeScript annotations must be preserved verbatim in card code:\n{ts_yaml}"
    );
    let ts_report = codecard_core::lint::validate_source_with_options(&ts_yaml, &mut engine, true);
    assert!(
      ts_report.is_strict_ok(),
      "auto-recorded TS IR must pass strict + verify-render: {:?}",
      ts_report.diagnostics
    );
    let ts_doc = Document::from_yaml(&ts_yaml).expect("parse recorded ts yaml");
    let ts_src_diags = crate::validate::verify_document_against_source_root(&ts_doc, &tmp);
    assert!(
      ts_src_diags.is_empty(),
      "auto-recorded TS IR must match real TS file under --source-root: {ts_src_diags:?}"
    );

    let _ = fs::remove_dir_all(&tmp);
  }
}
