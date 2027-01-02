//! Pure-Rust execution-trace (`trace.jsonl`) parser and smart CodeCard IR compiler.
//!
//! Eliminates AI mental-simulation hallucinations on multi-step algorithms:
//! run real Python/Rust/JS/Go code to emit a compact `trace.jsonl` stream, then
//! deterministically compile it into a lint-clean `.codecard.yaml` / `.codecard.json`
//! complete with semantic `match` anchors, debugger `cursor`, auto-diffed `changed: true`
//! visual highlights, `a -> b` Value Lenses, optional deduplication/step capping,
//! and optional typographic cover slides.
//!
//! Zero external processes, zero extra crate dependencies, 100% `wasm32` compatible.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use thiserror::Error;

use crate::IR_VERSION;
use crate::anchor::resolve_anchor;
use crate::ir::{
  Anchor, AnchorRange, Backdrop, BackdropPreset, CameraMode, CameraSpec, CanvasConfig,
  CanvasPreset, Card, ChromeStyle, CoverSpec, Document, FocusItem, FocusMode, FocusSpec, GraphEdge,
  GraphLayoutMode, GraphNode, GraphPointer, MapEntry, MatrixCellHighlight, MatrixCoord, Meta,
  MetaBadge, Overrides, PointerPosition, SequenceCard, SequenceStep, ShadowStyle, SingleCard,
  TerminalDock, ThemeConfig, ThemePreset, Tone, TransitionKind, ValueLens, VisualArray,
  VisualCellHighlight, VisualGraph, VisualList, VisualMap, VisualMatrix, VisualPanel,
  VisualPlacement, VisualPointer, VisualQueue, VisualRange, VisualStack, VisualTree, VisualWidget,
  WrapMode,
};

/// Errors returned while parsing or compiling a `trace.jsonl` stream.
#[derive(Debug, Error)]
pub enum TraceError {
  #[error("trace line {line}: invalid JSON: {message}")]
  InvalidJson { line: usize, message: String },
  #[error("trace line {line}: {message}")]
  InvalidRecord { line: usize, message: String },
  #[error("trace contains zero execution steps")]
  EmptyTrace,
  #[error("no source code provided (pass `--source <file>` or set `code` in the `meta` record)")]
  MissingSourceCode,
  #[error("`--max-steps` must be >= 2 when limiting a multi-step trace (got {0})")]
  InvalidMaxSteps(usize),
}

/// Compiler options controlling source binding, styling overrides, step sampling, and covers.
#[derive(Debug, Clone, Default)]
pub struct TraceCompileOptions {
  pub source_code: Option<String>,
  pub source_filename: Option<String>,
  pub language: Option<String>,
  pub line_start: Option<u32>,
  pub slug: Option<String>,
  pub title: Option<String>,
  pub subtitle: Option<String>,
  pub preset: Option<CanvasPreset>,
  pub theme: Option<ThemePreset>,
  pub backdrop: Option<Backdrop>,
  pub font_family: Option<String>,
  pub max_steps: Option<usize>,
  pub dedup: bool,
  pub with_cover: bool,
  pub step_duration_ms: Option<u32>,
}

/// Output of [`compile_trace_jsonl`]: the compiled [`Document`] plus deterministic compression stats.
#[derive(Debug, Clone)]
pub struct TraceCompileResult {
  pub document: Document,
  pub original_steps: usize,
  pub deduped_steps: usize,
  pub emitted_steps: usize,
  pub auto_changed_cells: usize,
  pub semantic_anchors: usize,
}

#[derive(Debug, Default)]
struct TraceMetaRecord {
  slug: Option<String>,
  title: Option<String>,
  subtitle: Option<String>,
  caption: Option<String>,
  watermark: Option<String>,
  filename: Option<String>,
  language: Option<String>,
  line_start: Option<u32>,
  code: Option<String>,
  preset: Option<String>,
  theme: Option<String>,
  backdrop: Option<String>,
  badges: Vec<MetaBadge>,
  visual_placement: Option<VisualPlacement>,
  visual_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct TraceStepRecord {
  id: Option<String>,
  line: Option<u32>,
  match_pattern: Option<String>,
  focus_lines: Option<[u32; 2]>,
  title: Option<String>,
  note: Option<String>,
  duration_ms: Option<u32>,
  transition_ms: Option<u32>,
  vars: Vec<(String, String)>,
  visual_title: Option<String>,
  visual_placement: Option<VisualPlacement>,
  visual: Vec<VisualWidget>,
  terminal: Option<TerminalDock>,
}

/// Parses a `trace.jsonl` string and compiles it into a lint-clean CodeCard [`Document`].
pub fn compile_trace_jsonl(
  trace_jsonl: &str,
  opts: &TraceCompileOptions,
) -> Result<TraceCompileResult, TraceError> {
  if let Some(max_s) = opts.max_steps
    && max_s < 2
  {
    return Err(TraceError::InvalidMaxSteps(max_s));
  }

  let (meta, raw_steps) = parse_trace_records(trace_jsonl)?;
  let original_steps = raw_steps.len();
  if original_steps == 0 {
    return Err(TraceError::EmptyTrace);
  }

  // Optional consecutive step deduplication.
  let deduped: Vec<TraceStepRecord> = if opts.dedup {
    dedup_consecutive_steps(raw_steps)
  } else {
    raw_steps
  };
  let deduped_steps = deduped.len();

  // Optional smart step cap preserving opening, closing, and high-signal state mutations.
  let kept = if let Some(cap) = opts.max_steps
    && deduped.len() > cap
  {
    sample_key_steps(deduped, cap)
  } else {
    deduped
  };

  let code = opts
    .source_code
    .clone()
    .or(meta.code.clone())
    .filter(|s| !s.trim().is_empty())
    .ok_or(TraceError::MissingSourceCode)?;
  let line_start = opts.line_start.or(meta.line_start).unwrap_or(1).max(1);
  let filename = opts.source_filename.clone().or(meta.filename.clone());
  let language = opts
    .language
    .clone()
    .or(meta.language.clone())
    .unwrap_or_else(|| "python".to_string());

  let slug = opts
    .slug
    .clone()
    .or(meta.slug.clone())
    .filter(|s| !s.trim().is_empty())
    .unwrap_or_else(|| "algorithm-trace".to_string());
  let title = opts
    .title
    .clone()
    .or(meta.title.clone())
    .filter(|s| !s.trim().is_empty())
    .unwrap_or_else(|| "Algorithm Execution Trace".to_string());
  let subtitle = opts.subtitle.clone().or(meta.subtitle.clone());

  let preset = opts
    .preset
    .or_else(|| meta.preset.as_deref().and_then(parse_preset_id))
    .unwrap_or(CanvasPreset::Ppt16x9);
  let theme_preset = opts
    .theme
    .or_else(|| meta.theme.as_deref().and_then(ThemePreset::parse))
    .unwrap_or(ThemePreset::TokyoNight);
  let backdrop = opts.backdrop.clone().or_else(|| {
    meta
      .backdrop
      .as_deref()
      .and_then(BackdropPreset::parse)
      .map(Backdrop::Preset)
  });

  let default_placement = meta.visual_placement.unwrap_or(VisualPlacement::Auto);
  let default_visual_title = meta.visual_title.clone();
  let default_duration = opts.step_duration_ms.unwrap_or(2400).max(600);

  let code_lines: Vec<String> = code
    .replace("\r\n", "\n")
    .replace('\r', "\n")
    .lines()
    .map(|l| l.replace('\t', "  "))
    .collect();

  // Compile each step with semantic anchor synthesis + consecutive var/visual auto-diff.
  let mut compiled_steps: Vec<CompiledStepData> = Vec::with_capacity(kept.len());
  let mut prev_vars: BTreeMap<String, String> = BTreeMap::new();
  let mut prev_visual: Vec<VisualWidget> = Vec::new();
  let mut seen_ids: BTreeSet<String> = BTreeSet::new();
  let mut auto_changed_cells = 0usize;
  let mut semantic_anchors = 0usize;

  for (idx, step) in kept.iter().enumerate() {
    let base_id = step
      .id
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(ToOwned::to_owned)
      .unwrap_or_else(|| format!("step_{}", idx + 1));
    let id = make_unique_id(&base_id, &mut seen_ids);

    // Resolve cursor anchor (prefer semantic `match` anchor verified against `resolve_anchor`).
    let cursor = synthesize_step_anchor(
      step.match_pattern.as_deref(),
      step.line,
      &code_lines,
      line_start,
      &mut semantic_anchors,
    );

    // Build spotlight focus spec: explicit `focus_lines` range OR the executed cursor line.
    let focus = build_step_focus(
      step.focus_lines,
      cursor.as_ref(),
      &code_lines,
      line_start,
      &mut semantic_anchors,
    );

    // Auto-diff variables into concise `ValueLens` pill(s) (`a -> b` on mutations).
    let values =
      build_var_value_lenses(&step.vars, &prev_vars, cursor.as_ref(), line_start, idx > 0);
    prev_vars.clear();
    for (k, v) in &step.vars {
      prev_vars.insert(k.clone(), v.clone());
    }

    // Auto-diff visual widgets against previous step to inject `changed: true` pulses.
    let mut widgets = step.visual.clone();
    if idx > 0 && !prev_visual.is_empty() {
      auto_changed_cells += auto_diff_visual_widgets(&prev_visual, &mut widgets);
    }
    prev_visual = step.visual.clone();

    let visual = if !widgets.is_empty() {
      Some(VisualPanel {
        placement: step.visual_placement.unwrap_or(default_placement),
        title: step
          .visual_title
          .clone()
          .or_else(|| default_visual_title.clone()),
        note: step.note.clone(),
        items: widgets,
      })
    } else {
      None
    };

    let step_title = step
      .title
      .clone()
      .or_else(|| Some(format!("Step {} / {}", idx + 1, kept.len())));

    compiled_steps.push(CompiledStepData {
      id,
      title: step_title,
      duration_ms: step.duration_ms.unwrap_or(default_duration).max(600),
      transition_ms: step.transition_ms.unwrap_or(550).min(1500),
      cursor,
      focus,
      values,
      visual,
      terminal: step.terminal.clone(),
    });
  }

  let card = if compiled_steps.len() == 1 && !opts.with_cover {
    let only = compiled_steps.remove(0);
    Card::Single(SingleCard {
      filename,
      language,
      line_start,
      code,
      cursor: only.cursor,
      focus: only.focus,
      diff: Vec::new(),
      fold: Vec::new(),
      annotations: Vec::new(),
      values: only.values,
      visual: only.visual,
      terminal: only.terminal,
    })
  } else {
    let mut steps: Vec<SequenceStep> =
      Vec::with_capacity(compiled_steps.len() + usize::from(opts.with_cover));
    if opts.with_cover {
      let mut tags: Vec<String> = meta.badges.iter().map(|b| b.text.clone()).collect();
      if tags.is_empty() {
        tags.push(language.clone());
        tags.push("Algorithm Trace".to_string());
      }
      steps.push(SequenceStep {
        id: "cover".to_string(),
        title: None,
        narration: None,
        at: None,
        duration_ms: Some(2400),
        transition: TransitionKind::Cut,
        transition_ms: 0,
        camera: None,
        cover: Some(CoverSpec {
          eyebrow: Some("ALGORITHM WALKTHROUGH".to_string()),
          title: title.clone(),
          subtitle: subtitle.clone(),
          tags,
          tone: Tone::Accent,
        }),
        code: None,
        filename: None,
        language: None,
        cursor: None,
        focus: None,
        diff: Vec::new(),
        fold: Vec::new(),
        annotations: Vec::new(),
        values: Vec::new(),
        visual: None,
        terminal: None,
      });
    }

    for (idx, item) in compiled_steps.into_iter().enumerate() {
      let is_first_step = steps.is_empty();
      let is_first_code_step = idx == 0;
      let transition = if is_first_step {
        TransitionKind::Cut
      } else if is_first_code_step && opts.with_cover {
        TransitionKind::Fade
      } else {
        TransitionKind::MagicMove
      };
      let transition_ms = if transition == TransitionKind::Cut {
        0
      } else {
        item.transition_ms.min(item.duration_ms.saturating_sub(100))
      };
      steps.push(SequenceStep {
        id: item.id,
        title: item.title,
        narration: None,
        at: None,
        duration_ms: Some(item.duration_ms),
        transition,
        transition_ms,
        camera: Some(CameraSpec {
          mode: CameraMode::Fit,
          zoom: None,
        }),
        cover: None,
        code: if is_first_code_step {
          Some(code.clone())
        } else {
          None
        },
        filename: None,
        language: None,
        cursor: item.cursor,
        focus: item.focus,
        diff: Vec::new(),
        fold: Vec::new(),
        annotations: Vec::new(),
        values: item.values,
        visual: item.visual,
        terminal: item.terminal,
      });
    }

    Card::Sequence(SequenceCard {
      filename,
      language,
      line_start,
      fps: 30,
      progress_badge: true,
      steps,
    })
  };

  let emitted_steps = match &card {
    Card::Sequence(s) => s.steps.len(),
    _ => 1,
  };

  let document = Document {
    version: IR_VERSION.to_string(),
    meta: Meta {
      slug,
      title,
      subtitle,
      badges: meta.badges,
      caption: meta.caption,
      watermark: meta.watermark,
      alt: None,
      forbidden: Vec::new(),
      allow_placeholders: false,
    },
    canvas: CanvasConfig {
      preset,
      transparent: backdrop.is_none(),
      backdrop,
      min_font_size: Some(preset.recommended_min_font_size()),
      wrap: WrapMode::Auto,
      ..CanvasConfig::default()
    },
    theme: ThemeConfig {
      preset: theme_preset,
      chrome: ChromeStyle::Macos,
      shadow: ShadowStyle::Layered,
      font_family: opts
        .font_family
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned),
      ..ThemeConfig::default()
    },
    card,
    overrides: Overrides::default(),
  };

  Ok(TraceCompileResult {
    document,
    original_steps,
    deduped_steps,
    emitted_steps,
    auto_changed_cells,
    semantic_anchors,
  })
}

struct CompiledStepData {
  id: String,
  title: Option<String>,
  duration_ms: u32,
  transition_ms: u32,
  cursor: Option<Anchor>,
  focus: Option<FocusSpec>,
  values: Vec<ValueLens>,
  visual: Option<VisualPanel>,
  terminal: Option<TerminalDock>,
}

/// Returns structured JSON schema documentation and 10-line Python/JS/Rust emitter snippets
/// for `codecard trace schema` and MCP `codecard_trace`.
#[must_use]
pub fn trace_schema_spec() -> Value {
  json!({
    "format": "trace.jsonl (newline-delimited JSON; 1 optional `meta` record + 1..N step records)",
    "meta_record": {
      "kind": "meta",
      "slug": "optional export slug",
      "title": "card headline",
      "subtitle": "optional problem input summary",
      "filename": "optional display filename",
      "language": "syntax grammar (python | rust | typescript | go | cpp | ...)",
      "line_start": 1,
      "code": "optional inline source code (or pass --source <file>)",
      "preset": "ppt-16x9 | video-16x9 | social-3x4 | auto | ...",
      "theme": "tokyo-night | catppuccin-mocha | github-light | ...",
      "backdrop": "optional gradient preset (midnight | sunset | ocean | ...)",
      "badges": [{ "text": "Time O(log n)", "tone": "success" }],
      "visual_placement": "auto | bottom | right",
      "visual_title": "optional dock header"
    },
    "step_record": {
      "id": "optional step slug (auto-generated if omitted)",
      "line": "1-based source line number -> auto-compiled to semantic `match` anchor + `cursor`",
      "match": "optional explicit substring anchor",
      "focus_lines": "[start_line, end_line] optional highlighted block range",
      "title": "step narrative subtitle",
      "note": "algorithm invariant banner inside the visual dock",
      "duration_ms": 2400,
      "vars": { "lo": 0, "mid": 2, "hi": 5 },
      "visual": [
        { "kind": "array", "label": "nums", "values": [1, 3, 5, 7], "pointers": [{ "name": "mid", "index": 2, "tone": "accent" }], "ranges": [{ "start": 0, "end": 3, "label": "search" }] },
        { "kind": "matrix", "label": "dp", "rows": [[0, 1], [0, 3]], "active": { "row": 1, "col": 1 }, "sources": [{ "row": 0, "col": 1 }] },
        { "kind": "stack", "label": "st", "items": [75, 71] },
        { "kind": "queue", "label": "q", "items": ["A", "B"] },
        { "kind": "map", "label": "freq", "entries": { "a": 2, "b": 1 } },
        { "kind": "list", "label": "head", "nodes": [10, 20], "pointers": [{ "name": "curr", "index": 1 }] },
        { "kind": "tree", "label": "min_heap", "nodes": [2, 5, 4, 9, null, 6], "show_indices": true, "pointers": [{ "name": "i", "index": 1 }], "active_edges": [1] },
        { "kind": "graph", "label": "dijkstra", "layout": "coords", "directed": true, "nodes": [{ "id": "A", "badge": "d=0", "x": 0.15, "y": 0.5 }, { "id": "B", "badge": "d=2", "x": 0.85, "y": 0.5 }], "edges": [{ "from": "A", "to": "B", "weight": 2, "active": true }], "pointers": [{ "name": "u", "node": "B" }] }
      ]
    },
    "auto_compiler_features": [
      "Auto-diffs consecutive `vars` into `old -> new` Value Lenses with `changed: true` pulse.",
      "Auto-diffs consecutive `array`/`matrix`/`stack`/`queue`/`map`/`list`/`tree`/`graph` values to inject `changed: true` highlights.",
      "Auto-synthesizes verified semantic `match` anchors from 1-based `line` numbers (immune to line drift).",
      "Supports `--dedup`, `--max-steps N` (keyframe sampling), and `--with-cover` (typographic cover slide).",
      "Zero-instrumentation `codecard trace record` supports Python (`sys.settrace`), Node.js JS/TS (`inspector`, zero ports), and generic stdio DAP (`--dap-cmd` for Go `dlv dap`, Rust/C++ `lldb-dap`, `debugpy.adapter`)."
    ],
    "snippets": {
      "python": "import json\ndef emit(obj): print(json.dumps(obj, ensure_ascii=False))\nemit({'kind': 'meta', 'title': 'Binary Search', 'language': 'python', 'badges': [{'text': 'Time O(log n)', 'tone': 'success'}]})\nlo, hi = 0, len(nums) - 1\nwhile lo <= hi:\n    mid = (lo + hi) // 2\n    emit({'line': 3, 'title': f'Check mid={mid}', 'vars': {'lo': lo, 'mid': mid, 'hi': hi},\n          'visual': [{'kind': 'array', 'label': 'nums', 'values': nums,\n                      'pointers': [{'name': 'lo', 'index': lo, 'tone': 'info'}, {'name': 'mid', 'index': mid, 'tone': 'accent'}, {'name': 'hi', 'index': hi, 'tone': 'warning'}]}]})\n    if nums[mid] == target: break\n    if nums[mid] < target: lo = mid + 1\n    else: hi = mid - 1",
      "javascript": "const emit = (o) => console.log(JSON.stringify(o));\nemit({ kind: 'meta', title: 'Sliding Window', language: 'js' });\n// Inside loop:\nemit({ line: 4, title: `sum=${sum}`, vars: { left, right, sum }, visual: [{ kind: 'array', label: 'nums', values: nums, pointers: [{ name: 'L', index: left }, { name: 'R', index: right }] }] });",
      "rust": "println!(\"{}\", serde_json::json!({\"line\": 4, \"title\": format!(\"mid={mid}\"), \"vars\": {\"lo\": lo, \"mid\": mid, \"hi\": hi}, \"visual\": [{\"kind\": \"array\", \"label\": \"nums\", \"values\": nums, \"pointers\": [{\"name\": \"mid\", \"index\": mid, \"tone\": \"accent\"}]}]}));"
    }
  })
}

fn parse_trace_records(input: &str) -> Result<(TraceMetaRecord, Vec<TraceStepRecord>), TraceError> {
  let mut meta = TraceMetaRecord::default();
  let mut steps = Vec::new();
  let cleaned = input.strip_prefix('\u{feff}').unwrap_or(input);

  for (idx, raw_line) in cleaned.lines().enumerate() {
    let line_no = idx + 1;
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') {
      continue;
    }
    let val: Value = serde_json::from_str(trimmed).map_err(|err| TraceError::InvalidJson {
      line: line_no,
      message: err.to_string(),
    })?;
    let Some(obj) = val.as_object() else {
      return Err(TraceError::InvalidRecord {
        line: line_no,
        message: "each trace.jsonl line must be a JSON object".to_string(),
      });
    };

    if obj.get("kind").and_then(Value::as_str) == Some("meta") {
      meta = parse_meta_record(obj, line_no)?;
      continue;
    }

    steps.push(parse_step_record(obj, line_no)?);
  }

  Ok((meta, steps))
}

fn parse_meta_record(
  obj: &serde_json::Map<String, Value>,
  line_no: usize,
) -> Result<TraceMetaRecord, TraceError> {
  let str_opt = |k: &str| obj.get(k).and_then(Value::as_str).map(ToOwned::to_owned);
  let mut badges = Vec::new();
  if let Some(Value::Array(arr)) = obj.get("badges") {
    for item in arr {
      let Some(bo) = item.as_object() else {
        return Err(TraceError::InvalidRecord {
          line: line_no,
          message: "meta.badges[] entries must be JSON objects with `text`".to_string(),
        });
      };
      let text = bo
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| TraceError::InvalidRecord {
          line: line_no,
          message: "meta.badges[] entry missing `text`".to_string(),
        })?
        .to_string();
      badges.push(MetaBadge {
        text,
        tone: parse_tone_opt(bo.get("tone")).unwrap_or(Tone::Accent),
      });
    }
  }
  Ok(TraceMetaRecord {
    slug: str_opt("slug"),
    title: str_opt("title"),
    subtitle: str_opt("subtitle"),
    caption: str_opt("caption"),
    watermark: str_opt("watermark"),
    filename: str_opt("filename"),
    language: str_opt("language"),
    line_start: obj
      .get("line_start")
      .and_then(Value::as_u64)
      .and_then(|v| u32::try_from(v).ok()),
    code: str_opt("code"),
    preset: str_opt("preset"),
    theme: str_opt("theme"),
    backdrop: str_opt("backdrop"),
    badges,
    visual_placement: obj
      .get("visual_placement")
      .and_then(Value::as_str)
      .and_then(parse_visual_placement),
    visual_title: str_opt("visual_title"),
  })
}

fn parse_step_record(
  obj: &serde_json::Map<String, Value>,
  line_no: usize,
) -> Result<TraceStepRecord, TraceError> {
  let id = obj.get("id").and_then(Value::as_str).map(ToOwned::to_owned);
  let line = obj
    .get("line")
    .and_then(Value::as_u64)
    .and_then(|v| u32::try_from(v).ok())
    .filter(|&v| v > 0);
  let match_pattern = obj
    .get("match")
    .and_then(Value::as_str)
    .map(ToOwned::to_owned);
  let focus_lines = match obj.get("focus_lines") {
    Some(Value::Array(arr)) if arr.len() == 2 => {
      let a = arr[0].as_u64().and_then(|v| u32::try_from(v).ok());
      let b = arr[1].as_u64().and_then(|v| u32::try_from(v).ok());
      match (a, b) {
        (Some(s), Some(e)) if s > 0 && e >= s => Some([s, e]),
        _ => {
          return Err(TraceError::InvalidRecord {
            line: line_no,
            message: "`focus_lines` must be `[start, end]` with 1 <= start <= end".to_string(),
          });
        }
      }
    }
    Some(_) => {
      return Err(TraceError::InvalidRecord {
        line: line_no,
        message: "`focus_lines` must be a 2-element integer array `[start, end]`".to_string(),
      });
    }
    None => None,
  };
  let title = obj
    .get("title")
    .and_then(Value::as_str)
    .map(ToOwned::to_owned);
  let mut note = obj
    .get("note")
    .and_then(Value::as_str)
    .map(ToOwned::to_owned);
  let duration_ms = obj
    .get("duration_ms")
    .and_then(Value::as_u64)
    .and_then(|v| u32::try_from(v).ok())
    .filter(|&v| v > 0);
  let transition_ms = obj
    .get("transition_ms")
    .and_then(Value::as_u64)
    .and_then(|v| u32::try_from(v).ok());

  let mut vars = Vec::new();
  if let Some(vars_val) = obj.get("vars") {
    let Some(map) = vars_val.as_object() else {
      return Err(TraceError::InvalidRecord {
        line: line_no,
        message: "`vars` must be a JSON object mapping variable names to values".to_string(),
      });
    };
    for (k, v) in map {
      vars.push((k.clone(), json_scalar_to_string(v)));
    }
  }

  let mut visual_title = obj
    .get("visual_title")
    .and_then(Value::as_str)
    .map(ToOwned::to_owned);
  let mut visual_placement = obj
    .get("visual_placement")
    .and_then(Value::as_str)
    .and_then(parse_visual_placement);

  let mut visual = Vec::new();
  if let Some(vis_val) = obj.get("visual") {
    match vis_val {
      Value::Array(items) => {
        for item in items {
          visual.push(parse_trace_widget(item, line_no)?);
        }
      }
      Value::Object(panel_obj) => {
        if let Some(Value::Array(items)) = panel_obj.get("items") {
          if visual_title.is_none() {
            visual_title = panel_obj
              .get("title")
              .and_then(Value::as_str)
              .map(ToOwned::to_owned);
          }
          if visual_placement.is_none() {
            visual_placement = panel_obj
              .get("placement")
              .and_then(Value::as_str)
              .and_then(parse_visual_placement);
          }
          if note.is_none() {
            note = panel_obj
              .get("note")
              .and_then(Value::as_str)
              .map(ToOwned::to_owned);
          }
          for item in items {
            visual.push(parse_trace_widget(item, line_no)?);
          }
        } else {
          visual.push(parse_trace_widget(vis_val, line_no)?);
        }
      }
      _ => {
        return Err(TraceError::InvalidRecord {
          line: line_no,
          message: "`visual` must be an array of visual widgets or a visual panel object"
            .to_string(),
        });
      }
    }
  }

  let terminal = match obj.get("terminal") {
    Some(Value::Object(to)) => {
      let output = to
        .get("output")
        .and_then(Value::as_str)
        .ok_or_else(|| TraceError::InvalidRecord {
          line: line_no,
          message: "terminal block missing required string `output`".to_string(),
        })?
        .to_string();
      Some(TerminalDock {
        command: to
          .get("command")
          .and_then(Value::as_str)
          .map(ToOwned::to_owned),
        output,
        exit_code: to
          .get("exit_code")
          .and_then(Value::as_i64)
          .and_then(|v| i32::try_from(v).ok()),
        ansi: to.get("ansi").and_then(Value::as_bool).unwrap_or(true),
      })
    }
    Some(_) => {
      return Err(TraceError::InvalidRecord {
        line: line_no,
        message: "`terminal` must be a JSON object".to_string(),
      });
    }
    None => None,
  };

  Ok(TraceStepRecord {
    id,
    line,
    match_pattern,
    focus_lines,
    title,
    note,
    duration_ms,
    transition_ms,
    vars,
    visual_title,
    visual_placement,
    visual,
    terminal,
  })
}

fn parse_trace_widget(val: &Value, line_no: usize) -> Result<VisualWidget, TraceError> {
  let Some(obj) = val.as_object() else {
    return Err(TraceError::InvalidRecord {
      line: line_no,
      message: "each visual widget must be a JSON object".to_string(),
    });
  };
  let kind = obj
    .get("kind")
    .and_then(Value::as_str)
    .ok_or_else(|| TraceError::InvalidRecord {
      line: line_no,
      message:
        "visual widget missing required `kind` (`array`/`matrix`/`stack`/`queue`/`map`/`list`/`tree`/`graph`)"
          .to_string(),
    })?;
  let label = obj
    .get("label")
    .and_then(Value::as_str)
    .map(ToOwned::to_owned);

  match kind {
    "array" => {
      let values = parse_string_list(obj.get("values"), "array.values", line_no)?;
      let show_indices = obj
        .get("show_indices")
        .and_then(Value::as_bool)
        .unwrap_or(true);
      let pointers = parse_pointers(obj.get("pointers"), line_no)?;
      let ranges = parse_ranges(obj.get("ranges"), line_no)?;
      let highlights = parse_cell_highlights(obj.get("highlights"), line_no)?;
      Ok(VisualWidget::Array(VisualArray {
        label,
        values,
        show_indices,
        pointers,
        ranges,
        highlights,
      }))
    }
    "matrix" => {
      let Some(Value::Array(raw_rows)) = obj.get("rows") else {
        return Err(TraceError::InvalidRecord {
          line: line_no,
          message: "matrix widget requires a 2D `rows` array".to_string(),
        });
      };
      let mut rows = Vec::with_capacity(raw_rows.len());
      for r in raw_rows {
        rows.push(parse_string_list(Some(r), "matrix.rows[]", line_no)?);
      }
      let row_headers = match obj.get("row_headers") {
        Some(v) => parse_string_list(Some(v), "matrix.row_headers", line_no)?,
        None => Vec::new(),
      };
      let col_headers = match obj.get("col_headers") {
        Some(v) => parse_string_list(Some(v), "matrix.col_headers", line_no)?,
        None => Vec::new(),
      };
      let active = match obj.get("active") {
        Some(v) => Some(parse_matrix_coord(v, line_no)?),
        None => None,
      };
      let mut sources = Vec::new();
      if let Some(Value::Array(srcs)) = obj.get("sources") {
        for s in srcs {
          sources.push(parse_matrix_coord(s, line_no)?);
        }
      }
      let mut highlights = Vec::new();
      if let Some(Value::Array(hls)) = obj.get("highlights") {
        for h in hls {
          let coord = parse_matrix_coord(h, line_no)?;
          highlights.push(MatrixCellHighlight {
            row: coord.row,
            col: coord.col,
            tone: parse_tone_opt(h.get("tone")).unwrap_or(Tone::Accent),
            changed: h.get("changed").and_then(Value::as_bool).unwrap_or(false),
            dimmed: h.get("dimmed").and_then(Value::as_bool).unwrap_or(false),
          });
        }
      }
      Ok(VisualWidget::Matrix(VisualMatrix {
        label,
        rows,
        row_headers,
        col_headers,
        active,
        sources,
        highlights,
        tone: parse_tone_opt(obj.get("tone")).unwrap_or(Tone::Accent),
      }))
    }
    "stack" => {
      let items = parse_string_list(obj.get("items"), "stack.items", line_no)?;
      Ok(VisualWidget::Stack(VisualStack {
        label,
        items,
        tone: parse_tone_opt(obj.get("tone")).unwrap_or(Tone::Accent),
        changed_top: obj
          .get("changed_top")
          .and_then(Value::as_bool)
          .unwrap_or(false),
      }))
    }
    "queue" => {
      let items = parse_string_list(obj.get("items"), "queue.items", line_no)?;
      Ok(VisualWidget::Queue(VisualQueue {
        label,
        items,
        tone: parse_tone_opt(obj.get("tone")).unwrap_or(Tone::Accent),
        changed_front: obj
          .get("changed_front")
          .and_then(Value::as_bool)
          .unwrap_or(false),
        changed_back: obj
          .get("changed_back")
          .and_then(Value::as_bool)
          .unwrap_or(false),
      }))
    }
    "map" => {
      let mut entries = Vec::new();
      match obj.get("entries") {
        Some(Value::Array(arr)) => {
          for item in arr {
            let Some(eo) = item.as_object() else {
              return Err(TraceError::InvalidRecord {
                line: line_no,
                message: "map.entries[] must be objects with `key` and `value`".to_string(),
              });
            };
            let key = eo.get("key").map(json_scalar_to_string).ok_or_else(|| {
              TraceError::InvalidRecord {
                line: line_no,
                message: "map entry missing `key`".to_string(),
              }
            })?;
            let value = eo
              .get("value")
              .map(json_scalar_to_string)
              .unwrap_or_default();
            entries.push(MapEntry {
              key,
              value,
              tone: parse_tone_opt(eo.get("tone")),
              changed: eo.get("changed").and_then(Value::as_bool).unwrap_or(false),
              dimmed: eo.get("dimmed").and_then(Value::as_bool).unwrap_or(false),
            });
          }
        }
        Some(Value::Object(map_obj)) => {
          for (k, v) in map_obj {
            entries.push(MapEntry {
              key: k.clone(),
              value: json_scalar_to_string(v),
              tone: None,
              changed: false,
              dimmed: false,
            });
          }
        }
        None => {}
        Some(_) => {
          return Err(TraceError::InvalidRecord {
            line: line_no,
            message: "map `entries` must be an array of `{key, value}` or a JSON object"
              .to_string(),
          });
        }
      }
      Ok(VisualWidget::Map(VisualMap { label, entries }))
    }
    "list" => {
      let nodes = parse_string_list(obj.get("nodes"), "list.nodes", line_no)?;
      let show_null = obj
        .get("show_null")
        .and_then(Value::as_bool)
        .unwrap_or(true);
      let pointers = parse_pointers(obj.get("pointers"), line_no)?;
      let highlights = parse_cell_highlights(obj.get("highlights"), line_no)?;
      Ok(VisualWidget::List(VisualList {
        label,
        nodes,
        show_null,
        pointers,
        highlights,
      }))
    }
    "tree" => {
      let nodes = parse_optional_string_list(obj.get("nodes"), "tree.nodes", line_no)?;
      let show_indices = obj
        .get("show_indices")
        .and_then(Value::as_bool)
        .unwrap_or(false);
      let pointers = parse_pointers(obj.get("pointers"), line_no)?;
      let highlights = parse_cell_highlights(obj.get("highlights"), line_no)?;
      let mut active_edges = Vec::new();
      if let Some(Value::Array(arr)) = obj.get("active_edges") {
        for item in arr {
          let idx = item.as_u64().ok_or_else(|| TraceError::InvalidRecord {
            line: line_no,
            message: "`tree.active_edges` entries must be non-negative integer slot indices"
              .to_string(),
          })? as usize;
          active_edges.push(idx);
        }
      }
      Ok(VisualWidget::Tree(VisualTree {
        label,
        nodes,
        show_indices,
        pointers,
        highlights,
        active_edges,
        tone: parse_tone_opt(obj.get("tone")).unwrap_or(Tone::Accent),
      }))
    }
    "graph" => {
      let layout = match obj
        .get("layout")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
      {
        Some("grid") => GraphLayoutMode::Grid,
        Some("coords") => GraphLayoutMode::Coords,
        _ => GraphLayoutMode::Circle,
      };
      let directed = obj.get("directed").and_then(Value::as_bool).unwrap_or(true);
      let nodes = parse_graph_nodes(obj.get("nodes"), line_no)?;
      let edges = parse_graph_edges(obj.get("edges"), line_no)?;
      let pointers = parse_graph_pointers(obj.get("pointers"), line_no)?;
      Ok(VisualWidget::Graph(VisualGraph {
        label,
        layout,
        directed,
        nodes,
        edges,
        pointers,
      }))
    }
    other => Err(TraceError::InvalidRecord {
      line: line_no,
      message: format!(
        "unsupported visual widget kind '{other}' (expected array, matrix, stack, queue, map, list, tree, or graph)"
      ),
    }),
  }
}

fn parse_optional_string_list(
  val: Option<&Value>,
  field: &str,
  line_no: usize,
) -> Result<Vec<Option<String>>, TraceError> {
  match val {
    Some(Value::Array(arr)) => Ok(
      arr
        .iter()
        .map(|v| {
          if v.is_null() {
            None
          } else {
            Some(json_scalar_to_string(v))
          }
        })
        .collect(),
    ),
    None => Ok(Vec::new()),
    Some(_) => Err(TraceError::InvalidRecord {
      line: line_no,
      message: format!("`{field}` must be a JSON array"),
    }),
  }
}

fn parse_graph_nodes(val: Option<&Value>, line_no: usize) -> Result<Vec<GraphNode>, TraceError> {
  let Some(Value::Array(arr)) = val else {
    return Ok(Vec::new());
  };
  let mut out = Vec::with_capacity(arr.len());
  for item in arr {
    match item {
      Value::String(id) => out.push(GraphNode {
        id: id.clone(),
        label: None,
        badge: None,
        x: None,
        y: None,
        tone: None,
        changed: false,
        dimmed: false,
      }),
      Value::Object(obj) => {
        let id =
          obj
            .get("id")
            .map(json_scalar_to_string)
            .ok_or_else(|| TraceError::InvalidRecord {
              line: line_no,
              message: "graph node missing required `id`".to_string(),
            })?;
        out.push(GraphNode {
          id,
          label: obj
            .get("label")
            .filter(|v| !v.is_null())
            .map(json_scalar_to_string),
          badge: obj
            .get("badge")
            .filter(|v| !v.is_null())
            .map(json_scalar_to_string),
          x: obj.get("x").and_then(Value::as_f64).map(|v| v as f32),
          y: obj.get("y").and_then(Value::as_f64).map(|v| v as f32),
          tone: parse_tone_opt(obj.get("tone")),
          changed: obj.get("changed").and_then(Value::as_bool).unwrap_or(false),
          dimmed: obj.get("dimmed").and_then(Value::as_bool).unwrap_or(false),
        });
      }
      _ => {
        return Err(TraceError::InvalidRecord {
          line: line_no,
          message: "graph.nodes[] entries must be node objects or string ids".to_string(),
        });
      }
    }
  }
  Ok(out)
}

fn parse_graph_edges(val: Option<&Value>, line_no: usize) -> Result<Vec<GraphEdge>, TraceError> {
  let Some(Value::Array(arr)) = val else {
    return Ok(Vec::new());
  };
  let mut out = Vec::with_capacity(arr.len());
  for item in arr {
    match item {
      Value::Array(tup) if tup.len() == 2 || tup.len() == 3 => {
        out.push(GraphEdge {
          from: json_scalar_to_string(&tup[0]),
          to: json_scalar_to_string(&tup[1]),
          weight: tup
            .get(2)
            .filter(|v| !v.is_null())
            .map(json_scalar_to_string),
          tone: None,
          active: false,
          dimmed: false,
        });
      }
      Value::Object(obj) => {
        let from =
          obj
            .get("from")
            .map(json_scalar_to_string)
            .ok_or_else(|| TraceError::InvalidRecord {
              line: line_no,
              message: "graph edge missing `from`".to_string(),
            })?;
        let to =
          obj
            .get("to")
            .map(json_scalar_to_string)
            .ok_or_else(|| TraceError::InvalidRecord {
              line: line_no,
              message: "graph edge missing `to`".to_string(),
            })?;
        out.push(GraphEdge {
          from,
          to,
          weight: obj
            .get("weight")
            .filter(|v| !v.is_null())
            .map(json_scalar_to_string),
          tone: parse_tone_opt(obj.get("tone")),
          active: obj.get("active").and_then(Value::as_bool).unwrap_or(false),
          dimmed: obj.get("dimmed").and_then(Value::as_bool).unwrap_or(false),
        });
      }
      _ => {
        return Err(TraceError::InvalidRecord {
          line: line_no,
          message: "graph.edges[] entries must be `{from, to, ...}` objects or `[from, to, weight?]` arrays".to_string(),
        });
      }
    }
  }
  Ok(out)
}

fn parse_graph_pointers(
  val: Option<&Value>,
  line_no: usize,
) -> Result<Vec<GraphPointer>, TraceError> {
  let Some(Value::Array(arr)) = val else {
    return Ok(Vec::new());
  };
  let mut out = Vec::with_capacity(arr.len());
  for p in arr {
    let Some(po) = p.as_object() else {
      return Err(TraceError::InvalidRecord {
        line: line_no,
        message: "graph pointer item must be a JSON object".to_string(),
      });
    };
    let name = po
      .get("name")
      .and_then(Value::as_str)
      .ok_or_else(|| TraceError::InvalidRecord {
        line: line_no,
        message: "graph pointer missing `name`".to_string(),
      })?
      .to_string();
    let node =
      po.get("node")
        .map(json_scalar_to_string)
        .ok_or_else(|| TraceError::InvalidRecord {
          line: line_no,
          message: format!("graph pointer '{name}' missing `node`"),
        })?;
    out.push(GraphPointer {
      name,
      node,
      tone: parse_tone_opt(po.get("tone")).unwrap_or(Tone::Accent),
    });
  }
  Ok(out)
}

fn parse_string_list(
  val: Option<&Value>,
  field: &str,
  line_no: usize,
) -> Result<Vec<String>, TraceError> {
  match val {
    Some(Value::Array(arr)) => Ok(arr.iter().map(json_scalar_to_string).collect()),
    None => Ok(Vec::new()),
    Some(_) => Err(TraceError::InvalidRecord {
      line: line_no,
      message: format!("`{field}` must be a JSON array"),
    }),
  }
}

fn parse_pointers(val: Option<&Value>, line_no: usize) -> Result<Vec<VisualPointer>, TraceError> {
  let Some(Value::Array(arr)) = val else {
    return Ok(Vec::new());
  };
  let mut out = Vec::with_capacity(arr.len());
  for p in arr {
    let Some(po) = p.as_object() else {
      return Err(TraceError::InvalidRecord {
        line: line_no,
        message: "pointer item must be a JSON object".to_string(),
      });
    };
    let name = po
      .get("name")
      .and_then(Value::as_str)
      .ok_or_else(|| TraceError::InvalidRecord {
        line: line_no,
        message: "pointer item missing `name`".to_string(),
      })?
      .to_string();
    let index =
      po.get("index")
        .and_then(Value::as_u64)
        .ok_or_else(|| TraceError::InvalidRecord {
          line: line_no,
          message: format!("pointer '{name}' missing non-negative integer `index`"),
        })? as usize;
    let position = match po.get("position").and_then(Value::as_str) {
      Some("bottom") => PointerPosition::Bottom,
      _ => PointerPosition::Top,
    };
    out.push(VisualPointer {
      name,
      index,
      tone: parse_tone_opt(po.get("tone")).unwrap_or(Tone::Accent),
      position,
    });
  }
  Ok(out)
}

fn parse_ranges(val: Option<&Value>, line_no: usize) -> Result<Vec<VisualRange>, TraceError> {
  let Some(Value::Array(arr)) = val else {
    return Ok(Vec::new());
  };
  let mut out = Vec::with_capacity(arr.len());
  for r in arr {
    let Some(ro) = r.as_object() else {
      return Err(TraceError::InvalidRecord {
        line: line_no,
        message: "range item must be a JSON object".to_string(),
      });
    };
    let start =
      ro.get("start")
        .and_then(Value::as_u64)
        .ok_or_else(|| TraceError::InvalidRecord {
          line: line_no,
          message: "range item missing `start`".to_string(),
        })? as usize;
    let end = ro
      .get("end")
      .and_then(Value::as_u64)
      .ok_or_else(|| TraceError::InvalidRecord {
        line: line_no,
        message: "range item missing `end`".to_string(),
      })? as usize;
    out.push(VisualRange {
      start,
      end,
      label: ro
        .get("label")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned),
      tone: parse_tone_opt(ro.get("tone")).unwrap_or(Tone::Accent),
    });
  }
  Ok(out)
}

fn parse_cell_highlights(
  val: Option<&Value>,
  line_no: usize,
) -> Result<Vec<VisualCellHighlight>, TraceError> {
  let Some(Value::Array(arr)) = val else {
    return Ok(Vec::new());
  };
  let mut out = Vec::with_capacity(arr.len());
  for h in arr {
    let Some(ho) = h.as_object() else {
      return Err(TraceError::InvalidRecord {
        line: line_no,
        message: "highlight item must be a JSON object".to_string(),
      });
    };
    let index =
      ho.get("index")
        .and_then(Value::as_u64)
        .ok_or_else(|| TraceError::InvalidRecord {
          line: line_no,
          message: "highlight item missing `index`".to_string(),
        })? as usize;
    out.push(VisualCellHighlight {
      index,
      tone: parse_tone_opt(ho.get("tone")).unwrap_or(Tone::Accent),
      changed: ho.get("changed").and_then(Value::as_bool).unwrap_or(false),
      dimmed: ho.get("dimmed").and_then(Value::as_bool).unwrap_or(false),
    });
  }
  Ok(out)
}

fn parse_matrix_coord(val: &Value, line_no: usize) -> Result<MatrixCoord, TraceError> {
  match val {
    Value::Object(obj) => {
      let row = obj
        .get("row")
        .and_then(Value::as_u64)
        .ok_or_else(|| TraceError::InvalidRecord {
          line: line_no,
          message: "matrix coord missing `row`".to_string(),
        })? as usize;
      let col = obj
        .get("col")
        .and_then(Value::as_u64)
        .ok_or_else(|| TraceError::InvalidRecord {
          line: line_no,
          message: "matrix coord missing `col`".to_string(),
        })? as usize;
      Ok(MatrixCoord { row, col })
    }
    Value::Array(arr) if arr.len() == 2 => {
      let row = arr[0].as_u64().ok_or_else(|| TraceError::InvalidRecord {
        line: line_no,
        message: "matrix coord `[row, col]` requires non-negative integers".to_string(),
      })? as usize;
      let col = arr[1].as_u64().ok_or_else(|| TraceError::InvalidRecord {
        line: line_no,
        message: "matrix coord `[row, col]` requires non-negative integers".to_string(),
      })? as usize;
      Ok(MatrixCoord { row, col })
    }
    _ => Err(TraceError::InvalidRecord {
      line: line_no,
      message: "matrix coordinate must be `{row, col}` or `[row, col]`".to_string(),
    }),
  }
}

fn json_scalar_to_string(v: &Value) -> String {
  match v {
    Value::String(s) => s.clone(),
    Value::Number(n) => n.to_string(),
    Value::Bool(b) => b.to_string(),
    Value::Null => "null".to_string(),
    other => other.to_string(),
  }
}

fn parse_tone_opt(val: Option<&Value>) -> Option<Tone> {
  match val?.as_str()?.trim().to_ascii_lowercase().as_str() {
    "accent" => Some(Tone::Accent),
    "info" => Some(Tone::Info),
    "warning" => Some(Tone::Warning),
    "danger" => Some(Tone::Danger),
    "success" => Some(Tone::Success),
    _ => None,
  }
}

fn parse_visual_placement(raw: &str) -> Option<VisualPlacement> {
  match raw.trim().to_ascii_lowercase().as_str() {
    "auto" => Some(VisualPlacement::Auto),
    "bottom" => Some(VisualPlacement::Bottom),
    "right" => Some(VisualPlacement::Right),
    _ => None,
  }
}

fn parse_preset_id(raw: &str) -> Option<CanvasPreset> {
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

fn dedup_consecutive_steps(steps: Vec<TraceStepRecord>) -> Vec<TraceStepRecord> {
  let mut out: Vec<TraceStepRecord> = Vec::with_capacity(steps.len());
  for step in steps {
    let is_dup = out.last().is_some_and(|prev| {
      prev.line == step.line
        && prev.match_pattern == step.match_pattern
        && prev.vars == step.vars
        && prev.visual == step.visual
        && prev.note == step.note
    });
    if !is_dup {
      out.push(step);
    }
  }
  out
}

fn sample_key_steps(steps: Vec<TraceStepRecord>, max_steps: usize) -> Vec<TraceStepRecord> {
  let n = steps.len();
  if n <= max_steps || max_steps < 2 {
    return steps;
  }
  // Always include index 0 and n - 1, then pick evenly spaced interior indices preferring mutations.
  let mut chosen = BTreeSet::new();
  chosen.insert(0usize);
  chosen.insert(n - 1);

  let interior_slots = max_steps - 2;
  if interior_slots > 0 {
    let span = (n - 1) as f64;
    for slot in 1..=interior_slots {
      let ideal = ((slot as f64) * span / ((interior_slots + 1) as f64)).round() as usize;
      let candidate = ideal.clamp(1, n - 2);
      if !chosen.insert(candidate) {
        for delta in 1..n {
          if candidate + delta < n - 1 && chosen.insert(candidate + delta) {
            break;
          }
          if candidate >= delta && candidate - delta > 0 && chosen.insert(candidate - delta) {
            break;
          }
        }
      }
    }
  }

  steps
    .into_iter()
    .enumerate()
    .filter(|(idx, _)| chosen.contains(idx))
    .map(|(_, s)| s)
    .collect()
}

fn make_unique_id(base: &str, seen: &mut BTreeSet<String>) -> String {
  if seen.insert(base.to_string()) {
    return base.to_string();
  }
  for suffix in 2..=9999 {
    let cand = format!("{base}_{suffix}");
    if seen.insert(cand.clone()) {
      return cand;
    }
  }
  format!("{base}_{}", seen.len() + 1)
}

/// Synthesizes a verified semantic `match` anchor from a 1-based `line` number (or explicit pattern),
/// falling back cleanly to `Anchor::Line` only for blank/ambiguous lines.
fn synthesize_step_anchor(
  explicit_match: Option<&str>,
  line: Option<u32>,
  code_lines: &[String],
  line_start: u32,
  semantic_counter: &mut usize,
) -> Option<Anchor> {
  if let Some(pat) = explicit_match.map(str::trim).filter(|s| !s.is_empty()) {
    let cand = Anchor::Match {
      pattern: pat.to_string(),
      occurrence: None,
    };
    if let Ok(res) = resolve_anchor(&cand, code_lines, line_start) {
      *semantic_counter += 1;
      if res.ambiguity.is_some() {
        return Some(Anchor::Match {
          pattern: pat.to_string(),
          occurrence: Some(1),
        });
      }
      return Some(cand);
    }
  }

  let line_no = line?;
  let first = line_start.max(1);
  if line_no < first {
    return None;
  }
  let target_idx = (line_no - first) as usize;
  let line_text = code_lines.get(target_idx)?;
  let trimmed = line_text.trim();
  if trimmed.chars().count() >= 2 {
    // Count exact 1-based substring occurrence up to and including `target_idx`.
    let mut occ = 0usize;
    for (idx, row) in code_lines.iter().enumerate() {
      let mut from = 0usize;
      while let Some(rel) = row[from..].find(trimmed) {
        occ += 1;
        if idx == target_idx {
          let total_matches: usize = code_lines.iter().map(|r| r.matches(trimmed).count()).sum();
          let cand = Anchor::Match {
            pattern: trimmed.to_string(),
            occurrence: if total_matches > 1 { Some(occ) } else { None },
          };
          if resolve_anchor(&cand, code_lines, line_start)
            .is_ok_and(|res| res.start_line == target_idx && res.ambiguity.is_none())
          {
            *semantic_counter += 1;
            return Some(cand);
          }
          break;
        }
        from += rel + trimmed.len().max(1);
      }
    }
  }

  Some(Anchor::Line { line: line_no })
}

fn build_step_focus(
  focus_lines: Option<[u32; 2]>,
  cursor: Option<&Anchor>,
  code_lines: &[String],
  line_start: u32,
  semantic_counter: &mut usize,
) -> Option<FocusSpec> {
  if let Some([start, end]) = focus_lines {
    let target = if start == end {
      synthesize_step_anchor(None, Some(start), code_lines, line_start, semantic_counter)?
    } else {
      let first = line_start.max(1);
      let s_idx = start.checked_sub(first)? as usize;
      let e_idx = end.checked_sub(first)? as usize;
      let s_trim = code_lines.get(s_idx).map(|s| s.trim()).unwrap_or("");
      let e_trim = code_lines.get(e_idx).map(|s| s.trim()).unwrap_or("");
      let range_cand = if s_trim.chars().count() >= 2 && e_trim.chars().count() >= 2 {
        let mut cand = Anchor::Range {
          range: AnchorRange {
            start_match: s_trim.to_string(),
            end_match: e_trim.to_string(),
            start_occurrence: None,
            end_occurrence: None,
          },
        };
        if let Ok(res) = resolve_anchor(&cand, code_lines, line_start)
          && res.start_line == s_idx
          && res.end_line == e_idx
        {
          if res.ambiguity.is_some()
            && let Anchor::Range { ref mut range } = cand
          {
            range.start_occurrence = Some(1);
            range.end_occurrence = Some(1);
          }
          Some(cand)
        } else {
          None
        }
      } else {
        None
      };
      if let Some(rc) = range_cand {
        *semantic_counter += 1;
        rc
      } else {
        Anchor::Lines {
          lines: [start, end],
        }
      }
    };
    return Some(FocusSpec {
      mode: FocusMode::Spotlight,
      dim_opacity: None,
      context_lines: None,
      items: vec![FocusItem {
        target,
        tone: Tone::Accent,
        badge: None,
        label: None,
      }],
    });
  }

  let anchor = cursor?.clone();
  Some(FocusSpec {
    mode: FocusMode::Spotlight,
    dim_opacity: None,
    context_lines: None,
    items: vec![FocusItem {
      target: anchor,
      tone: Tone::Accent,
      badge: None,
      label: None,
    }],
  })
}

fn build_var_value_lenses(
  vars: &[(String, String)],
  prev_vars: &BTreeMap<String, String>,
  cursor: Option<&Anchor>,
  line_start: u32,
  has_prev: bool,
) -> Vec<ValueLens> {
  if vars.is_empty() {
    return Vec::new();
  }
  let target = cursor.cloned().unwrap_or(Anchor::Line { line: line_start });

  let mut changed_parts = Vec::new();
  let mut steady_parts = Vec::new();
  for (k, v) in vars {
    if has_prev {
      match prev_vars.get(k) {
        Some(prev) if prev != v => changed_parts.push(format!("{k}: {prev} -> {v}")),
        None => changed_parts.push(format!("{k} = {v}")),
        Some(_) => steady_parts.push(format!("{k}={v}")),
      }
    } else {
      steady_parts.push(format!("{k}={v}"));
    }
  }

  let (text, changed, tone) = if !changed_parts.is_empty() {
    let mut joined = changed_parts.join(", ");
    if joined.len() < 28 && !steady_parts.is_empty() {
      let extra = steady_parts.join(", ");
      if joined.len() + extra.len() + 3 <= 48 {
        joined = format!("{joined} · {extra}");
      }
    }
    (joined, true, Tone::Success)
  } else {
    (steady_parts.join(", "), false, Tone::Info)
  };

  if text.trim().is_empty() {
    return Vec::new();
  }

  vec![ValueLens {
    target,
    text,
    tone,
    changed,
  }]
}

/// Auto-diffs consecutive steps' visual widgets and marks mutated cells with `changed: true`.
fn auto_diff_visual_widgets(prev: &[VisualWidget], cur: &mut [VisualWidget]) -> usize {
  let mut count = 0usize;
  for (idx, widget) in cur.iter_mut().enumerate() {
    let Some(prev_w) = prev.get(idx) else {
      continue;
    };
    match (prev_w, widget) {
      (VisualWidget::Array(a), VisualWidget::Array(b)) => {
        for (i, val) in b.values.iter().enumerate() {
          if a.values.get(i) != Some(val) {
            if let Some(existing) = b.highlights.iter_mut().find(|h| h.index == i) {
              if !existing.changed {
                existing.changed = true;
                count += 1;
              }
            } else {
              b.highlights.push(VisualCellHighlight {
                index: i,
                tone: Tone::Success,
                changed: true,
                dimmed: false,
              });
              count += 1;
            }
          }
        }
      }
      (VisualWidget::Matrix(a), VisualWidget::Matrix(b)) => {
        let mut mutated_coords = Vec::new();
        for (r, row) in b.rows.iter().enumerate() {
          for (c, val) in row.iter().enumerate() {
            let prev_cell = a.rows.get(r).and_then(|pr| pr.get(c));
            if prev_cell != Some(val) {
              mutated_coords.push(MatrixCoord { row: r, col: c });
              if let Some(existing) = b.highlights.iter_mut().find(|h| h.row == r && h.col == c) {
                if !existing.changed {
                  existing.changed = true;
                  count += 1;
                }
              } else {
                b.highlights.push(MatrixCellHighlight {
                  row: r,
                  col: c,
                  tone: Tone::Success,
                  changed: true,
                  dimmed: false,
                });
                count += 1;
              }
            }
          }
        }
        if b.active.is_none() && mutated_coords.len() == 1 {
          b.active = Some(mutated_coords[0]);
        }
      }
      (VisualWidget::Stack(a), VisualWidget::Stack(b)) => {
        if !b.items.is_empty()
          && !b.changed_top
          && (b.items.len() != a.items.len() || b.items.last() != a.items.last())
        {
          b.changed_top = true;
          count += 1;
        }
      }
      (VisualWidget::Queue(a), VisualWidget::Queue(b)) => {
        if !b.items.is_empty() {
          if !b.changed_back && b.items.last() != a.items.last() {
            b.changed_back = true;
            count += 1;
          }
          if !b.changed_front && b.items.first() != a.items.first() {
            b.changed_front = true;
            count += 1;
          }
        }
      }
      (VisualWidget::Map(a), VisualWidget::Map(b)) => {
        for entry in &mut b.entries {
          let prev_val = a
            .entries
            .iter()
            .find(|pe| pe.key == entry.key)
            .map(|pe| pe.value.as_str());
          if prev_val != Some(entry.value.as_str()) && !entry.changed {
            entry.changed = true;
            if entry.tone.is_none() {
              entry.tone = Some(Tone::Success);
            }
            count += 1;
          }
        }
      }
      (VisualWidget::List(a), VisualWidget::List(b)) => {
        for (i, val) in b.nodes.iter().enumerate() {
          if a.nodes.get(i) != Some(val) {
            if let Some(existing) = b.highlights.iter_mut().find(|h| h.index == i) {
              if !existing.changed {
                existing.changed = true;
                count += 1;
              }
            } else {
              b.highlights.push(VisualCellHighlight {
                index: i,
                tone: Tone::Success,
                changed: true,
                dimmed: false,
              });
              count += 1;
            }
          }
        }
      }
      (VisualWidget::Tree(a), VisualWidget::Tree(b)) => {
        for (i, val_opt) in b.nodes.iter().enumerate() {
          if val_opt.is_some() && a.nodes.get(i) != Some(val_opt) {
            if let Some(existing) = b.highlights.iter_mut().find(|h| h.index == i) {
              if !existing.changed {
                existing.changed = true;
                count += 1;
              }
            } else {
              b.highlights.push(VisualCellHighlight {
                index: i,
                tone: Tone::Success,
                changed: true,
                dimmed: false,
              });
              count += 1;
            }
          }
        }
      }
      (VisualWidget::Graph(a), VisualWidget::Graph(b)) => {
        for node in &mut b.nodes {
          let prev_node = a.nodes.iter().find(|pn| pn.id == node.id);
          let mutated = match prev_node {
            None => true,
            Some(pn) => pn.badge != node.badge || pn.label != node.label,
          };
          if mutated && !node.changed {
            node.changed = true;
            if node.tone.is_none() {
              node.tone = Some(Tone::Success);
            }
            count += 1;
          }
        }
      }
      _ => {}
    }
  }
  count
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::lint::validate_document;
  use crate::text::TextEngine;

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn compiles_trace_jsonl_with_auto_diff_semantic_anchors_dedup_and_cover() {
    let source = r#"def binary_search(nums, target):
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
"#;

    let trace = r#"{"kind":"meta","slug":"bsearch-trace","title":"Binary Search · Real Execution Trace","subtitle":"nums = [1, 3, 5, 7, 9, 11], target = 7","filename":"bsearch.py","language":"python","badges":[{"text":"Time O(log n)","tone":"success"},{"text":"Space O(1)","tone":"info"}],"preset":"ppt-16x9","theme":"catppuccin-mocha"}
{"id":"init","line":2,"title":"Initialize search bounds [0, 5]","note":"Invariant: target in [lo, hi] if present","vars":{"lo":0,"hi":5},"visual":[{"kind":"array","label":"nums","values":[1,3,5,7,9,11],"pointers":[{"name":"lo","index":0,"tone":"info"},{"name":"hi","index":5,"tone":"warning"}],"ranges":[{"start":0,"end":5,"label":"[0..5]","tone":"info"}]}]}
{"id":"init_dup","line":2,"title":"Initialize search bounds [0, 5]","note":"Invariant: target in [lo, hi] if present","vars":{"lo":0,"hi":5},"visual":[{"kind":"array","label":"nums","values":[1,3,5,7,9,11],"pointers":[{"name":"lo","index":0,"tone":"info"},{"name":"hi","index":5,"tone":"warning"}],"ranges":[{"start":0,"end":5,"label":"[0..5]","tone":"info"}]}]}
{"id":"check_2","line":4,"title":"Compute mid = 2 (nums[2] = 5 < 7)","note":"Left half [0..2] strictly < 7 -> advance lo = 3","vars":{"lo":0,"mid":2,"hi":5},"visual":[{"kind":"array","label":"nums","values":[1,3,5,7,9,11],"pointers":[{"name":"lo","index":0,"tone":"info"},{"name":"mid","index":2,"tone":"accent"},{"name":"hi","index":5,"tone":"warning"}],"highlights":[{"index":2,"tone":"warning"}]}]}
{"id":"found","line":6,"title":"Found target = 7 at index 3","note":"Exact match at mid = 3!","vars":{"lo":3,"mid":3,"hi":5},"visual":[{"kind":"array","label":"nums","values":[1,3,5,7,9,11],"pointers":[{"name":"lo","index":3,"tone":"info"},{"name":"mid","index":3,"tone":"accent"},{"name":"hi","index":5,"tone":"warning"}],"highlights":[{"index":3,"tone":"success","changed":true}]}]}
"#;

    let opts = TraceCompileOptions {
      source_code: Some(source.to_string()),
      dedup: true,
      with_cover: true,
      ..TraceCompileOptions::default()
    };
    let compiled = compile_trace_jsonl(trace, &opts).expect("compile trace");
    assert_eq!(compiled.original_steps, 4);
    assert_eq!(compiled.deduped_steps, 3);
    assert_eq!(compiled.emitted_steps, 4); // cover + 3 steps
    assert!(compiled.semantic_anchors >= 3);

    let Card::Sequence(ref seq) = compiled.document.card else {
      panic!("expected sequence card");
    };
    assert!(seq.steps[0].cover.is_some());
    // Step 2 (index 2 in sequence) should synthesize semantic match anchor and `mid = 2` change pill.
    assert!(matches!(seq.steps[2].cursor, Some(Anchor::Match { .. })));
    assert!(seq.steps[3].values[0].changed);
    assert!(seq.steps[3].values[0].text.contains("0 -> 3"));

    // Must pass strict lint with ZERO errors and ZERO warnings!
    let mut engine = TextEngine::with_default_fonts();
    let report = validate_document(&compiled.document, &mut engine);
    assert!(
      report.is_strict_ok(),
      "compiled trace IR must pass strict lint: {:?}",
      report.diagnostics
    );
  }

  #[test]
  fn auto_diffs_matrix_stack_and_map_mutations_and_respects_max_steps() {
    let trace = r#"{"kind":"meta","title":"DP + Map Auto Diff","language":"rust","code":"dp[1][1] = 4;\nmap.insert(\"k\", 2);\nstack.push(9);\n"}
{"line":1,"vars":{"i":0},"visual":[{"kind":"matrix","label":"dp","rows":[[0,0],[0,0]]},{"kind":"stack","label":"st","items":[5]},{"kind":"map","label":"freq","entries":{"a":1}}]}
{"line":2,"vars":{"i":1},"visual":[{"kind":"matrix","label":"dp","rows":[[0,0],[0,4]]},{"kind":"stack","label":"st","items":[5,9]},{"kind":"map","label":"freq","entries":{"a":2,"b":1}}]}
{"line":3,"vars":{"i":2},"visual":[{"kind":"matrix","label":"dp","rows":[[0,0],[0,4]]},{"kind":"stack","label":"st","items":[5,9,11]},{"kind":"map","label":"freq","entries":{"a":2,"b":3}}]}
{"line":3,"vars":{"i":3},"visual":[{"kind":"matrix","label":"dp","rows":[[0,0],[0,7]]},{"kind":"stack","label":"st","items":[5,9,11]},{"kind":"map","label":"freq","entries":{"a":2,"b":3}}]}
"#;
    let res = compile_trace_jsonl(
      trace,
      &TraceCompileOptions {
        max_steps: Some(3),
        ..TraceCompileOptions::default()
      },
    )
    .expect("compile trace");
    assert_eq!(res.original_steps, 4);
    assert_eq!(res.emitted_steps, 3);
    assert!(res.auto_changed_cells >= 3);
    let Card::Sequence(ref seq) = res.document.card else {
      panic!("expected sequence");
    };
    let vis1 = seq.steps[1].visual.as_ref().expect("step 1 visual");
    let VisualWidget::Matrix(ref m) = vis1.items[0] else {
      panic!("expected matrix");
    };
    assert_eq!(m.active, Some(MatrixCoord { row: 1, col: 1 }));
    let VisualWidget::Stack(ref st) = vis1.items[1] else {
      panic!("expected stack");
    };
    assert!(st.changed_top);
    let VisualWidget::Map(ref mp) = vis1.items[2] else {
      panic!("expected map");
    };
    assert!(mp.entries.iter().any(|e| e.key == "a" && e.changed));
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn compiles_tree_and_graph_trace_jsonl_with_auto_diff_and_strict_lint() {
    let trace = r#"{"kind":"meta","slug":"heap-dijkstra-trace","title":"Heap Sift-Up & Dijkstra Relaxation","language":"python","code":"heap[i], heap[p] = heap[p], heap[i]\ndist[v] = min(dist[v], dist[u] + w)\n"}
{"id":"before","line":1,"title":"Before swap & relax","vars":{"i":3,"dB":"inf"},"visual":[{"kind":"tree","label":"min_heap","nodes":[2,5,4,1],"show_indices":true,"pointers":[{"name":"i","index":3,"tone":"accent"}],"active_edges":[3]},{"kind":"graph","label":"G","layout":"coords","directed":true,"nodes":[{"id":"A","badge":"d=0","x":0.15,"y":0.5},{"id":"B","badge":"d=∞","x":0.85,"y":0.5}],"edges":[["A","B",4]],"pointers":[{"name":"u","node":"A","tone":"info"}]}]}
{"id":"after","line":2,"title":"After swap & relax","vars":{"i":1,"dB":4},"visual":[{"kind":"tree","label":"min_heap","nodes":[2,1,4,5],"show_indices":true,"pointers":[{"name":"i","index":1,"tone":"accent"}],"active_edges":[1]},{"kind":"graph","label":"G","layout":"coords","directed":true,"nodes":[{"id":"A","badge":"d=0","x":0.15,"y":0.5},{"id":"B","badge":"d=4","x":0.85,"y":0.5}],"edges":[{"from":"A","to":"B","weight":4,"active":true,"tone":"accent"}],"pointers":[{"name":"u","node":"B","tone":"accent"}]}]}
"#;
    let compiled = compile_trace_jsonl(trace, &TraceCompileOptions::default()).expect("compile");
    assert_eq!(compiled.emitted_steps, 2);
    // Tree slots 1 and 3 swapped (2 mutations) + Graph node B badge updated (1 mutation) = 3
    assert!(compiled.auto_changed_cells >= 3);

    let Card::Sequence(ref seq) = compiled.document.card else {
      panic!("expected sequence");
    };
    let vis1 = seq.steps[1].visual.as_ref().expect("step 1 visual");
    let VisualWidget::Tree(ref t) = vis1.items[0] else {
      panic!("expected tree");
    };
    assert!(t.highlights.iter().any(|h| h.index == 1 && h.changed));
    assert!(t.highlights.iter().any(|h| h.index == 3 && h.changed));
    let VisualWidget::Graph(ref g) = vis1.items[1] else {
      panic!("expected graph");
    };
    assert!(g.nodes.iter().any(|n| n.id == "B" && n.changed));

    let mut engine = TextEngine::with_default_fonts();
    let report = validate_document(&compiled.document, &mut engine);
    assert!(
      report.is_strict_ok(),
      "compiled tree/graph trace must pass strict lint: {:?}",
      report.diagnostics
    );
  }
}
