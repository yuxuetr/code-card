//! Single-source-of-truth reactive workspace state for `codecard-studio`.
//!
//! Responsibilities:
//! - Holds the active IR [`Document`], raw source buffer, [`IrFormat`], [`TextEngine`],
//!   compiled [`Storyboard`] (for `sequence` cards), pure-SVG preview, and deterministic
//!   [`ValidationReport`].
//! - Enforces **`overrides` isolation**: external AI/editor updates on disk hot-reload
//!   the semantic `card` layer while preserving still-valid manual `overrides`
//!   (`annotations`, `focus_labels`, `viewport`) and surfacing `ORPHAN_OVERRIDE` warnings.
//! - Maintains an atomic Undo/Redo [`HistoryStack`] ready for Stage 3 visual edits.

use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use codecard_core::anchor::resolve_anchor;
use codecard_core::animate::{
  CompiledStoryboard, Storyboard, apply_schedule_to_document, build_storyboard, cues_from_narration,
};
use codecard_core::config::UserConfig;
use codecard_core::diagnostics::{Diagnostic, DiagnosticSeverity, ValidationReport};
use codecard_core::ir::{
  Anchor, AnchorRange, Annotation, AnnotationOverride, AnnotationPlacement, Backdrop, CameraMode,
  CameraSpec, CanvasConfig, CanvasPreset, Card, ChromeStyle, CodePane, CoverSpec, DiffCard,
  DiffMark, DiffMarkKind, DiffView, Document, FocusItem, FocusMode, FocusSpec, FoldRange,
  GradientStop, GraphEdge, GraphLayoutMode, GraphNode, GraphPointer, LinearGradientBackdrop,
  MapEntry, MatrixCoord, Meta, MetaBadge, OffsetOverride, Overrides, PointerPosition, SequenceCard,
  SequenceStep, ShadowStyle, SingleCard, SplitCard, SplitLayout, TerminalDock, ThemeConfig,
  ThemePreset, Tone, TransitionKind, ValueLens, ViewportOverride, VisualArray, VisualCellHighlight,
  VisualGraph, VisualList, VisualMap, VisualMatrix, VisualPanel, VisualPlacement, VisualPointer,
  VisualQueue, VisualRange, VisualStack, VisualTree, VisualWidget, WrapMode, prescan_ir_source,
};
use codecard_core::lint::{
  FixResult, fix_document, fix_source_hygiene, validate_document_with_options,
};
use codecard_core::render::export::{RenderedPixmap, render_svg_to_pixmap_with_fontdb};
use codecard_core::render::{SvgTarget, render_document_step_svg};
use codecard_core::source::{
  GitFileChange, GitStoryboardOptions, build_single_card_from_source, derive_slug,
  display_path_label, has_explicit_ir_extension, has_yaml_or_json_extension,
  infer_language_from_path, synthesize_git_multifile_storyboard,
};
use codecard_core::text::{
  CodeFontPolicy, DEFAULT_CODE_FONT_FAMILY, FontBundle, FontRole, TextEngine, TextRenderMode,
};
use codecard_core::theme::ResolvedBackdrop;
use codecard_core::trace::{TraceCompileOptions, compile_trace_jsonl};
use codecard_core::{IR_VERSION, IrFormat, detect_ir_format};

use crate::fonts::build_custom_font_face_css;

const SAMPLE_PPT: &str = include_str!("../../../fixtures/ppt-tokio-mutex.codecard.yaml");
const SAMPLE_PDF: &str = include_str!("../../../fixtures/pdf-lock-comparison.codecard.yaml");
const SAMPLE_DIFF: &str = include_str!("../../../fixtures/diff-auth-constant-time.codecard.yaml");
const SAMPLE_VIDEO: &str = include_str!("../../../fixtures/video-auth-refactor.codecard.json");
const SAMPLE_CAROUSEL: &str = include_str!("../../../fixtures/social-carousel-rust.codecard.yaml");
const SAMPLE_TRACE: &str = include_str!("../../../fixtures/algorithm-sliding-window.codecard.yaml");
const SAMPLE_BSEARCH: &str =
  include_str!("../../../fixtures/algorithm-binary-search.codecard.yaml");
const SAMPLE_KNAPSACK: &str = include_str!("../../../fixtures/algorithm-dp-knapsack.codecard.yaml");
const SAMPLE_HEAP: &str = include_str!("../../../fixtures/algorithm-binary-heap.codecard.yaml");
const SAMPLE_DIJKSTRA: &str = include_str!("../../../fixtures/algorithm-dijkstra.codecard.yaml");
const SAMPLE_TABS: &str = include_str!("../../../fixtures/multi-tab-fullstack.codecard.yaml");

const MAX_HISTORY_ENTRIES: usize = 64;
const SELF_WRITE_GUARD_WINDOW: Duration = Duration::from_millis(600);
const INTERACTIVE_SOURCE_IMPORT_MAX_LINES: usize = 60;

/// Card template kind offered by Studio's "New Card" action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NewCardKind {
  Single,
  Split,
  Diff,
  Sequence,
}

impl NewCardKind {
  pub const ALL: [Self; 4] = [Self::Single, Self::Split, Self::Diff, Self::Sequence];

  #[must_use]
  pub const fn id(self) -> &'static str {
    match self {
      Self::Single => "single",
      Self::Split => "split",
      Self::Diff => "diff",
      Self::Sequence => "sequence",
    }
  }

  #[must_use]
  pub const fn label(self) -> &'static str {
    match self {
      Self::Single => "New Single Card",
      Self::Split => "New Split Comparison",
      Self::Diff => "New Diff Card",
      Self::Sequence => "New Sequence Animation",
    }
  }

  #[must_use]
  pub fn from_id(raw: &str) -> Option<Self> {
    match raw.trim().to_ascii_lowercase().as_str() {
      "single" => Some(Self::Single),
      "split" => Some(Self::Split),
      "diff" => Some(Self::Diff),
      "sequence" => Some(Self::Sequence),
      _ => None,
    }
  }
}

/// Outcome returned when opening or dropping an arbitrary file path onto `CodeCard.app`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathOpenKind {
  /// Opened a native `.codecard.yaml` / `.codecard.json` / `.codecard` IR file (live-watched).
  IrFile,
  /// Imported a source code file as an unsaved single card (safe from overwriting source on Save).
  ImportedSource {
    language: String,
    total_lines: usize,
    shown_lines: usize,
    truncated: bool,
  },
  /// Compiled a `trace.jsonl` algorithm execution trace into a multi-step CodeCard sequence.
  ImportedTrace {
    original_steps: usize,
    emitted_steps: usize,
    semantic_anchors: usize,
  },
}

/// Summary returned after importing a Git commit / diff / multi-file PR storyboard in Studio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitImportSummary {
  pub range_label: String,
  pub card_kind: String,
  pub file_count: usize,
  pub step_count: usize,
}

/// Kind selector for creating a new deterministic data-structure widget inside `visual.items[]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VisualWidgetKind {
  Array,
  Matrix,
  Stack,
  Queue,
  Map,
  List,
  Tree,
  Graph,
}

impl VisualWidgetKind {
  pub const ALL: [Self; 8] = [
    Self::Array,
    Self::Matrix,
    Self::Stack,
    Self::Queue,
    Self::Map,
    Self::List,
    Self::Tree,
    Self::Graph,
  ];
}

/// Built-in golden samples bundled with Desktop Studio.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BuiltInSample {
  #[default]
  PptSingle,
  PdfSplit,
  DiffAuth,
  VideoSequence,
  SocialCarousel,
  AlgorithmTrace,
  AlgorithmBinarySearch,
  AlgorithmDpKnapsack,
  AlgorithmBinaryHeap,
  AlgorithmDijkstra,
  MultiTabFlow,
}

impl BuiltInSample {
  pub const ALL: [Self; 11] = [
    Self::PptSingle,
    Self::PdfSplit,
    Self::DiffAuth,
    Self::VideoSequence,
    Self::SocialCarousel,
    Self::AlgorithmTrace,
    Self::AlgorithmBinarySearch,
    Self::AlgorithmDpKnapsack,
    Self::AlgorithmBinaryHeap,
    Self::AlgorithmDijkstra,
    Self::MultiTabFlow,
  ];

  #[must_use]
  pub const fn id(self) -> &'static str {
    match self {
      Self::PptSingle => "ppt",
      Self::PdfSplit => "pdf",
      Self::DiffAuth => "diff",
      Self::VideoSequence => "video",
      Self::SocialCarousel => "carousel",
      Self::AlgorithmTrace => "trace",
      Self::AlgorithmBinarySearch => "bsearch",
      Self::AlgorithmDpKnapsack => "knapsack",
      Self::AlgorithmBinaryHeap => "heap",
      Self::AlgorithmDijkstra => "dijkstra",
      Self::MultiTabFlow => "tabs",
    }
  }

  #[must_use]
  pub fn from_id(raw: &str) -> Option<Self> {
    match raw.trim().to_ascii_lowercase().as_str() {
      "ppt" | "single" | "ppt-single" => Some(Self::PptSingle),
      "pdf" | "split" | "pdf-split" => Some(Self::PdfSplit),
      "diff" | "diff-auth" => Some(Self::DiffAuth),
      "video" | "sequence" | "video-sequence" => Some(Self::VideoSequence),
      "carousel" | "social" | "social-3x4" | "social-carousel" => Some(Self::SocialCarousel),
      "trace" | "algorithm" | "algorithm-trace" | "values" => Some(Self::AlgorithmTrace),
      "bsearch" | "binary-search" | "algorithm-binary-search" => Some(Self::AlgorithmBinarySearch),
      "knapsack" | "dp" | "dp-knapsack" | "algorithm-dp-knapsack" => {
        Some(Self::AlgorithmDpKnapsack)
      }
      "heap" | "tree" | "binary-heap" | "algorithm-binary-heap" => Some(Self::AlgorithmBinaryHeap),
      "dijkstra" | "graph" | "algorithm-dijkstra" => Some(Self::AlgorithmDijkstra),
      "tabs" | "multi-tab" | "multi-tab-flow" => Some(Self::MultiTabFlow),
      _ => None,
    }
  }

  #[must_use]
  pub const fn label(self) -> &'static str {
    match self {
      Self::PptSingle => "PPT 16:9 · Single Spotlight",
      Self::PdfSplit => "PDF Print · Split Comparison",
      Self::DiffAuth => "Diff · Constant-Time Auth",
      Self::VideoSequence => "Video 1080p · 3-Step Sequence",
      Self::SocialCarousel => "Social 3:4 · Cover + Carousel",
      Self::AlgorithmTrace => "Algorithm · Sliding Window",
      Self::AlgorithmBinarySearch => "Algorithm · Binary Search",
      Self::AlgorithmDpKnapsack => "Algorithm · 2D DP Knapsack",
      Self::AlgorithmBinaryHeap => "Algorithm · Binary Heap (Tree)",
      Self::AlgorithmDijkstra => "Algorithm · Dijkstra (Graph)",
      Self::MultiTabFlow => "IDE Tabs · Multi-File Fullstack",
    }
  }

  #[must_use]
  pub const fn source(self) -> &'static str {
    match self {
      Self::PptSingle => SAMPLE_PPT,
      Self::PdfSplit => SAMPLE_PDF,
      Self::DiffAuth => SAMPLE_DIFF,
      Self::VideoSequence => SAMPLE_VIDEO,
      Self::SocialCarousel => SAMPLE_CAROUSEL,
      Self::AlgorithmTrace => SAMPLE_TRACE,
      Self::AlgorithmBinarySearch => SAMPLE_BSEARCH,
      Self::AlgorithmDpKnapsack => SAMPLE_KNAPSACK,
      Self::AlgorithmBinaryHeap => SAMPLE_HEAP,
      Self::AlgorithmDijkstra => SAMPLE_DIJKSTRA,
      Self::MultiTabFlow => SAMPLE_TABS,
    }
  }

  #[must_use]
  pub const fn default_filename(self) -> &'static str {
    match self {
      Self::PptSingle => "ppt-tokio-mutex.codecard.yaml",
      Self::PdfSplit => "pdf-lock-comparison.codecard.yaml",
      Self::DiffAuth => "diff-auth-constant-time.codecard.yaml",
      Self::VideoSequence => "video-auth-refactor.codecard.json",
      Self::SocialCarousel => "social-carousel-rust.codecard.yaml",
      Self::AlgorithmTrace => "algorithm-sliding-window.codecard.yaml",
      Self::AlgorithmBinarySearch => "algorithm-binary-search.codecard.yaml",
      Self::AlgorithmDpKnapsack => "algorithm-dp-knapsack.codecard.yaml",
      Self::AlgorithmBinaryHeap => "algorithm-binary-heap.codecard.yaml",
      Self::AlgorithmDijkstra => "algorithm-dijkstra.codecard.yaml",
      Self::MultiTabFlow => "multi-tab-fullstack.codecard.yaml",
    }
  }
}

/// Severity level for Studio toast notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeLevel {
  Info,
  Success,
  Warning,
  Error,
}

/// Toast notification queued by Studio actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StudioNotice {
  pub id: u64,
  pub title: String,
  pub description: String,
  pub level: NoticeLevel,
}

/// Result of attempting to hot-reload the active file from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReloadOutcome {
  Reloaded {
    preserved_overrides: bool,
    orphan_warnings: usize,
  },
  SkippedSelfWrite,
  NoFileAttached,
  Error(String),
}

/// One atomic snapshot stored in [`HistoryStack`].
#[derive(Debug, Clone, PartialEq)]
struct HistoryEntry {
  label: String,
  raw_source: String,
  doc: Document,
  active_step: usize,
}

const COALESCE_WINDOW: Duration = Duration::from_millis(1_200);

/// Bounded Undo/Redo stack recording discrete semantic & `overrides` edits.
#[derive(Debug, Clone, Default)]
pub struct HistoryStack {
  undo: VecDeque<HistoryEntry>,
  redo: Vec<HistoryEntry>,
  last_coalesce_key: Option<String>,
  last_push_at: Option<Instant>,
}

impl HistoryStack {
  #[must_use]
  pub fn can_undo(&self) -> bool {
    !self.undo.is_empty()
  }

  #[must_use]
  pub fn can_redo(&self) -> bool {
    !self.redo.is_empty()
  }

  #[must_use]
  pub fn undo_label(&self) -> Option<&str> {
    self.undo.back().map(|e| e.label.as_str())
  }

  #[must_use]
  pub fn redo_label(&self) -> Option<&str> {
    self.redo.last().map(|e| e.label.as_str())
  }

  fn push_undo(&mut self, entry: HistoryEntry) {
    if self.undo.len() >= MAX_HISTORY_ENTRIES {
      self.undo.pop_front();
    }
    self.undo.push_back(entry);
    self.redo.clear();
    self.reset_coalesce();
  }

  fn push_undo_coalesced(&mut self, coalesce_key: &str, entry: HistoryEntry) {
    let within_window = self
      .last_push_at
      .is_some_and(|ts| ts.elapsed() < COALESCE_WINDOW);
    if within_window && self.last_coalesce_key.as_deref() == Some(coalesce_key) {
      self.last_push_at = Some(Instant::now());
      self.redo.clear();
      return;
    }
    if self.undo.len() >= MAX_HISTORY_ENTRIES {
      self.undo.pop_front();
    }
    self.undo.push_back(entry);
    self.redo.clear();
    self.last_coalesce_key = Some(coalesce_key.to_owned());
    self.last_push_at = Some(Instant::now());
  }

  fn reset_coalesce(&mut self) {
    self.last_coalesce_key = None;
    self.last_push_at = None;
  }

  fn touch_coalesce(&mut self) {
    if self.last_coalesce_key.is_some() {
      self.last_push_at = Some(Instant::now());
    }
  }

  fn clear(&mut self) {
    self.undo.clear();
    self.redo.clear();
    self.reset_coalesce();
  }
}

/// Rendered preview snapshot for the current card / step / timeline position.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewSnapshot {
  pub svg: String,
  pub width: f32,
  pub height: f32,
  pub effective_font_size: f32,
  pub visible_lines: usize,
  pub step_index: usize,
  pub step_count: usize,
  pub step_title: Option<String>,
}

/// Font loading & default-family options shared across Studio workspace switches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StudioFontOptions {
  pub default_font_family: Option<String>,
  pub editor_font_family: Option<String>,
  pub font_dirs: Vec<PathBuf>,
  pub font_files: Vec<PathBuf>,
  pub allow_system_fonts: bool,
}

impl StudioFontOptions {
  /// Builds font options from `~/.config/codecard/config.yaml` and `CODECARD_FONT*` env vars.
  #[must_use]
  pub fn from_user_config() -> Self {
    let cfg = UserConfig::load_default().unwrap_or_default();
    let mut font_dirs = cfg.font_dirs;
    for dir in UserConfig::env_font_dirs() {
      if !font_dirs.contains(&dir) {
        font_dirs.push(dir);
      }
    }
    let default_font_family = UserConfig::env_font_family().or(cfg.font_family);
    let editor_font_family = cfg
      .editor_font_family
      .map(|s| s.trim().to_owned())
      .filter(|s| !s.is_empty());
    Self {
      default_font_family,
      editor_font_family,
      font_dirs,
      font_files: cfg.font_files,
      allow_system_fonts: cfg.system_fonts,
    }
  }

  pub(crate) fn build_text_engine(&self) -> TextEngine {
    let mut bundle = FontBundle::default_bundle();
    for dir in &self.font_dirs {
      if dir.is_dir() {
        let _ = bundle.load_dir(dir);
      }
    }
    for file in &self.font_files {
      if file.is_file() {
        let _ = bundle.load_file(file);
      }
    }
    let policy = match self
      .default_font_family
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      Some(family) => CodeFontPolicy::FallbackDefault(family.to_owned()),
      None => CodeFontPolicy::DocumentOrBundled,
    };
    let mut engine = TextEngine::new(bundle)
      .with_system_font_lookup(self.allow_system_fonts)
      .with_code_font_policy(policy);
    if let Some(req) = engine.requested_code_family(None).map(str::to_owned) {
      engine.ensure_family_loaded(&req);
    }
    if let Some(ed) = self
      .editor_font_family
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      engine.ensure_family_loaded(ed);
    }
    engine
  }
}

/// Selects which pane's `focus` / `annotations` the Visual Editor targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorPaneScope {
  Primary,
  SplitLeft,
  SplitRight,
}

/// Snapshot of lines, cursor, focus spec, annotations, folds, diff marks, value lenses, and visual dock for an active Visual Editor pane.
#[derive(Debug, Clone, PartialEq)]
pub struct PaneAuthoringSnapshot {
  pub line_start: u32,
  pub lines: Vec<String>,
  pub cursor: Option<Anchor>,
  pub supports_cursor: bool,
  pub focus: Option<FocusSpec>,
  pub annotations: Vec<Annotation>,
  pub folds: Vec<FoldRange>,
  pub supports_fold: bool,
  pub diff_marks: Vec<DiffMark>,
  pub supports_diff_marks: bool,
  pub values: Vec<ValueLens>,
  pub supports_values: bool,
  pub visual: Option<VisualPanel>,
  pub supports_visual: bool,
}

/// Extracts up to 6 distinct candidate inline code tokens (calls, paths, identifiers) from one
/// line for one-click semantic token annotation authoring in `VisualCardEditor`.
#[must_use]
pub fn extract_line_tokens(line: &str) -> Vec<String> {
  let mut tokens = Vec::new();
  let bytes = line.as_bytes();
  let mut i = 0;
  while i < bytes.len() && tokens.len() < 6 {
    let b = bytes[i];
    if b.is_ascii_alphabetic() || b == b'_' {
      let start = i;
      i += 1;
      while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric()
          || matches!(bytes[i], b'_' | b'.' | b':' | b'(' | b')' | b'!'))
      {
        if bytes[i] == b')' {
          i += 1;
          break;
        }
        i += 1;
      }
      let raw = line[start..i].trim_end_matches(['.', ':', '(']);
      let is_noise = matches!(
        raw,
        "let" | "mut" | "pub" | "fn" | "const" | "var" | "if" | "else" | "for" | "in" | "return"
      );
      if raw.len() >= 2 && !is_noise && !tokens.iter().any(|t| t == raw) {
        tokens.push(raw.to_owned());
      }
    } else {
      i += 1;
    }
  }
  tokens
}

/// Resolves an [`Anchor`] to its inclusive 1-based display `(start_line, end_line)` bounds.
#[must_use]
pub fn resolve_anchor_line_bounds(
  anchor: &Anchor,
  lines: &[String],
  line_start: u32,
) -> Option<(u32, u32)> {
  let first = line_start.max(1);
  let res = resolve_anchor(anchor, lines, first).ok()?;
  Some((
    first.saturating_add(res.start_line as u32),
    first.saturating_add(res.end_line as u32),
  ))
}

/// Resolves an [`Anchor`] against current pane lines, returning a compact line badge
/// (e.g. `L22` or `L19–L23`) on success or a brief error string when broken.
pub fn resolve_anchor_badge(
  anchor: &Anchor,
  lines: &[String],
  line_start: u32,
) -> Result<String, String> {
  let first = line_start.max(1);
  let res = resolve_anchor(anchor, lines, first).map_err(|e| e.message)?;
  let lo = first.saturating_add(res.start_line as u32);
  let hi = first.saturating_add(res.end_line as u32);
  if lo == hi {
    Ok(format!("L{lo}"))
  } else {
    Ok(format!("L{lo}–L{hi}"))
  }
}

/// Synthesizes a semantic `match` (single line) or `range` (multi-line) [`Anchor`]
/// for 0-based `start_idx..=end_idx`, verifying round-trip resolution via `resolve_anchor`
/// and falling back to line numbers only when the selected line(s) are blank or ambiguous.
#[must_use]
pub fn synthesize_line_anchor(
  lines: &[String],
  line_start: u32,
  start_idx: usize,
  end_idx: usize,
) -> Anchor {
  let first_display = line_start.max(1);
  let lo = start_idx.min(end_idx);
  let hi = start_idx.max(end_idx);
  if lines.is_empty() || hi >= lines.len() {
    return Anchor::Line {
      line: first_display.saturating_add(lo as u32),
    };
  }

  if lo == hi {
    if let Some(pattern) = extract_line_snippet(&lines[lo]) {
      let occ = count_occurrences_before(lines, lo, &pattern) + 1;
      let total: usize = lines.iter().map(|l| l.matches(&pattern).count()).sum();
      let candidate = Anchor::Match {
        pattern,
        occurrence: if total > 1 { Some(occ) } else { None },
      };
      if let Ok(res) = resolve_anchor(&candidate, lines, first_display)
        && res.start_line == lo
        && res.end_line == lo
      {
        return candidate;
      }
    }
    return Anchor::Line {
      line: first_display.saturating_add(lo as u32),
    };
  }

  if let (Some(start_match), Some(end_match)) = (
    extract_line_snippet(&lines[lo]),
    extract_line_snippet(&lines[hi]),
  ) {
    let start_occ = count_line_matches_before(lines, lo, &start_match) + 1;
    let total_start = lines.iter().filter(|l| l.contains(&start_match)).count();
    let end_occ = count_line_matches_in_range(lines, lo, hi, &end_match) + 1;
    let total_end = lines[lo..]
      .iter()
      .filter(|l| l.contains(&end_match))
      .count();
    let candidate = Anchor::Range {
      range: AnchorRange {
        start_match,
        end_match,
        start_occurrence: if total_start > 1 {
          Some(start_occ)
        } else {
          None
        },
        end_occurrence: if total_end > 1 { Some(end_occ) } else { None },
      },
    };
    if let Ok(res) = resolve_anchor(&candidate, lines, first_display)
      && res.start_line == lo
      && res.end_line == hi
    {
      return candidate;
    }
  }

  Anchor::Lines {
    lines: [
      first_display.saturating_add(lo as u32),
      first_display.saturating_add(hi as u32),
    ],
  }
}

/// Synthesizes a semantic inline token `match` [`Anchor`] for a new annotation on `line_idx`.
#[must_use]
pub fn synthesize_token_anchor(lines: &[String], line_start: u32, line_idx: usize) -> Anchor {
  let first_display = line_start.max(1);
  if let Some(line) = lines.get(line_idx)
    && let Some(token) = extract_inline_token(line)
  {
    let occ = count_occurrences_before(lines, line_idx, &token) + 1;
    let total: usize = lines.iter().map(|l| l.matches(&token).count()).sum();
    let candidate = Anchor::Match {
      pattern: token,
      occurrence: if total > 1 { Some(occ) } else { None },
    };
    if let Ok(res) = resolve_anchor(&candidate, lines, first_display)
      && res.start_line == line_idx
    {
      return candidate;
    }
  }
  synthesize_line_anchor(lines, first_display, line_idx, line_idx)
}

/// Formats a compact human-readable label for an [`Anchor`].
#[must_use]
pub fn format_anchor_summary(anchor: &Anchor) -> String {
  match anchor {
    Anchor::Line { line } => format!("L{line}"),
    Anchor::Lines { lines: [a, b] } => format!("L{a}..L{b}"),
    Anchor::Match {
      pattern,
      occurrence,
    } => {
      if let Some(occ) = occurrence
        && *occ > 1
      {
        format!("match \"{pattern}\" (#{occ})")
      } else {
        format!("match \"{pattern}\"")
      }
    }
    Anchor::Range { range } => {
      format!("range \"{}\" .. \"{}\"", range.start_match, range.end_match)
    }
  }
}

fn extract_line_snippet(line: &str) -> Option<String> {
  let trimmed = line.trim();
  if trimmed.is_empty() {
    return None;
  }
  // Keep full short lines intact; clip very long lines cleanly on UTF-8 char boundary.
  let max_chars = 44;
  let snippet: String = trimmed.chars().take(max_chars).collect();
  let clean = snippet.trim().to_owned();
  (!clean.is_empty()).then_some(clean)
}

fn extract_inline_token(line: &str) -> Option<String> {
  let trimmed = line.trim();
  if trimmed.is_empty() {
    return None;
  }
  // Prefer a call/member expression like `guard.snapshot()` or identifier >= 3 chars.
  let mut best: Option<&str> = None;
  let bytes = trimmed.as_bytes();
  let mut i = 0;
  while i < bytes.len() {
    let is_start = bytes[i].is_ascii_alphabetic() || bytes[i] == b'_';
    if is_start {
      let start = i;
      while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric()
          || matches!(bytes[i], b'_' | b'.' | b':' | b'(' | b')'))
      {
        i += 1;
      }
      let cand = trimmed[start..i].trim_end_matches(['.', ':']);
      let is_kw = matches!(
        cand,
        "let" | "mut" | "pub" | "fn" | "async" | "const" | "var" | "for" | "if" | "else" | "return"
      );
      if cand.len() >= 3 && !is_kw {
        if cand.contains('.') || cand.contains('(') {
          return Some(cand.to_owned());
        }
        if best.is_none_or(|prev| cand.len() > prev.len()) {
          best = Some(cand);
        }
      }
    } else {
      i += 1;
    }
  }
  best
    .map(ToOwned::to_owned)
    .or_else(|| extract_line_snippet(line))
}

fn count_occurrences_before(lines: &[String], target_idx: usize, pattern: &str) -> usize {
  let mut count = 0usize;
  for line in lines.iter().take(target_idx) {
    let mut from = 0usize;
    while let Some(rel) = line[from..].find(pattern) {
      count += 1;
      from += rel + pattern.len().max(1);
    }
  }
  count
}

fn count_line_matches_before(lines: &[String], target_idx: usize, pattern: &str) -> usize {
  lines
    .iter()
    .take(target_idx)
    .filter(|line| line.contains(pattern))
    .count()
}

fn count_line_matches_in_range(
  lines: &[String],
  start_idx: usize,
  end_idx: usize,
  pattern: &str,
) -> usize {
  lines
    .iter()
    .skip(start_idx)
    .take(end_idx.saturating_sub(start_idx))
    .filter(|line| line.contains(pattern))
    .count()
}

/// Complete Studio workspace state.
pub struct StudioWorkspace {
  pub file_path: Option<PathBuf>,
  pub active_sample: Option<BuiltInSample>,
  pub format: IrFormat,
  pub raw_source: String,
  pub doc: Document,
  pub dirty: bool,
  pub active_step: usize,
  pub preview_time_ms: u64,
  pub parse_error: Option<String>,
  pub parse_error_report: Option<ValidationReport>,
  pub lint_report: ValidationReport,
  pub preview: PreviewSnapshot,
  pub storyboard: Option<Storyboard>,
  pub compiled_storyboard: Option<CompiledStoryboard>,
  pub history: HistoryStack,
  pub user_default_theme: Option<ThemePreset>,
  text_engine: TextEngine,
  font_options: StudioFontOptions,
  custom_font_css: String,
  loaded_face_count: usize,
  last_self_write_at: Option<Instant>,
  last_disk_source: Option<String>,
}

impl StudioWorkspace {
  /// Opens one of the 4 built-in golden samples (strict bundled fonts).
  pub fn from_sample(sample: BuiltInSample) -> Result<Self, String> {
    Self::from_sample_with_fonts(sample, StudioFontOptions::default())
  }

  /// Opens one of the 4 built-in golden samples using explicit font options.
  pub fn from_sample_with_fonts(
    sample: BuiltInSample,
    font_options: StudioFontOptions,
  ) -> Result<Self, String> {
    let mut ws = Self::from_raw_source_with_fonts(sample.source().to_owned(), None, font_options)?;
    ws.active_sample = Some(sample);
    Ok(ws)
  }

  /// Opens a `.codecard.yaml` / `.codecard.json` / `.codecard` file from disk.
  pub fn from_file(path: impl AsRef<Path>) -> Result<Self, String> {
    Self::from_file_with_fonts(path, StudioFontOptions::default())
  }

  /// Opens a `.codecard` file from disk using explicit font options.
  pub fn from_file_with_fonts(
    path: impl AsRef<Path>,
    font_options: StudioFontOptions,
  ) -> Result<Self, String> {
    let path_buf = path.as_ref().to_path_buf();
    let raw = std::fs::read_to_string(&path_buf)
      .map_err(|e| format!("failed to read {}: {e}", path_buf.display()))?;
    let mut ws = Self::from_raw_source_with_fonts(raw.clone(), Some(path_buf), font_options)?;
    ws.last_disk_source = Some(raw);
    Ok(ws)
  }

  /// Creates a clean, zero-lint-warning starter card of `kind` honoring user default theme/font.
  pub fn new_card_with_fonts(
    kind: NewCardKind,
    font_options: StudioFontOptions,
  ) -> Result<Self, String> {
    let preferred_theme = if cfg!(test) && std::env::var_os("CODECARD_CONFIG").is_none() {
      ThemePreset::TokyoNight
    } else {
      UserConfig::env_theme()
        .ok()
        .flatten()
        .or_else(|| UserConfig::load_default().ok().and_then(|c| c.theme))
        .unwrap_or(ThemePreset::TokyoNight)
    };
    let doc = build_new_starter_document(
      kind,
      preferred_theme,
      font_options.default_font_family.clone(),
    );
    let raw = doc.to_yaml().map_err(|e| e.to_string())?;
    let mut ws = Self::from_raw_source_with_fonts(raw, None, font_options)?;
    ws.dirty = true;
    Ok(ws)
  }

  /// Imports any UTF-8 source code file (`.rs`, `.ts`, `.py`, `.go`, ...) directly into an
  /// editable unsaved Single card (`file_path = None` so `Save` never overwrites the source file).
  pub fn import_source_file_with_fonts(
    path: impl AsRef<Path>,
    font_options: StudioFontOptions,
  ) -> Result<(Self, PathOpenKind), String> {
    let path_ref = path.as_ref();
    let bytes = std::fs::read(path_ref)
      .map_err(|e| format!("failed to read '{}': {e}", path_ref.display()))?;
    if bytes.iter().take(4096).any(|&b| b == 0) {
      return Err(format!(
        "'{}' appears to be a binary file and cannot be imported as code",
        path_ref.display()
      ));
    }
    let content = String::from_utf8(bytes)
      .map_err(|_| format!("'{}' is not valid UTF-8 source text", path_ref.display()))?;
    let preferred_theme = if cfg!(test) && std::env::var_os("CODECARD_CONFIG").is_none() {
      ThemePreset::TokyoNight
    } else {
      UserConfig::env_theme()
        .ok()
        .flatten()
        .or_else(|| UserConfig::load_default().ok().and_then(|c| c.theme))
        .unwrap_or(ThemePreset::TokyoNight)
    };

    let imported = build_single_card_from_source(
      path_ref,
      &content,
      None,
      Some(INTERACTIVE_SOURCE_IMPORT_MAX_LINES),
      CanvasPreset::Ppt16x9,
      preferred_theme,
      font_options.default_font_family.clone(),
    )?;
    let raw = imported.document.to_yaml().map_err(|e| e.to_string())?;
    let mut ws = Self::from_raw_source_with_fonts(raw, None, font_options)?;
    ws.dirty = true;
    Ok((
      ws,
      PathOpenKind::ImportedSource {
        language: imported.language.to_owned(),
        total_lines: imported.total_lines,
        shown_lines: imported.shown_lines,
        truncated: imported.truncated,
      },
    ))
  }

  /// Imports a `trace.jsonl` algorithm execution stream into an editable unsaved CodeCard workspace.
  pub fn import_trace_file_with_fonts(
    path: impl AsRef<Path>,
    font_options: StudioFontOptions,
  ) -> Result<(Self, PathOpenKind), String> {
    let path_ref = path.as_ref();
    let raw_trace = std::fs::read_to_string(path_ref)
      .map_err(|e| format!("failed to read trace '{}': {e}", path_ref.display()))?;
    let preferred_theme = if cfg!(test) && std::env::var_os("CODECARD_CONFIG").is_none() {
      ThemePreset::TokyoNight
    } else {
      UserConfig::env_theme()
        .ok()
        .flatten()
        .or_else(|| UserConfig::load_default().ok().and_then(|c| c.theme))
        .unwrap_or(ThemePreset::TokyoNight)
    };
    let opts = TraceCompileOptions {
      theme: Some(preferred_theme),
      font_family: font_options.default_font_family.clone(),
      dedup: true,
      ..TraceCompileOptions::default()
    };
    let compiled = compile_trace_jsonl(&raw_trace, &opts).map_err(|e| e.to_string())?;
    let yaml = compiled.document.to_yaml().map_err(|e| e.to_string())?;
    let mut ws = Self::from_raw_source_with_fonts(yaml, None, font_options)?;
    ws.dirty = true;
    Ok((
      ws,
      PathOpenKind::ImportedTrace {
        original_steps: compiled.original_steps,
        emitted_steps: compiled.emitted_steps,
        semantic_anchors: compiled.semantic_anchors,
      },
    ))
  }

  /// Smart file loader for Finder double-clicks, CLI paths, and drag-and-drop:
  /// opens `.codecard*` or valid IR `.yaml`/`.json` files with live hot-reload watching,
  /// compiles `.jsonl` algorithm traces via `codecard-core::trace`,
  /// and automatically converts any other UTF-8 source code file into a Single card.
  pub fn open_or_import_path_with_fonts(
    path: impl AsRef<Path>,
    font_options: StudioFontOptions,
  ) -> Result<(Self, PathOpenKind), String> {
    let path_ref = path.as_ref();
    if is_trace_jsonl_path(path_ref) {
      return Self::import_trace_file_with_fonts(path_ref, font_options);
    }
    if has_explicit_ir_extension(path_ref) {
      let ws = Self::from_file_with_fonts(path_ref, font_options)?;
      return Ok((ws, PathOpenKind::IrFile));
    }
    if has_yaml_or_json_extension(path_ref)
      && let Ok(raw) = std::fs::read_to_string(path_ref)
      && Document::parse(&raw).is_ok()
    {
      let mut ws =
        Self::from_raw_source_with_fonts(raw.clone(), Some(path_ref.to_path_buf()), font_options)?;
      ws.last_disk_source = Some(raw);
      return Ok((ws, PathOpenKind::IrFile));
    }
    Self::import_source_file_with_fonts(path_ref, font_options)
  }

  /// Imports a Git commit, range (`HEAD~1..HEAD`), `STAGED`, or `WORKTREE` diff directly
  /// into the active workspace (multi-file Cover + IDE Tabs `sequence` storyboard or
  /// single-file `diff` card) with full atomic Undo/Redo support.
  pub fn import_git_in_place(
    &mut self,
    repo_or_file: &Path,
    git_range: &str,
    multi_file: bool,
    max_steps: usize,
  ) -> Result<GitImportSummary, String> {
    let (repo_root, rel_opt) = resolve_studio_git_repo(repo_or_file)?;
    let trimmed = git_range.trim();
    let range_label = if trimmed.is_empty() {
      studio_default_git_range(&repo_root)
    } else {
      trimmed.to_owned()
    };

    let preferred_theme = self.doc.theme.preset;
    let font_family = self
      .doc
      .theme
      .font_family
      .clone()
      .or_else(|| self.font_options.default_font_family.clone());

    let (next_doc, file_count) = if multi_file {
      let (changes, commit_subject) = studio_collect_git_changes(&repo_root, &range_label)?;
      let count = changes.len();
      let doc = synthesize_git_multifile_storyboard(
        &changes,
        &GitStoryboardOptions {
          range_label: range_label.clone(),
          commit_subject,
          max_steps: max_steps.clamp(2, 20),
          preset: CanvasPreset::Video16x9,
          theme: preferred_theme,
          font_family,
          focus_mode: FocusMode::Spotlight,
          dedent: true,
          slug: None,
          title: None,
        },
      )?;
      (doc, count)
    } else {
      let target_rel = match rel_opt {
        Some(rel) if !rel.is_empty() => rel,
        _ => {
          let (changes, _) = studio_collect_git_changes(&repo_root, &range_label)?;
          changes
            .into_iter()
            .next()
            .map(|c| c.path)
            .ok_or_else(|| format!("no changed text files found in '{range_label}'"))?
        }
      };
      let patch = studio_git_file_patch(&repo_root, &range_label, &target_rel)?;
      if patch.trim().is_empty() {
        return Err(format!(
          "no git diff hunks found for '{target_rel}' in '{range_label}'"
        ));
      }
      let target_path = Path::new(&target_rel);
      let display_name = display_path_label(target_path);
      let language = infer_language_from_path(target_path).to_owned();
      let doc = Document {
        version: IR_VERSION.to_owned(),
        meta: Meta {
          slug: derive_slug(target_path, Some(&range_label)),
          title: format!("{display_name} ({range_label})"),
          subtitle: None,
          badges: Vec::new(),
          caption: None,
          watermark: None,
          alt: None,
          forbidden: Vec::new(),
          allow_placeholders: false,
        },
        canvas: CanvasConfig {
          preset: CanvasPreset::Ppt16x9,
          transparent: true,
          min_font_size: Some(CanvasPreset::Ppt16x9.recommended_min_font_size()),
          ..CanvasConfig::default()
        },
        theme: ThemeConfig {
          preset: preferred_theme,
          font_family,
          ..ThemeConfig::default()
        },
        card: Card::Diff(DiffCard {
          filename: Some(display_name),
          language,
          line_start: 1,
          view: DiffView::WordInline,
          before: None,
          after: None,
          patch: Some(patch),
          focus: None,
          annotations: Vec::new(),
          terminal: None,
        }),
        overrides: Overrides::default(),
      };
      (doc, 1)
    };

    let raw_yaml = next_doc.to_yaml().map_err(|e| e.to_string())?;
    let card_kind = next_doc.card.kind_str().to_owned();
    let step_count = match &next_doc.card {
      Card::Sequence(seq) => seq.steps.len(),
      _ => 1,
    };

    self.history.push_undo(HistoryEntry {
      label: format!("Import Git ({range_label})"),
      raw_source: self.raw_source.clone(),
      doc: self.doc.clone(),
      active_step: self.active_step,
    });
    self.file_path = None;
    self.active_sample = None;
    self.format = IrFormat::Yaml;
    self.doc = next_doc;
    self.raw_source = raw_yaml;
    self.dirty = true;
    self.active_step = 0;
    self.preview_time_ms = 0;
    self.parse_error = None;
    self.parse_error_report = None;
    self.rebuild_derived()?;

    Ok(GitImportSummary {
      range_label,
      card_kind,
      file_count,
      step_count,
    })
  }

  /// Constructs a workspace from raw YAML or JSON IR text (strict bundled fonts).
  pub fn from_raw_source(raw_source: String, file_path: Option<PathBuf>) -> Result<Self, String> {
    Self::from_raw_source_with_fonts(raw_source, file_path, StudioFontOptions::default())
  }

  /// Constructs a workspace from raw YAML or JSON IR text with custom font options.
  pub fn from_raw_source_with_fonts(
    raw_source: String,
    file_path: Option<PathBuf>,
    font_options: StudioFontOptions,
  ) -> Result<Self, String> {
    let format = detect_ir_format(&raw_source);
    let doc = Document::parse(&raw_source).map_err(|e| e.to_string())?;
    let mut text_engine = font_options.build_text_engine();
    let lint_report = build_full_lint_report(&raw_source, &doc, &mut text_engine);
    let (storyboard, compiled_storyboard, preview) =
      build_preview(&doc, 0, None, &mut text_engine)?;
    let custom_font_css = build_custom_font_face_css(text_engine.bundle());
    let loaded_face_count = text_engine.bundle().faces().len();
    let user_default_theme = if cfg!(test) && std::env::var_os("CODECARD_CONFIG").is_none() {
      None
    } else {
      UserConfig::env_theme()
        .ok()
        .flatten()
        .or_else(|| UserConfig::load_default().ok().and_then(|c| c.theme))
    };

    Ok(Self {
      file_path,
      active_sample: None,
      format,
      raw_source,
      doc,
      dirty: false,
      active_step: 0,
      preview_time_ms: 0,
      parse_error: None,
      parse_error_report: None,
      lint_report,
      preview,
      storyboard,
      compiled_storyboard,
      history: HistoryStack::default(),
      user_default_theme,
      text_engine,
      font_options,
      custom_font_css,
      loaded_face_count,
      last_self_write_at: None,
      last_disk_source: None,
    })
  }

  /// Returns a concise human-readable file or sample name for the window title & topbar.
  #[must_use]
  pub fn display_name(&self) -> String {
    if let Some(ref path) = self.file_path
      && let Some(name) = path.file_name().and_then(|s| s.to_str())
    {
      return name.to_owned();
    }
    if let Some(sample) = self.active_sample {
      return sample.default_filename().to_owned();
    }
    format!("{}.codecard.yaml", self.doc.meta.slug)
  }

  /// Returns the currently active validation report (parse error takes precedence over lint).
  #[must_use]
  pub fn effective_report(&self) -> &ValidationReport {
    self
      .parse_error_report
      .as_ref()
      .unwrap_or(&self.lint_report)
  }

  /// Returns the total number of manual `overrides` entries currently active.
  #[must_use]
  pub fn overrides_count(&self) -> usize {
    let mut count = self.doc.overrides.annotations.len() + self.doc.overrides.focus_labels.len();
    if self.doc.overrides.viewport.is_some() {
      count += 1;
    }
    count
  }

  /// Returns the total duration in milliseconds for `sequence` cards (`0` for static cards).
  #[must_use]
  pub fn total_duration_ms(&self) -> u64 {
    self
      .storyboard
      .as_ref()
      .map_or(0, |sb| sb.total_duration_ms)
  }

  /// Returns how many steps in a `sequence` card currently contain non-empty `narration`.
  #[must_use]
  pub fn narration_step_count(&self) -> usize {
    match &self.doc.card {
      Card::Sequence(seq) => seq
        .steps
        .iter()
        .filter(|s| s.narration.as_deref().is_some_and(|n| !n.trim().is_empty()))
        .count(),
      _ => 0,
    }
  }

  /// Returns a mutable reference to the shared [`TextEngine`] for export tasks.
  pub fn text_engine_mut(&mut self) -> &mut TextEngine {
    &mut self.text_engine
  }

  /// Returns active Studio font options (preserved across file/sample switches).
  #[must_use]
  pub fn font_options(&self) -> &StudioFontOptions {
    &self.font_options
  }

  /// Returns dynamically generated `@font-face` CSS for loaded custom `.ttf`/`.otf` faces.
  #[must_use]
  pub fn custom_font_face_css(&self) -> &str {
    &self.custom_font_css
  }

  /// Returns the effective rendered code font family name (e.g. `"Monaco"` or `"JetBrains Mono"`).
  #[must_use]
  pub fn active_code_font_family(&self) -> String {
    self
      .text_engine
      .primary_family(FontRole::Code, self.doc.theme.font_family.as_deref())
  }

  /// Returns the human-readable label for the implicit `Default (...)` font option.
  #[must_use]
  pub fn default_code_font_label(&self) -> String {
    let fallback = self
      .font_options
      .default_font_family
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .unwrap_or(DEFAULT_CODE_FONT_FAMILY);
    format!("Default ({fallback})")
  }

  /// Returns sorted unique monospace code font choices combining bundled, loaded custom,
  /// discovered local system fonts, and any family currently referenced in the active IR.
  #[must_use]
  pub fn available_code_fonts(&self, system_mono: &[String]) -> Vec<String> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();

    let mut push_unique = |name: &str| {
      let trimmed = name.trim();
      if trimmed.is_empty() {
        return;
      }
      if seen.insert(trimmed.to_ascii_lowercase()) {
        out.push(trimmed.to_owned());
      }
    };

    push_unique(DEFAULT_CODE_FONT_FAMILY);
    if let Some(ref cur) = self.doc.theme.font_family {
      push_unique(cur);
    }
    if let Some(ref def) = self.font_options.default_font_family {
      push_unique(def);
    }
    if let Some(ref ed) = self.font_options.editor_font_family {
      push_unique(ed);
    }
    for loaded in self.text_engine.loaded_families() {
      if !loaded.bundled {
        push_unique(&loaded.family);
      }
    }
    for sys in system_mono {
      push_unique(sys);
    }
    out.sort_by_key(|a| a.to_ascii_lowercase());
    out
  }

  /// Updates `theme.font_family` with atomic Undo/Redo support and refreshes custom `@font-face` CSS.
  pub fn set_font_family(&mut self, font_family: Option<String>) -> Result<(), String> {
    let cleaned = font_family
      .map(|s| s.trim().to_owned())
      .filter(|s| !s.is_empty());
    let label = match cleaned.as_deref() {
      Some(name) => format!("Font {name}"),
      None => "Font Default".to_owned(),
    };
    if let Some(ref name) = cleaned {
      self.text_engine.ensure_family_loaded(name);
    }
    self.mutate_document(&label, |doc| {
      doc.theme.font_family = cleaned;
    })
  }

  /// Loads a local `.ttf`/`.otf`/`.ttc` font file into Studio and immediately activates
  /// its primary family on the current document (with atomic Undo/Redo).
  pub fn load_custom_font_file(&mut self, path: &Path) -> Result<String, String> {
    let families = self
      .text_engine
      .load_font_file(path)
      .map_err(|e| format!("failed to load font '{}': {e}", path.display()))?;
    let path_buf = path.to_path_buf();
    if !self.font_options.font_files.contains(&path_buf) {
      self.font_options.font_files.push(path_buf);
    }
    self.loaded_face_count = self.text_engine.bundle().faces().len();
    self.custom_font_css = build_custom_font_face_css(self.text_engine.bundle());
    let primary = families
      .into_iter()
      .next()
      .ok_or_else(|| format!("no font family found in '{}'", path.display()))?;
    self.set_font_family(Some(primary.clone()))?;
    Ok(primary)
  }

  /// Ensures `family` is loaded into the bundled font database and refreshes `@font-face`
  /// CSS when new custom/system faces are discovered (never dirties the IR document).
  pub fn ensure_font_family_loaded(&mut self, family: &str) {
    let trimmed = family.trim();
    if trimmed.is_empty() {
      return;
    }
    self.text_engine.ensure_family_loaded(trimmed);
    let cur_faces = self.text_engine.bundle().faces().len();
    if cur_faces != self.loaded_face_count {
      self.loaded_face_count = cur_faces;
      self.custom_font_css = build_custom_font_face_css(self.text_engine.bundle());
    }
  }

  /// Updates the Studio editor code font preference (`None` = follow active card code font)
  /// and preloads any referenced custom/system face for `@font-face` injection without
  /// mutating or dirtying the active IR document.
  pub fn set_editor_font_family(&mut self, font_family: Option<String>) {
    let cleaned = font_family
      .map(|s| s.trim().to_owned())
      .filter(|s| !s.is_empty());
    if let Some(ref name) = cleaned {
      self.ensure_font_family_loaded(name);
    }
    self.font_options.editor_font_family = cleaned;
  }

  /// Loads a local `.ttf`/`.otf`/`.ttc` font file specifically for Studio's code editors
  /// (Visual & IR Source) without mutating or dirtying the active card's `theme.font_family`.
  pub fn load_font_file_for_editor(&mut self, path: &Path) -> Result<String, String> {
    let families = self
      .text_engine
      .load_font_file(path)
      .map_err(|e| format!("failed to load font '{}': {e}", path.display()))?;
    let path_buf = path.to_path_buf();
    if !self.font_options.font_files.contains(&path_buf) {
      self.font_options.font_files.push(path_buf);
    }
    self.loaded_face_count = self.text_engine.bundle().faces().len();
    self.custom_font_css = build_custom_font_face_css(self.text_engine.bundle());
    let primary = families
      .into_iter()
      .next()
      .ok_or_else(|| format!("no font family found in '{}'", path.display()))?;
    self.font_options.editor_font_family = Some(primary.clone());
    Ok(primary)
  }

  /// Updates the global default card code font (`None` = built-in `JetBrains Mono`) and
  /// refreshes the preview in place without modifying or dirtying the active IR document.
  pub fn set_default_card_font_family(
    &mut self,
    font_family: Option<String>,
  ) -> Result<(String, Option<PathBuf>), String> {
    let cleaned = font_family
      .map(|s| s.trim().to_owned())
      .filter(|s| !s.is_empty());
    let policy = match cleaned.as_deref() {
      Some(name) => {
        self.text_engine.ensure_family_loaded(name);
        CodeFontPolicy::FallbackDefault(name.to_owned())
      }
      None => CodeFontPolicy::DocumentOrBundled,
    };
    self.font_options.default_font_family = cleaned.clone();
    self.text_engine.set_code_font_policy(policy);
    self.rebuild_derived()?;
    let saved_path = if cfg!(test) {
      None
    } else {
      let mut cfg = UserConfig::load_default().unwrap_or_default();
      cfg.font_family = cleaned.clone();
      for file in &self.font_options.font_files {
        if !cfg.font_files.contains(file) {
          cfg.font_files.push(file.clone());
        }
      }
      for dir in &self.font_options.font_dirs {
        if !cfg.font_dirs.contains(dir) {
          cfg.font_dirs.push(dir.clone());
        }
      }
      Some(cfg.save_default()?)
    };
    let effective = cleaned.unwrap_or_else(|| DEFAULT_CODE_FONT_FAMILY.to_owned());
    Ok((effective, saved_path))
  }

  /// Persists the currently active code font (and any custom loaded font paths) to
  /// `~/.config/codecard/config.yaml` as the user's global default.
  pub fn save_active_font_as_default(&mut self) -> Result<(String, PathBuf), String> {
    let active = self.active_code_font_family();
    let mut cfg = UserConfig::load_default().unwrap_or_default();
    cfg.font_family = Some(active.clone());
    for file in &self.font_options.font_files {
      if !cfg.font_files.contains(file) {
        cfg.font_files.push(file.clone());
      }
    }
    for dir in &self.font_options.font_dirs {
      if !cfg.font_dirs.contains(dir) {
        cfg.font_dirs.push(dir.clone());
      }
    }
    let path = cfg.save_default()?;
    self.font_options.default_font_family = Some(active.clone());
    self
      .text_engine
      .set_code_font_policy(CodeFontPolicy::FallbackDefault(active.clone()));
    Ok((active, path))
  }

  /// Rasterizes the active card (or active sequence step / scrubbed frame) at `scale`
  /// using `UsvgExact` precision for PNG clipboard copy and raster export.
  pub fn render_current_pixmap(&mut self, scale: f32) -> Result<RenderedPixmap, String> {
    let svg = if let Some(ref compiled) = self.compiled_storyboard {
      compiled.render_svg_at(
        self.preview_time_ms,
        TextRenderMode::UsvgExact,
        SvgTarget::Raster,
      )
    } else if let Some(ref sb) = self.storyboard {
      sb.render_step_svg(
        self.active_step,
        TextRenderMode::UsvgExact,
        SvgTarget::Raster,
      )
      .map_err(|e| e.to_string())?
    } else {
      render_document_step_svg(&self.doc, 0, &mut self.text_engine, SvgTarget::Raster)
        .map_err(|e| e.to_string())?
    };
    let fontdb = self.text_engine.usvg_fontdb();
    render_svg_to_pixmap_with_fontdb(&svg, fontdb, scale).map_err(|e| e.to_string())
  }

  /// Renders the active card / sequence step to lossless PNG bytes at `scale`.
  pub fn render_current_png_bytes(&mut self, scale: f32) -> Result<Vec<u8>, String> {
    self
      .render_current_pixmap(scale)?
      .encode_png()
      .map_err(|e| e.to_string())
  }

  /// Locates a best-effort 1-based line number in `raw_source` for any lint or schema
  /// [`Diagnostic`], falling back from explicit `diag.line` to matching `diag.path` keys.
  #[must_use]
  pub fn locate_diagnostic_line(&self, diag: &Diagnostic) -> Option<usize> {
    if let Some(line) = diag.line {
      return Some(line);
    }
    let path = diag.path.as_deref()?;
    let segments: Vec<&str> = path
      .split('.')
      .filter(|s| !s.is_empty())
      .map(|s| s.split('[').next().unwrap_or(s))
      .collect();
    let needle = segments.last().copied()?;
    if needle.is_empty() {
      return None;
    }
    let yaml_key = format!("{needle}:");
    let json_key = format!("\"{needle}\"");
    for (idx, line) in self.raw_source.lines().enumerate() {
      let trimmed = line.trim_start();
      if trimmed.starts_with(&yaml_key)
        || trimmed.contains(&json_key)
        || trimmed.contains(&format!("- {yaml_key}"))
      {
        return Some(idx + 1);
      }
    }
    None
  }

  /// Persists the currently active `theme.preset` to `~/.config/codecard/config.yaml`
  /// as the user's global default theme without disturbing font settings.
  pub fn save_active_theme_as_default(&mut self) -> Result<(ThemePreset, PathBuf), String> {
    let preset = self.doc.theme.preset;
    let mut cfg = UserConfig::load_default().unwrap_or_default();
    cfg.theme = Some(preset);
    let path = cfg.save_default()?;
    self.user_default_theme = Some(preset);
    Ok((preset, path))
  }

  /// Updates `theme.preset` with atomic Undo/Redo support.
  pub fn set_theme_preset(&mut self, preset: ThemePreset) -> Result<(), String> {
    self.mutate_document(&format!("Theme {}", preset.label()), |doc| {
      doc.theme.preset = preset;
    })
  }

  /// Updates `canvas.backdrop` (preset gradient or `None`) with atomic Undo/Redo support.
  pub fn set_backdrop(&mut self, backdrop: Option<Backdrop>) -> Result<(), String> {
    let label = match backdrop {
      Some(Backdrop::Preset(p)) => format!("Backdrop {}", p.label()),
      Some(Backdrop::Linear(_)) => "Backdrop Custom Gradient".to_owned(),
      None => "Backdrop None".to_owned(),
    };
    self.mutate_document(&label, |doc| {
      doc.canvas.backdrop = backdrop;
    })
  }

  /// Extracts editable `(angle, start_hex, end_hex, optional_mid_hex, radius)` for the
  /// Studio Custom Gradient editor, seeding from the currently active preset if any.
  #[must_use]
  pub fn active_linear_backdrop_params(&self) -> (f32, String, String, Option<String>, f32) {
    match &self.doc.canvas.backdrop {
      Some(Backdrop::Linear(lin)) => {
        let start = lin
          .stops
          .first()
          .map_or_else(|| "#0ea5e9".to_owned(), |s| s.color.clone());
        let end = lin
          .stops
          .last()
          .map_or_else(|| "#6366f1".to_owned(), |s| s.color.clone());
        let mid = if lin.stops.len() >= 3 {
          lin.stops.get(1).map(|s| s.color.clone())
        } else {
          None
        };
        (lin.angle, start, end, mid, lin.radius.unwrap_or(16.0))
      }
      Some(Backdrop::Preset(preset)) => {
        let resolved = ResolvedBackdrop::from_preset(*preset);
        let start = resolved
          .stops
          .first()
          .map_or_else(|| "#0ea5e9".to_owned(), |s| s.color.to_hex());
        let end = resolved
          .stops
          .last()
          .map_or_else(|| "#6366f1".to_owned(), |s| s.color.to_hex());
        let mid = if resolved.stops.len() >= 3 {
          resolved.stops.get(1).map(|s| s.color.to_hex())
        } else {
          None
        };
        (resolved.angle_deg, start, end, mid, resolved.radius)
      }
      None => (
        135.0,
        "#0ea5e9".to_owned(),
        "#6366f1".to_owned(),
        None,
        16.0,
      ),
    }
  }

  /// Updates `canvas.backdrop` to a custom pure-vector linear gradient (coalesced Undo/Redo).
  pub fn set_custom_gradient_backdrop(
    &mut self,
    angle: f32,
    start_hex: String,
    end_hex: String,
    mid_hex: Option<String>,
    radius: f32,
  ) -> Result<(), String> {
    let clamped_angle = angle.rem_euclid(360.0);
    let clamped_radius = radius.clamp(0.0, 96.0);
    let mut stops = vec![GradientStop {
      color: normalize_hex_color(&start_hex, "#0ea5e9"),
      offset: Some(0.0),
    }];
    if let Some(mid) = mid_hex {
      stops.push(GradientStop {
        color: normalize_hex_color(&mid, "#8b5cf6"),
        offset: Some(50.0),
      });
    }
    stops.push(GradientStop {
      color: normalize_hex_color(&end_hex, "#6366f1"),
      offset: Some(100.0),
    });
    let linear = LinearGradientBackdrop {
      angle: clamped_angle,
      stops,
      radius: Some(clamped_radius),
    };
    self.mutate_document_coalesced(
      "canvas.backdrop.linear",
      "Customize Gradient Backdrop",
      |doc| {
        doc.canvas.backdrop = Some(Backdrop::Linear(linear));
      },
    )
  }

  /// Updates `canvas.padding` (`0..=160` px) with coalesced Undo/Redo.
  pub fn set_canvas_padding(&mut self, padding: u32) -> Result<(), String> {
    let clamped = padding.min(160);
    self.mutate_document_coalesced("canvas.padding", "Adjust Canvas Padding", |doc| {
      doc.canvas.padding = clamped;
    })
  }

  /// Updates `canvas.font_size` (`None` = adaptive auto sizing, `Some(10..=72)`) with coalesced Undo/Redo.
  pub fn set_canvas_font_size(&mut self, font_size: Option<f32>) -> Result<(), String> {
    let next = font_size.map(|sz| (sz.clamp(10.0, 72.0) * 2.0).round() * 0.5);
    let label = match next {
      Some(sz) => format!("Font Size {sz:.1}px"),
      None => "Font Size Auto".to_owned(),
    };
    self.mutate_document_coalesced("canvas.font_size", &label, |doc| {
      doc.canvas.font_size = next;
    })
  }

  /// Updates `theme.chrome` with atomic Undo/Redo support.
  pub fn set_chrome_style(&mut self, chrome: ChromeStyle) -> Result<(), String> {
    self.mutate_document(&format!("Chrome {chrome:?}"), |doc| {
      doc.theme.chrome = chrome;
    })
  }

  /// Updates `theme.shadow` with atomic Undo/Redo support.
  pub fn set_shadow_style(&mut self, shadow: ShadowStyle) -> Result<(), String> {
    self.mutate_document(&format!("Shadow {shadow:?}"), |doc| {
      doc.theme.shadow = shadow;
    })
  }

  /// Updates `canvas.preset` with atomic Undo/Redo support.
  pub fn set_canvas_preset(&mut self, preset: CanvasPreset) -> Result<(), String> {
    self.mutate_document(&format!("Canvas {preset:?}"), |doc| {
      doc.canvas.preset = preset;
    })
  }

  /// Updates `canvas.wrap` with atomic Undo/Redo support.
  pub fn set_wrap_mode(&mut self, wrap: WrapMode) -> Result<(), String> {
    self.mutate_document(&format!("Wrap {wrap:?}"), |doc| {
      doc.canvas.wrap = wrap;
    })
  }

  /// Toggles `canvas.transparent` with atomic Undo/Redo support.
  pub fn set_transparent(&mut self, transparent: bool) -> Result<(), String> {
    self.mutate_document("Toggle transparent background", |doc| {
      doc.canvas.transparent = transparent;
    })
  }

  /// Toggles `theme.line_numbers` with atomic Undo/Redo support.
  pub fn set_line_numbers(&mut self, enabled: bool) -> Result<(), String> {
    self.mutate_document("Toggle line numbers", |doc| {
      doc.theme.line_numbers = enabled;
    })
  }

  /// Toggles `theme.ligatures` with atomic Undo/Redo support.
  pub fn set_ligatures(&mut self, enabled: bool) -> Result<(), String> {
    self.mutate_document("Toggle ligatures", |doc| {
      doc.theme.ligatures = enabled;
    })
  }

  /// Applies edited YAML/JSON text from the Studio editor.
  ///
  /// When parsing fails, preserves the last valid [`Document`] & SVG preview while
  /// recording precise `line`/`column` diagnostics so the editor highlights the error row.
  pub fn apply_raw_source(&mut self, next_source: String, label: &str) -> Result<(), String> {
    if next_source == self.raw_source && self.parse_error.is_none() {
      return Ok(());
    }
    let next_format = detect_ir_format(&next_source);
    match Document::parse_with_diagnostics(&next_source) {
      Ok(next_doc) => {
        self.push_history_snapshot(label);
        self.format = next_format;
        self.raw_source = next_source;
        self.doc = next_doc;
        self.dirty = true;
        self.parse_error = None;
        self.parse_error_report = None;
        self.clamp_active_step();
        self.rebuild_derived()?;
        Ok(())
      }
      Err(report) => {
        let msg = report
          .diagnostics
          .first()
          .map(|d| d.message.clone())
          .unwrap_or_else(|| "IR parse error".to_owned());
        self.raw_source = next_source;
        self.parse_error = Some(msg.clone());
        self.parse_error_report = Some(report);
        Err(msg)
      }
    }
  }

  /// Re-serializes the active [`Document`] in canonical YAML or pretty JSON.
  pub fn format_source(&mut self) -> Result<(), String> {
    let formatted = serialize_document(&self.doc, self.format)?;
    if formatted == self.raw_source {
      return Ok(());
    }
    self.push_history_snapshot("Format IR");
    self.raw_source = formatted;
    self.dirty = true;
    self.parse_error = None;
    self.parse_error_report = None;
    Ok(())
  }

  /// Runs two-phase lossless safe auto-fixes (`codecard validate --fix`) on the active buffer:
  /// 1. Pre-parse source hygiene (`fix_source_hygiene`: strips stray Markdown fences, normalizes
  ///    leading YAML Tab indentation, quotes bare `version: 0.1`/`1.0`) — works even while the
  ///    source buffer is in a `parse_error` state;
  /// 2. Semantic & layout auto-remediation (`fix_document`: dead cover fields, orphan overrides,
  ///    line overflow wrapping, and annotation collision placement).
  ///
  /// Commits all changes as a single atomic Undo/Redo entry.
  pub fn run_safe_fixes(&mut self) -> Result<FixResult, String> {
    let (healed_source, hygiene_actions) = fix_source_hygiene(&self.raw_source);
    if !hygiene_actions.is_empty() || self.parse_error.is_some() {
      match Document::parse_with_diagnostics(&healed_source) {
        Ok(mut parsed_doc) => {
          let doc_res = fix_document(&mut parsed_doc, &mut self.text_engine);
          let doc_had_fixes = !doc_res.actions.is_empty();
          let mut all_actions = hygiene_actions;
          all_actions.extend(doc_res.actions);
          if all_actions.is_empty() {
            return Ok(FixResult {
              actions: all_actions,
              report: self.effective_report().clone(),
            });
          }
          let next_format = detect_ir_format(&healed_source);
          let serialized = if doc_had_fixes {
            serialize_document(&parsed_doc, next_format)?
          } else {
            healed_source
          };
          self.push_history_snapshot("Apply Safe Fixes");
          self.format = next_format;
          self.doc = parsed_doc;
          self.raw_source = serialized;
          self.dirty = true;
          self.parse_error = None;
          self.parse_error_report = None;
          self.clamp_active_step();
          self.rebuild_derived()?;
          return Ok(FixResult {
            actions: all_actions,
            report: self.lint_report.clone(),
          });
        }
        Err(report) => {
          if hygiene_actions.is_empty() {
            return Ok(FixResult {
              actions: Vec::new(),
              report,
            });
          }
          let msg = report
            .diagnostics
            .first()
            .map(|d| d.message.clone())
            .unwrap_or_else(|| "IR parse error".to_owned());
          self.push_history_snapshot("Apply Hygiene Fixes");
          self.format = detect_ir_format(&healed_source);
          self.raw_source = healed_source;
          self.dirty = true;
          self.parse_error = Some(msg);
          self.parse_error_report = Some(report.clone());
          return Ok(FixResult {
            actions: hygiene_actions,
            report,
          });
        }
      }
    }

    let mut candidate = self.doc.clone();
    let result = fix_document(&mut candidate, &mut self.text_engine);
    if result.actions.is_empty() {
      return Ok(FixResult {
        actions: result.actions,
        report: self.lint_report.clone(),
      });
    }
    let serialized = serialize_document(&candidate, self.format)?;
    self.push_history_snapshot("Apply Safe Fixes");
    self.doc = candidate;
    self.raw_source = serialized;
    self.dirty = true;
    self.parse_error = None;
    self.parse_error_report = None;
    self.rebuild_derived()?;
    Ok(FixResult {
      actions: result.actions,
      report: self.lint_report.clone(),
    })
  }

  /// Mutates ONLY the `overrides` layer (leaving `card` untouched) via `mutate`,
  /// records an Undo snapshot, re-serializes IR, and refreshes preview + lint.
  pub fn mutate_overrides(
    &mut self,
    label: &str,
    mutate: impl FnOnce(&mut Overrides),
  ) -> Result<(), String> {
    let mut next_doc = self.doc.clone();
    mutate(&mut next_doc.overrides);
    if next_doc.overrides == self.doc.overrides {
      return Ok(());
    }
    let serialized = serialize_document(&next_doc, self.format)?;
    self.push_history_snapshot(label);
    self.doc = next_doc;
    self.raw_source = serialized;
    self.dirty = true;
    self.parse_error = None;
    self.parse_error_report = None;
    self.rebuild_derived()?;
    Ok(())
  }

  /// Adjusts an annotation callout's relative `(dx, dy)` offset inside `overrides.annotations`.
  pub fn nudge_annotation_override(
    &mut self,
    annotation_id: &str,
    delta_dx: f32,
    delta_dy: f32,
  ) -> Result<(), String> {
    let id = annotation_id.to_owned();
    self.mutate_overrides(&format!("Move annotation '{id}'"), |ov| {
      let entry = ov
        .annotations
        .entry(id)
        .or_insert_with(AnnotationOverride::default);
      entry.dx = (entry.dx + delta_dx).round();
      entry.dy = (entry.dy + delta_dy).round();
    })
  }

  /// Adjusts a focus-label callout's relative `(dx, dy)` offset inside `overrides.focus_labels`.
  pub fn nudge_focus_label_override(
    &mut self,
    focus_key: &str,
    delta_dx: f32,
    delta_dy: f32,
  ) -> Result<(), String> {
    let key = focus_key.to_owned();
    self.mutate_overrides(&format!("Move focus label '{key}'"), |ov| {
      let entry = ov
        .focus_labels
        .entry(key)
        .or_insert_with(OffsetOverride::default);
      entry.dx = (entry.dx + delta_dx).round();
      entry.dy = (entry.dy + delta_dy).round();
    })
  }

  /// Sets an annotation's placement override (`Auto`/`Below`/`Right`) inside `overrides`.
  pub fn set_annotation_placement(
    &mut self,
    annotation_id: &str,
    placement: Option<AnnotationPlacement>,
  ) -> Result<(), String> {
    let id = annotation_id.to_owned();
    self.mutate_overrides(&format!("Set placement for '{id}'"), |ov| {
      let entry = ov
        .annotations
        .entry(id.clone())
        .or_insert_with(AnnotationOverride::default);
      entry.placement = placement;
      if entry.dx == 0.0 && entry.dy == 0.0 && entry.placement.is_none() {
        ov.annotations.remove(&id);
      }
    })
  }

  /// Clears a single annotation or focus-label entry from `overrides`.
  pub fn reset_callout_override(
    &mut self,
    kind: crate::viewport::CalloutEntityKind,
    id: &str,
  ) -> Result<(), String> {
    let key = id.to_owned();
    self.mutate_overrides(&format!("Reset callout '{key}'"), |ov| match kind {
      crate::viewport::CalloutEntityKind::Annotation => {
        ov.annotations.remove(&key);
      }
      crate::viewport::CalloutEntityKind::FocusLabel => {
        ov.focus_labels.remove(&key);
      }
    })
  }

  /// Returns the current `(dx, dy)` override offset for an annotation or focus label.
  #[must_use]
  pub fn callout_override_offset(
    &self,
    kind: crate::viewport::CalloutEntityKind,
    id: &str,
  ) -> (f32, f32) {
    match kind {
      crate::viewport::CalloutEntityKind::Annotation => self
        .doc
        .overrides
        .annotations
        .get(id)
        .map_or((0.0, 0.0), |o| (o.dx, o.dy)),
      crate::viewport::CalloutEntityKind::FocusLabel => self
        .doc
        .overrides
        .focus_labels
        .get(id)
        .map_or((0.0, 0.0), |o| (o.dx, o.dy)),
    }
  }

  /// Saves the viewport camera in `overrides.viewport` without altering `card`.
  pub fn set_viewport_override(&mut self, zoom: f32, pan_x: f32, pan_y: f32) -> Result<(), String> {
    self.mutate_overrides("Save viewport", |ov| {
      ov.viewport = Some(ViewportOverride { zoom, pan_x, pan_y });
    })
  }

  /// Removes all manual `overrides` entries while keeping `card` intact.
  pub fn reset_overrides(&mut self) -> Result<(), String> {
    if self.doc.overrides.is_empty() {
      return Ok(());
    }
    self.mutate_overrides("Reset overrides", |ov| {
      *ov = Overrides::default();
    })
  }

  /// Returns the normalized code lines, `focus`, and `annotations` for `scope`.
  #[must_use]
  pub fn pane_authoring_snapshot(&self, scope: EditorPaneScope) -> PaneAuthoringSnapshot {
    let tab_spaces = " ".repeat(usize::from(self.doc.canvas.tab_size.clamp(1, 8)));
    let split_lines = |raw: &str| -> Vec<String> {
      raw
        .replace('\t', &tab_spaces)
        .lines()
        .map(ToOwned::to_owned)
        .collect()
    };
    match &self.doc.card {
      Card::Single(c) => PaneAuthoringSnapshot {
        line_start: c.line_start,
        lines: split_lines(&c.code),
        cursor: c.cursor.clone(),
        supports_cursor: true,
        focus: c.focus.clone(),
        annotations: c.annotations.clone(),
        folds: c.fold.clone(),
        supports_fold: true,
        diff_marks: c.diff.clone(),
        supports_diff_marks: true,
        values: c.values.clone(),
        supports_values: true,
        visual: c.visual.clone(),
        supports_visual: true,
      },
      Card::Split(s) => {
        let pane = match scope {
          EditorPaneScope::SplitRight => &s.right,
          _ => &s.left,
        };
        PaneAuthoringSnapshot {
          line_start: pane.line_start,
          lines: split_lines(&pane.code),
          cursor: pane.cursor.clone(),
          supports_cursor: true,
          focus: pane.focus.clone(),
          annotations: pane.annotations.clone(),
          folds: pane.fold.clone(),
          supports_fold: true,
          diff_marks: pane.diff.clone(),
          supports_diff_marks: true,
          values: pane.values.clone(),
          supports_values: true,
          visual: None,
          supports_visual: false,
        }
      }
      Card::Diff(d) => {
        let code = d
          .after
          .as_deref()
          .or(d.before.as_deref())
          .or(d.patch.as_deref())
          .unwrap_or("");
        PaneAuthoringSnapshot {
          line_start: d.line_start,
          lines: split_lines(code),
          cursor: None,
          supports_cursor: false,
          focus: d.focus.clone(),
          annotations: d.annotations.clone(),
          folds: Vec::new(),
          supports_fold: false,
          diff_marks: Vec::new(),
          supports_diff_marks: false,
          values: Vec::new(),
          supports_values: false,
          visual: None,
          supports_visual: false,
        }
      }
      Card::Sequence(seq) => {
        let idx = self.active_step.min(seq.steps.len().saturating_sub(1));
        let step = seq.steps.get(idx);
        let is_cover = step.is_some_and(|s| s.cover.is_some());
        let eff_code = if is_cover {
          ""
        } else {
          seq
            .steps
            .iter()
            .take(idx + 1)
            .rev()
            .find_map(|s| s.code.as_deref())
            .unwrap_or("")
        };
        PaneAuthoringSnapshot {
          line_start: seq.line_start,
          lines: split_lines(eff_code),
          cursor: step.and_then(|s| s.cursor.clone()),
          supports_cursor: !is_cover,
          focus: step.and_then(|s| s.focus.clone()),
          annotations: step.map(|s| s.annotations.clone()).unwrap_or_default(),
          folds: step.map(|s| s.fold.clone()).unwrap_or_default(),
          supports_fold: !is_cover,
          diff_marks: step.map(|s| s.diff.clone()).unwrap_or_default(),
          supports_diff_marks: !is_cover,
          values: step.map(|s| s.values.clone()).unwrap_or_default(),
          supports_values: !is_cover,
          visual: step.and_then(|s| s.visual.clone()),
          supports_visual: !is_cover,
        }
      }
    }
  }

  /// Resolves which 0-based lines are highlighted by each focus item in `scope`.
  #[must_use]
  pub fn resolved_focus_line_map(
    &self,
    scope: EditorPaneScope,
  ) -> Vec<(usize, usize, Tone, Option<String>)> {
    let snap = self.pane_authoring_snapshot(scope);
    let Some(ref spec) = snap.focus else {
      return Vec::new();
    };
    spec
      .items
      .iter()
      .filter_map(|item| {
        let res = resolve_anchor(&item.target, &snap.lines, snap.line_start).ok()?;
        Some((res.start_line, res.end_line, item.tone, item.badge.clone()))
      })
      .collect()
  }

  /// Updates `focus.mode` (`spotlight`/`band`/`box`/`popout`) on `scope`.
  pub fn set_focus_mode(&mut self, scope: EditorPaneScope, mode: FocusMode) -> Result<(), String> {
    let idx = self.active_step;
    self.mutate_document(&format!("Focus Mode {mode:?}"), |doc| {
      if let Some(Some(spec)) = focus_slot_mut(doc, scope, idx) {
        spec.mode = mode;
      }
    })
  }

  /// Updates `focus.context_lines` auto-folding radius on `scope`.
  pub fn set_focus_context_lines(
    &mut self,
    scope: EditorPaneScope,
    context_lines: Option<u16>,
  ) -> Result<(), String> {
    let idx = self.active_step;
    self.mutate_document("Change Focus Context Lines", |doc| {
      if let Some(Some(spec)) = focus_slot_mut(doc, scope, idx) {
        spec.context_lines = context_lines.map(|n| n.min(20));
      }
    })
  }

  /// Adds a new focus group for 0-based `start_idx..=end_idx` using a semantic `match`/`range` anchor.
  pub fn add_focus_group_for_lines(
    &mut self,
    scope: EditorPaneScope,
    start_idx: usize,
    end_idx: usize,
    tone: Tone,
  ) -> Result<(), String> {
    let snap = self.pane_authoring_snapshot(scope);
    let target = synthesize_line_anchor(&snap.lines, snap.line_start, start_idx, end_idx);
    let next_badge = next_focus_badge(snap.focus.as_ref());
    let idx = self.active_step;
    self.mutate_document("Add Focus Highlight", |doc| {
      if let Some(slot) = focus_slot_mut(doc, scope, idx) {
        let spec = slot.get_or_insert_with(|| FocusSpec {
          mode: FocusMode::Spotlight,
          dim_opacity: None,
          context_lines: None,
          items: Vec::new(),
        });
        spec.items.push(FocusItem {
          target,
          tone,
          badge: Some(next_badge),
          label: None,
        });
      }
    })
  }

  /// Updates tone, badge, or label of an existing focus group item.
  pub fn update_focus_item(
    &mut self,
    scope: EditorPaneScope,
    item_idx: usize,
    coalesce_key: Option<&str>,
    action_label: &str,
    mutate_item: impl FnOnce(&mut FocusItem),
  ) -> Result<(), String> {
    let step_idx = self.active_step;
    let apply = |doc: &mut Document| {
      if let Some(Some(spec)) = focus_slot_mut(doc, scope, step_idx)
        && let Some(item) = spec.items.get_mut(item_idx)
      {
        mutate_item(item);
      }
    };
    if let Some(key) = coalesce_key {
      self.mutate_document_coalesced(key, action_label, apply)
    } else {
      self.mutate_document(action_label, apply)
    }
  }

  /// Updates an existing focus item's target anchor to span inclusive 1-based display lines
  /// `start_display_line..=end_display_line`, synthesizing a semantic `match`/`range` anchor
  /// (falling back to exact line numbers for blank/ambiguous lines) with coalesced Undo/Redo.
  pub fn set_focus_item_line_range(
    &mut self,
    scope: EditorPaneScope,
    item_idx: usize,
    start_display_line: u32,
    end_display_line: u32,
  ) -> Result<(), String> {
    let snap = self.pane_authoring_snapshot(scope);
    if snap.lines.is_empty() {
      return Ok(());
    }
    let first = snap.line_start.max(1);
    let max_idx = snap.lines.len().saturating_sub(1);
    let start_idx = (start_display_line.saturating_sub(first) as usize).min(max_idx);
    let end_idx = (end_display_line.saturating_sub(first) as usize).min(max_idx);
    let lo = start_idx.min(end_idx);
    let hi = start_idx.max(end_idx);
    let target = synthesize_line_anchor(&snap.lines, first, lo, hi);
    let key = format!("focus.{item_idx}.range");
    self.update_focus_item(scope, item_idx, Some(&key), "Edit Focus Line Range", |it| {
      it.target = target;
    })
  }

  /// Removes a focus group item (and clears `focus` when the last item is removed).
  pub fn remove_focus_item(
    &mut self,
    scope: EditorPaneScope,
    item_idx: usize,
  ) -> Result<(), String> {
    let step_idx = self.active_step;
    self.mutate_document("Remove Focus Highlight", |doc| {
      let mut removed_badge = None;
      if let Some(slot) = focus_slot_mut(doc, scope, step_idx)
        && let Some(spec) = slot.as_mut()
        && item_idx < spec.items.len()
      {
        let removed = spec.items.remove(item_idx);
        removed_badge = removed.badge;
        if spec.items.is_empty() {
          *slot = None;
        }
      }
      if let Some(badge) = removed_badge.as_deref() {
        doc.overrides.focus_labels.remove(badge);
      }
    })
  }

  /// Clears all focus highlights on `scope`.
  pub fn clear_focus(&mut self, scope: EditorPaneScope) -> Result<(), String> {
    let step_idx = self.active_step;
    self.mutate_document("Clear Focus Highlights", |doc| {
      if let Some(slot) = focus_slot_mut(doc, scope, step_idx) {
        *slot = None;
      }
      let _ = doc.prune_orphan_overrides();
    })
  }

  /// Adds a new semantic token annotation anchored to `line_idx` on `scope`.
  pub fn add_annotation_for_line(
    &mut self,
    scope: EditorPaneScope,
    line_idx: usize,
    tone: Tone,
  ) -> Result<String, String> {
    let snap = self.pane_authoring_snapshot(scope);
    let target = synthesize_token_anchor(&snap.lines, snap.line_start, line_idx);
    let existing_ids = self.doc.card.annotation_ids();
    let mut seq_num = 1usize;
    let new_id = loop {
      let cand = format!("note_{seq_num}");
      if !existing_ids.contains(&cand) {
        break cand;
      }
      seq_num += 1;
    };
    let step_idx = self.active_step;
    let id_clone = new_id.clone();
    self.mutate_document("Add Annotation", |doc| {
      if let Some(list) = annotations_slot_mut(doc, scope, step_idx) {
        list.push(Annotation {
          id: id_clone,
          target,
          tone,
          label: "Explain this step".to_owned(),
          placement: AnnotationPlacement::Auto,
        });
      }
    })?;
    Ok(new_id)
  }

  /// Adds an inline semantic token annotation targeting an explicit `token` substring,
  /// computing its exact 1-based `occurrence` (preferring `line_idx_hint` when present).
  pub fn add_annotation_for_token(
    &mut self,
    scope: EditorPaneScope,
    token: &str,
    line_idx_hint: Option<usize>,
    tone: Tone,
  ) -> Result<String, String> {
    let clean = token.trim();
    if clean.is_empty() {
      return Err("token substring cannot be empty".to_owned());
    }
    let snap = self.pane_authoring_snapshot(scope);
    let total: usize = snap.lines.iter().map(|l| l.matches(clean).count()).sum();
    let occ = if let Some(hint) = line_idx_hint
      && snap.lines.get(hint).is_some_and(|l| l.contains(clean))
    {
      count_occurrences_before(&snap.lines, hint, clean) + 1
    } else {
      1
    };
    let target = Anchor::Match {
      pattern: clean.to_owned(),
      occurrence: if total > 1 { Some(occ) } else { None },
    };
    let existing_ids = self.doc.card.annotation_ids();
    let mut seq_num = 1usize;
    let new_id = loop {
      let cand = format!("note_{seq_num}");
      if !existing_ids.contains(&cand) {
        break cand;
      }
      seq_num += 1;
    };
    let step_idx = self.active_step;
    let id_clone = new_id.clone();
    self.mutate_document(&format!("Annotate '{clean}'"), |doc| {
      if let Some(list) = annotations_slot_mut(doc, scope, step_idx) {
        list.push(Annotation {
          id: id_clone,
          target,
          tone,
          label: format!("Explain `{clean}`"),
          placement: AnnotationPlacement::Auto,
        });
      }
    })?;
    Ok(new_id)
  }

  /// Appends a semantic `fold` range for 0-based `start_idx..=end_idx` on `scope`.
  pub fn add_fold_for_lines(
    &mut self,
    scope: EditorPaneScope,
    start_idx: usize,
    end_idx: usize,
    label: Option<String>,
  ) -> Result<(), String> {
    let snap = self.pane_authoring_snapshot(scope);
    if !snap.supports_fold {
      return Err("code folding is not supported on diff cards".to_owned());
    }
    let target = synthesize_line_anchor(&snap.lines, snap.line_start, start_idx, end_idx);
    let clean_label = label.and_then(opt_non_empty);
    let step_idx = self.active_step;
    self.mutate_document("Add Code Fold", |doc| {
      if let Some(folds) = fold_slot_mut(doc, scope, step_idx) {
        folds.push(FoldRange {
          target,
          label: clean_label,
        });
      }
    })
  }

  /// Updates the display placeholder label of fold entry `fold_idx` on `scope`.
  pub fn update_fold_label(
    &mut self,
    scope: EditorPaneScope,
    fold_idx: usize,
    label: String,
  ) -> Result<(), String> {
    let step_idx = self.active_step;
    let next = opt_non_empty(label);
    let key = format!("fold.{fold_idx}.label");
    self.mutate_document_coalesced(&key, "Edit Fold Label", |doc| {
      if let Some(folds) = fold_slot_mut(doc, scope, step_idx)
        && let Some(entry) = folds.get_mut(fold_idx)
      {
        entry.label = next;
      }
    })
  }

  /// Removes fold entry `fold_idx` on `scope` with atomic Undo/Redo.
  pub fn remove_fold(&mut self, scope: EditorPaneScope, fold_idx: usize) -> Result<(), String> {
    let step_idx = self.active_step;
    self.mutate_document("Remove Code Fold", |doc| {
      if let Some(folds) = fold_slot_mut(doc, scope, step_idx)
        && fold_idx < folds.len()
      {
        folds.remove(fold_idx);
      }
    })
  }

  /// Appends a semantic line diff mark (`Added`, `Removed`, `Modified`) for 0-based
  /// `start_idx..=end_idx` on `scope` with atomic Undo/Redo.
  pub fn add_diff_mark_for_lines(
    &mut self,
    scope: EditorPaneScope,
    start_idx: usize,
    end_idx: usize,
    kind: DiffMarkKind,
  ) -> Result<(), String> {
    let snap = self.pane_authoring_snapshot(scope);
    if !snap.supports_diff_marks {
      return Err("line diff marks are not supported on standalone diff cards".to_owned());
    }
    let target = synthesize_line_anchor(&snap.lines, snap.line_start, start_idx, end_idx);
    let step_idx = self.active_step;
    self.mutate_document("Add Line Diff Mark", |doc| {
      if let Some(marks) = diff_marks_slot_mut(doc, scope, step_idx) {
        marks.push(DiffMark { target, kind });
      }
    })
  }

  /// Updates the `kind` of line diff mark `mark_idx` on `scope`.
  pub fn update_diff_mark_kind(
    &mut self,
    scope: EditorPaneScope,
    mark_idx: usize,
    kind: DiffMarkKind,
  ) -> Result<(), String> {
    let step_idx = self.active_step;
    self.mutate_document("Change Diff Mark Kind", |doc| {
      if let Some(marks) = diff_marks_slot_mut(doc, scope, step_idx)
        && let Some(mark) = marks.get_mut(mark_idx)
      {
        mark.kind = kind;
      }
    })
  }

  /// Removes line diff mark `mark_idx` on `scope` with atomic Undo/Redo.
  pub fn remove_diff_mark(
    &mut self,
    scope: EditorPaneScope,
    mark_idx: usize,
  ) -> Result<(), String> {
    let step_idx = self.active_step;
    self.mutate_document("Remove Line Diff Mark", |doc| {
      if let Some(marks) = diff_marks_slot_mut(doc, scope, step_idx)
        && mark_idx < marks.len()
      {
        marks.remove(mark_idx);
      }
    })
  }

  /// Appends a Live Value Lens (`values[]`) anchored to 0-based `line_idx` on `scope`.
  pub fn add_value_lens_for_line(
    &mut self,
    scope: EditorPaneScope,
    line_idx: usize,
    tone: Tone,
  ) -> Result<(), String> {
    let snap = self.pane_authoring_snapshot(scope);
    if !snap.supports_values || snap.lines.is_empty() {
      return Err("live value lenses require a code pane".to_owned());
    }
    let clamped = line_idx.min(snap.lines.len().saturating_sub(1));
    let target = synthesize_line_anchor(&snap.lines, snap.line_start, clamped, clamped);
    let step_idx = self.active_step;
    self.mutate_document("Add Value Lens", |doc| {
      if let Some(values) = values_slot_mut(doc, scope, step_idx) {
        values.push(ValueLens {
          target,
          text: "val = 0".to_owned(),
          tone,
          changed: true,
        });
      }
    })
  }

  /// Updates an existing Live Value Lens (`values[val_idx]`) on `scope`.
  pub fn update_value_lens(
    &mut self,
    scope: EditorPaneScope,
    val_idx: usize,
    coalesce_key: Option<&str>,
    action_label: &str,
    mutate_lens: impl FnOnce(&mut ValueLens),
  ) -> Result<(), String> {
    let step_idx = self.active_step;
    let apply = |doc: &mut Document| {
      if let Some(values) = values_slot_mut(doc, scope, step_idx)
        && let Some(lens) = values.get_mut(val_idx)
      {
        mutate_lens(lens);
      }
    };
    if let Some(key) = coalesce_key {
      self.mutate_document_coalesced(key, action_label, apply)
    } else {
      self.mutate_document(action_label, apply)
    }
  }

  /// Removes Live Value Lens `val_idx` on `scope` with atomic Undo/Redo.
  pub fn remove_value_lens(
    &mut self,
    scope: EditorPaneScope,
    val_idx: usize,
  ) -> Result<(), String> {
    let step_idx = self.active_step;
    self.mutate_document("Remove Value Lens", |doc| {
      if let Some(values) = values_slot_mut(doc, scope, step_idx)
        && val_idx < values.len()
      {
        values.remove(val_idx);
      }
    })
  }

  /// Updates an existing annotation by index on `scope`.
  pub fn update_annotation(
    &mut self,
    scope: EditorPaneScope,
    ann_idx: usize,
    coalesce_key: Option<&str>,
    action_label: &str,
    mutate_ann: impl FnOnce(&mut Annotation),
  ) -> Result<(), String> {
    let step_idx = self.active_step;
    let apply = |doc: &mut Document| {
      if let Some(list) = annotations_slot_mut(doc, scope, step_idx)
        && let Some(ann) = list.get_mut(ann_idx)
      {
        mutate_ann(ann);
      }
    };
    if let Some(key) = coalesce_key {
      self.mutate_document_coalesced(key, action_label, apply)
    } else {
      self.mutate_document(action_label, apply)
    }
  }

  /// Removes an annotation by index on `scope` and cleans up its manual `overrides` entry.
  pub fn remove_annotation(
    &mut self,
    scope: EditorPaneScope,
    ann_idx: usize,
  ) -> Result<(), String> {
    let step_idx = self.active_step;
    self.mutate_document("Remove Annotation", |doc| {
      if let Some(list) = annotations_slot_mut(doc, scope, step_idx)
        && ann_idx < list.len()
      {
        let removed = list.remove(ann_idx);
        doc.overrides.annotations.remove(&removed.id);
      }
    })
  }

  /// Removes an annotation anywhere in the active card by its `id` (used by canvas Context Menu).
  pub fn remove_annotation_by_id(&mut self, annotation_id: &str) -> Result<(), String> {
    let id = annotation_id.to_owned();
    self.mutate_document(&format!("Delete Annotation '{id}'"), |doc| {
      match &mut doc.card {
        Card::Single(c) => c.annotations.retain(|a| a.id != id),
        Card::Split(s) => {
          s.left.annotations.retain(|a| a.id != id);
          s.right.annotations.retain(|a| a.id != id);
        }
        Card::Diff(d) => d.annotations.retain(|a| a.id != id),
        Card::Sequence(seq) => {
          for step in &mut seq.steps {
            step.annotations.retain(|a| a.id != id);
          }
        }
      }
      doc.overrides.annotations.remove(&id);
    })
  }

  /// Updates `meta` fields (title, subtitle, caption, slug) from the Visual Editor.
  pub fn set_meta_title(&mut self, title: String) -> Result<(), String> {
    self.mutate_document_coalesced("meta.title", "Edit Title", |doc| {
      doc.meta.title = title;
    })
  }

  pub fn set_meta_subtitle(&mut self, subtitle: String) -> Result<(), String> {
    let next = opt_non_empty(subtitle);
    self.mutate_document_coalesced("meta.subtitle", "Edit Subtitle", |doc| {
      doc.meta.subtitle = next;
    })
  }

  pub fn set_meta_caption(&mut self, caption: String) -> Result<(), String> {
    let next = opt_non_empty(caption);
    self.mutate_document_coalesced("meta.caption", "Edit Caption", |doc| {
      doc.meta.caption = next;
    })
  }

  pub fn set_meta_watermark(&mut self, watermark: String) -> Result<(), String> {
    let next = opt_non_empty(watermark);
    self.mutate_document_coalesced("meta.watermark", "Edit Watermark", |doc| {
      doc.meta.watermark = next;
    })
  }

  pub fn set_meta_slug(&mut self, slug: String) -> Result<(), String> {
    let clean = slug.trim().to_owned();
    if clean.is_empty() {
      return Ok(());
    }
    self.mutate_document_coalesced("meta.slug", "Edit Slug", |doc| {
      doc.meta.slug = clean;
    })
  }

  /// Toggles `meta.allow_placeholders` (controls `PLACEHOLDER_CONTENT` lint gate) with atomic Undo/Redo.
  pub fn set_meta_allow_placeholders(&mut self, allow: bool) -> Result<(), String> {
    self.mutate_document("Toggle Allow Placeholders", |doc| {
      doc.meta.allow_placeholders = allow;
    })
  }

  /// Appends a header complexity/topic badge (`meta.badges[]`) with atomic Undo/Redo.
  pub fn add_meta_badge(&mut self, text: String, tone: Tone) -> Result<(), String> {
    let clean = text.trim().to_owned();
    if clean.is_empty() {
      return Ok(());
    }
    self.mutate_document("Add Complexity Badge", |doc| {
      doc.meta.badges.push(MetaBadge { text: clean, tone });
    })
  }

  /// Updates an existing header badge (`meta.badges[idx]`) with optional coalesced Undo.
  pub fn update_meta_badge(
    &mut self,
    idx: usize,
    coalesce_key: Option<&str>,
    action_label: &str,
    mutate_badge: impl FnOnce(&mut MetaBadge),
  ) -> Result<(), String> {
    let apply = |doc: &mut Document| {
      if let Some(badge) = doc.meta.badges.get_mut(idx) {
        mutate_badge(badge);
      }
    };
    if let Some(key) = coalesce_key {
      self.mutate_document_coalesced(key, action_label, apply)
    } else {
      self.mutate_document(action_label, apply)
    }
  }

  /// Removes header badge `idx` with atomic Undo/Redo.
  pub fn remove_meta_badge(&mut self, idx: usize) -> Result<(), String> {
    self.mutate_document("Remove Complexity Badge", |doc| {
      if idx < doc.meta.badges.len() {
        doc.meta.badges.remove(idx);
      }
    })
  }

  /// Sets the debugger execution cursor (`▶`) on 0-based `line_idx` using a verified semantic anchor.
  pub fn set_cursor_for_line(
    &mut self,
    scope: EditorPaneScope,
    line_idx: usize,
  ) -> Result<(), String> {
    let snap = self.pane_authoring_snapshot(scope);
    if !snap.supports_cursor || snap.lines.is_empty() {
      return Err("execution cursor requires a code pane".to_owned());
    }
    let clamped = line_idx.min(snap.lines.len().saturating_sub(1));
    let anchor = synthesize_line_anchor(&snap.lines, snap.line_start, clamped, clamped);
    let step_idx = self.active_step;
    self.mutate_document("Set Execution Cursor", |doc| {
      if let Some(slot) = cursor_slot_mut(doc, scope, step_idx) {
        *slot = Some(anchor);
      }
    })
  }

  /// Clears the execution cursor (`▶`) on `scope` with atomic Undo/Redo.
  pub fn clear_cursor(&mut self, scope: EditorPaneScope) -> Result<(), String> {
    let step_idx = self.active_step;
    self.mutate_document("Clear Execution Cursor", |doc| {
      if let Some(slot) = cursor_slot_mut(doc, scope, step_idx) {
        *slot = None;
      }
    })
  }

  /// Updates the active card/step `visual.placement` with atomic Undo/Redo.
  pub fn set_visual_placement(&mut self, placement: VisualPlacement) -> Result<(), String> {
    let step_idx = self.active_step;
    self.mutate_document("Change Visual Dock Placement", |doc| {
      if let Some(slot) = visual_slot_mut(doc, step_idx)
        && let Some(panel) = slot.as_mut()
      {
        panel.placement = placement;
      }
    })
  }

  /// Updates the active card/step `visual.title` with coalesced Undo/Redo.
  pub fn set_visual_title(&mut self, title: String) -> Result<(), String> {
    let next = opt_non_empty(title);
    let step_idx = self.active_step;
    self.mutate_document_coalesced("visual.title", "Edit Visual Dock Title", |doc| {
      if let Some(slot) = visual_slot_mut(doc, step_idx)
        && let Some(panel) = slot.as_mut()
      {
        panel.title = next;
      }
    })
  }

  /// Updates the active card/step `visual.note` invariant banner with coalesced Undo/Redo.
  pub fn set_visual_note(&mut self, note: String) -> Result<(), String> {
    let next = opt_non_empty(note);
    let step_idx = self.active_step;
    self.mutate_document_coalesced("visual.note", "Edit Visual Invariant Note", |doc| {
      if let Some(slot) = visual_slot_mut(doc, step_idx)
        && let Some(panel) = slot.as_mut()
      {
        panel.note = next;
      }
    })
  }

  /// Clears the entire `visual` panel on the active card/step with atomic Undo/Redo.
  pub fn clear_visual_panel(&mut self) -> Result<(), String> {
    let step_idx = self.active_step;
    self.mutate_document("Clear Visual Dock", |doc| {
      if let Some(slot) = visual_slot_mut(doc, step_idx) {
        *slot = None;
      }
    })
  }

  /// Appends a lint-clean starter data-structure widget (`array`/`matrix`/`stack`/`queue`/`map`/`list`)
  /// into the active card/step's `visual` dock (creating the panel if absent).
  pub fn add_visual_widget(&mut self, kind: VisualWidgetKind) -> Result<(), String> {
    let step_idx = self.active_step;
    let widget = default_visual_widget(kind);
    self.mutate_document("Add Visual Widget", |doc| {
      if let Some(slot) = visual_slot_mut(doc, step_idx) {
        let panel = slot.get_or_insert_with(|| VisualPanel {
          placement: VisualPlacement::Auto,
          title: Some("Algorithm State".to_owned()),
          note: None,
          items: Vec::new(),
        });
        panel.items.push(widget);
      }
    })
  }

  /// Updates `visual.items[idx]` with optional coalesced Undo/Redo.
  pub fn update_visual_widget(
    &mut self,
    idx: usize,
    coalesce_key: Option<&str>,
    action_label: &str,
    mutate_widget: impl FnOnce(&mut VisualWidget),
  ) -> Result<(), String> {
    let step_idx = self.active_step;
    let apply = |doc: &mut Document| {
      if let Some(Some(panel)) = visual_slot_mut(doc, step_idx)
        && let Some(w) = panel.items.get_mut(idx)
      {
        mutate_widget(w);
      }
    };
    if let Some(key) = coalesce_key {
      self.mutate_document_coalesced(key, action_label, apply)
    } else {
      self.mutate_document(action_label, apply)
    }
  }

  /// Removes `visual.items[idx]` (clearing the whole panel if empty) with atomic Undo/Redo.
  pub fn remove_visual_widget(&mut self, idx: usize) -> Result<(), String> {
    let step_idx = self.active_step;
    self.mutate_document("Remove Visual Widget", |doc| {
      if let Some(slot) = visual_slot_mut(doc, step_idx)
        && let Some(panel) = slot.as_mut()
      {
        if idx < panel.items.len() {
          panel.items.remove(idx);
        }
        if panel.items.is_empty() {
          *slot = None;
        }
      }
    })
  }

  /// Updates `Card::Single` filename, language, line_start, or code body.
  pub fn set_single_filename(&mut self, filename: String) -> Result<(), String> {
    let next = opt_non_empty(filename);
    self.mutate_document_coalesced("single.filename", "Edit Filename", |doc| {
      if let Card::Single(ref mut c) = doc.card {
        c.filename = next;
      }
    })
  }

  pub fn set_single_language(&mut self, language: String) -> Result<(), String> {
    let clean = language.trim().to_owned();
    if clean.is_empty() {
      return Ok(());
    }
    self.mutate_document("Change Language", |doc| {
      if let Card::Single(ref mut c) = doc.card {
        c.language = clean;
      }
    })
  }

  pub fn set_single_line_start(&mut self, line_start: u32) -> Result<(), String> {
    let clamped = line_start.max(1);
    self.mutate_document("Change Start Line", |doc| {
      if let Card::Single(ref mut c) = doc.card {
        c.line_start = clamped;
      }
    })
  }

  pub fn set_single_code(&mut self, code: String) -> Result<(), String> {
    self.mutate_document_coalesced("single.code", "Edit Code", |doc| {
      if let Card::Single(ref mut c) = doc.card {
        c.code = code;
      }
    })
  }

  /// Updates `Card::Split` direction (`horizontal` / `vertical`).
  pub fn set_split_layout(&mut self, layout: SplitLayout) -> Result<(), String> {
    self.mutate_document("Change Split Layout", |doc| {
      if let Card::Split(ref mut c) = doc.card {
        c.layout = layout;
      }
    })
  }

  /// Updates one field of the left or right pane in a `Card::Split`.
  pub fn update_split_pane(
    &mut self,
    is_right: bool,
    coalesce_key: Option<&str>,
    action_label: &str,
    mutate_pane: impl FnOnce(&mut codecard_core::ir::CodePane),
  ) -> Result<(), String> {
    let apply = |doc: &mut Document| {
      if let Card::Split(ref mut split) = doc.card {
        let pane = if is_right {
          &mut split.right
        } else {
          &mut split.left
        };
        mutate_pane(pane);
      }
    };
    if let Some(key) = coalesce_key {
      self.mutate_document_coalesced(key, action_label, apply)
    } else {
      self.mutate_document(action_label, apply)
    }
  }

  /// Updates `Card::Diff` metadata, view mode, or before/after/patch payloads.
  pub fn set_diff_view(&mut self, view: DiffView) -> Result<(), String> {
    self.mutate_document("Change Diff View", |doc| {
      if let Card::Diff(ref mut c) = doc.card {
        c.view = view;
      }
    })
  }

  pub fn set_diff_filename(&mut self, filename: String) -> Result<(), String> {
    let next = opt_non_empty(filename);
    self.mutate_document_coalesced("diff.filename", "Edit Filename", |doc| {
      if let Card::Diff(ref mut c) = doc.card {
        c.filename = next;
      }
    })
  }

  pub fn set_diff_language(&mut self, language: String) -> Result<(), String> {
    let clean = language.trim().to_owned();
    if clean.is_empty() {
      return Ok(());
    }
    self.mutate_document("Change Language", |doc| {
      if let Card::Diff(ref mut c) = doc.card {
        c.language = clean;
      }
    })
  }

  pub fn set_diff_line_start(&mut self, line_start: u32) -> Result<(), String> {
    let clamped = line_start.max(1);
    self.mutate_document("Change Start Line", |doc| {
      if let Card::Diff(ref mut c) = doc.card {
        c.line_start = clamped;
      }
    })
  }

  pub fn set_diff_before(&mut self, before: String) -> Result<(), String> {
    self.mutate_document_coalesced("diff.before", "Edit Diff Before", |doc| {
      if let Card::Diff(ref mut c) = doc.card {
        c.patch = None;
        c.before = Some(before);
        if c.after.is_none() {
          c.after = Some(String::new());
        }
      }
    })
  }

  pub fn set_diff_after(&mut self, after: String) -> Result<(), String> {
    self.mutate_document_coalesced("diff.after", "Edit Diff After", |doc| {
      if let Card::Diff(ref mut c) = doc.card {
        c.patch = None;
        c.after = Some(after);
        if c.before.is_none() {
          c.before = Some(String::new());
        }
      }
    })
  }

  pub fn set_diff_patch(&mut self, patch: String) -> Result<(), String> {
    self.mutate_document_coalesced("diff.patch", "Edit Diff Patch", |doc| {
      if let Card::Diff(ref mut c) = doc.card {
        c.before = None;
        c.after = None;
        c.patch = Some(patch);
      }
    })
  }

  /// Updates shared `Card::Sequence` filename/language/line_start or active step content.
  pub fn set_sequence_filename(&mut self, filename: String) -> Result<(), String> {
    let next = opt_non_empty(filename);
    self.mutate_document_coalesced("seq.filename", "Edit Filename", |doc| {
      if let Card::Sequence(ref mut c) = doc.card {
        c.filename = next;
      }
    })
  }

  pub fn set_sequence_language(&mut self, language: String) -> Result<(), String> {
    let clean = language.trim().to_owned();
    if clean.is_empty() {
      return Ok(());
    }
    self.mutate_document("Change Language", |doc| {
      if let Card::Sequence(ref mut c) = doc.card {
        c.language = clean;
      }
    })
  }

  pub fn set_sequence_line_start(&mut self, line_start: u32) -> Result<(), String> {
    let clamped = line_start.max(1);
    self.mutate_document("Change Start Line", |doc| {
      if let Card::Sequence(ref mut c) = doc.card {
        c.line_start = clamped;
      }
    })
  }

  pub fn set_active_step_title(&mut self, title: String) -> Result<(), String> {
    let idx = self.active_step;
    let next = opt_non_empty(title);
    self.mutate_document_coalesced(&format!("seq.step.{idx}.title"), "Edit Step Title", |doc| {
      if let Card::Sequence(ref mut seq) = doc.card
        && let Some(step) = seq.steps.get_mut(idx)
      {
        step.title = next;
      }
    })
  }

  /// Updates `step.narration` on `step_idx` with coalesced Undo/Redo.
  pub fn set_step_narration(&mut self, step_idx: usize, narration: String) -> Result<(), String> {
    let next = opt_non_empty(narration);
    self.mutate_document_coalesced(
      &format!("seq.step.{step_idx}.narration"),
      "Edit Step Narration",
      |doc| {
        if let Card::Sequence(ref mut seq) = doc.card
          && let Some(step) = seq.steps.get_mut(step_idx)
        {
          step.narration = next;
        }
      },
    )
  }

  /// Updates `step.narration` on the currently selected sequence step.
  pub fn set_active_step_narration(&mut self, narration: String) -> Result<(), String> {
    self.set_step_narration(self.active_step, narration)
  }

  /// Automatically recomputes monotonic `at` / `duration_ms` timings across all steps of a
  /// `sequence` card from `step.narration` bilingual speaking rates (`cues_from_narration` +
  /// `apply_schedule_to_document`), committed as a single atomic Undo/Redo entry.
  pub fn apply_narration_auto_timing(&mut self) -> Result<(usize, u64), String> {
    if !matches!(self.doc.card, Card::Sequence(_)) {
      return Err("auto-timing from narration requires a multi-step sequence card".to_owned());
    }
    if self.narration_step_count() == 0 {
      return Err("add narration text to at least one sequence step first".to_owned());
    }
    let mut probe = self.doc.clone();
    if let Card::Sequence(ref mut seq) = probe.card {
      for step in &mut seq.steps {
        step.at = None;
        if step
          .narration
          .as_deref()
          .is_some_and(|n| !n.trim().is_empty())
        {
          step.duration_ms = None;
        }
      }
    }
    let (schedule, _cues) = cues_from_narration(&probe).map_err(|e| e.to_string())?;
    let step_count = schedule.steps.len();
    let total_ms = schedule.total_duration_ms;

    let mut next_doc = self.doc.clone();
    apply_schedule_to_document(&mut next_doc, &schedule).map_err(|e| e.to_string())?;
    let serialized = serialize_document(&next_doc, self.format)?;
    self.push_history_snapshot("Auto-Time from Narration");
    self.doc = next_doc;
    self.raw_source = serialized;
    self.dirty = true;
    self.parse_error = None;
    self.parse_error_report = None;
    self.rebuild_derived()?;
    Ok((step_count, total_ms))
  }

  pub fn set_active_step_filename(&mut self, filename: String) -> Result<(), String> {
    let idx = self.active_step;
    let next = opt_non_empty(filename);
    self.mutate_document_coalesced(
      &format!("seq.step.{idx}.filename"),
      "Edit Step Filename",
      |doc| {
        if let Card::Sequence(ref mut seq) = doc.card
          && let Some(step) = seq.steps.get_mut(idx)
        {
          step.filename = next;
        }
      },
    )
  }

  pub fn set_active_step_code(&mut self, code: Option<String>) -> Result<(), String> {
    let idx = self.active_step;
    self.mutate_document_coalesced(&format!("seq.step.{idx}.code"), "Edit Step Code", |doc| {
      if let Card::Sequence(ref mut seq) = doc.card
        && let Some(step) = seq.steps.get_mut(idx)
      {
        step.code = code;
      }
    })
  }

  /// Updates the `fps` (`15`, `24`, `30`, `60`) of a `Card::Sequence`.
  pub fn set_sequence_fps(&mut self, fps: u16) -> Result<(), String> {
    if !matches!(fps, 15 | 24 | 30 | 60) {
      return Ok(());
    }
    self.mutate_document(&format!("Set FPS {fps}"), |doc| {
      if let Card::Sequence(ref mut seq) = doc.card {
        seq.fps = fps;
      }
    })
  }

  /// Toggles the `01 / 0N` carousel progress badge on a `Card::Sequence`.
  pub fn set_sequence_progress_badge(&mut self, enabled: bool) -> Result<(), String> {
    self.mutate_document("Toggle Progress Badge", |doc| {
      if let Card::Sequence(ref mut seq) = doc.card {
        seq.progress_badge = enabled;
      }
    })
  }

  /// Sets or clears the per-step `language` override on the active `sequence` step.
  pub fn set_active_step_language(&mut self, language: String) -> Result<(), String> {
    let idx = self.active_step;
    let next = opt_non_empty(language.trim().to_owned());
    self.mutate_document("Change Step Language", |doc| {
      if let Card::Sequence(ref mut seq) = doc.card
        && let Some(step) = seq.steps.get_mut(idx)
      {
        step.language = next;
      }
    })
  }

  /// Toggles whether the active `sequence` step is a typographic cover slide (`cover`) or code step.
  pub fn set_active_step_cover_enabled(&mut self, enabled: bool) -> Result<(), String> {
    let idx = self.active_step;
    let default_title = self.doc.meta.title.clone();
    self.mutate_document(
      if enabled {
        "Convert Step to Cover Slide"
      } else {
        "Convert Step to Code Slide"
      },
      |doc| {
        if let Card::Sequence(ref mut seq) = doc.card {
          let has_prev_code = seq
            .steps
            .iter()
            .take(idx)
            .any(|s| s.cover.is_none() && s.code.is_some());
          if let Some(step) = seq.steps.get_mut(idx) {
            if enabled {
              let title = step
                .title
                .clone()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or(default_title);
              step.cover = Some(CoverSpec {
                eyebrow: Some("SERIES · #01".to_owned()),
                title,
                subtitle: Some("Swipe to explore the code walkthrough".to_owned()),
                tags: vec!["CodeCard".to_owned()],
                tone: Tone::Accent,
              });
              step.code = None;
              step.focus = None;
              step.diff.clear();
              step.fold.clear();
              step.annotations.clear();
              step.values.clear();
            } else {
              step.cover = None;
              if step.code.is_none() && !has_prev_code {
                step.code = Some("// Write step code here\n".to_owned());
              }
            }
          }
        }
      },
    )
  }

  /// Mutates fields on the active `sequence` step's [`CoverSpec`] with optional Undo coalescing.
  pub fn update_active_step_cover(
    &mut self,
    coalesce_key: Option<&str>,
    action_label: &str,
    mutate_cover: impl FnOnce(&mut CoverSpec),
  ) -> Result<(), String> {
    let idx = self.active_step;
    let apply = |doc: &mut Document| {
      if let Card::Sequence(ref mut seq) = doc.card
        && let Some(step) = seq.steps.get_mut(idx)
        && let Some(cover) = step.cover.as_mut()
      {
        mutate_cover(cover);
      }
    };
    if let Some(key) = coalesce_key {
      self.mutate_document_coalesced(key, action_label, apply)
    } else {
      self.mutate_document(action_label, apply)
    }
  }

  /// Appends/inserts a new storyboard step after `after_index` (inheriting previous code).
  pub fn add_sequence_step(&mut self, after_index: usize) -> Result<usize, String> {
    let (insert_at, new_id, step_num) = match &self.doc.card {
      Card::Sequence(seq) => {
        let insert_at = (after_index + 1).min(seq.steps.len());
        let existing: BTreeSet<&str> = seq.steps.iter().map(|s| s.id.as_str()).collect();
        let mut n = seq.steps.len() + 1;
        let new_id = loop {
          let cand = format!("step_{n}");
          if !existing.contains(cand.as_str()) {
            break cand;
          }
          n += 1;
        };
        (insert_at, new_id, n)
      }
      _ => return Err("active document is not a `sequence` card".to_owned()),
    };

    self.mutate_document("Add Sequence Step", |doc| {
      if let Card::Sequence(ref mut seq) = doc.card {
        // Clear explicit `at` timestamps on subsequent steps if mixing manual offsets would invert.
        let use_at = seq.steps.iter().any(|s| s.at.is_some());
        if use_at {
          for s in &mut seq.steps {
            s.at = None;
            if s.duration_ms.is_none() {
              s.duration_ms = Some(3000);
            }
          }
        }
        seq.steps.insert(
          insert_at,
          SequenceStep {
            id: new_id,
            title: Some(format!("Step {step_num}")),
            narration: None,
            at: None,
            duration_ms: Some(3000),
            transition: TransitionKind::MagicMove,
            transition_ms: 650,
            camera: None,
            cover: None,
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
          },
        );
      }
    })?;
    self.select_step(insert_at)?;
    Ok(insert_at)
  }

  /// Duplicates `steps[index]` right after itself with a fresh unique `id`.
  pub fn duplicate_sequence_step(&mut self, index: usize) -> Result<usize, String> {
    let (insert_at, cloned_step) = match &self.doc.card {
      Card::Sequence(seq) => {
        let Some(orig) = seq.steps.get(index) else {
          return Err(format!("step index {index} out of bounds"));
        };
        let existing: BTreeSet<&str> = seq.steps.iter().map(|s| s.id.as_str()).collect();
        let mut suffix = 2usize;
        let new_id = loop {
          let cand = format!("{}_{suffix}", orig.id);
          if !existing.contains(cand.as_str()) {
            break cand;
          }
          suffix += 1;
        };
        let mut copy = orig.clone();
        copy.id = new_id;
        copy.at = None;
        if copy.duration_ms.is_none() {
          copy.duration_ms = Some(3000);
        }
        if let Some(ref title) = copy.title {
          copy.title = Some(format!("{title} (Copy)"));
        }
        // Keep annotation IDs unique across the whole card.
        let mut used_ann = self.doc.card.annotation_ids();
        for ann in &mut copy.annotations {
          let mut n = 2usize;
          let unique_id = loop {
            let cand = format!("{}_{n}", ann.id);
            if !used_ann.contains(&cand) {
              break cand;
            }
            n += 1;
          };
          used_ann.insert(unique_id.clone());
          ann.id = unique_id;
        }
        (index + 1, copy)
      }
      _ => return Err("active document is not a `sequence` card".to_owned()),
    };

    self.mutate_document("Duplicate Sequence Step", |doc| {
      if let Card::Sequence(ref mut seq) = doc.card {
        if seq.steps.iter().any(|s| s.at.is_some()) {
          for s in &mut seq.steps {
            s.at = None;
            if s.duration_ms.is_none() {
              s.duration_ms = Some(3000);
            }
          }
        }
        seq.steps.insert(insert_at, cloned_step);
      }
    })?;
    self.select_step(insert_at)?;
    Ok(insert_at)
  }

  /// Reorders `steps[index]` up (`delta = -1`) or down (`delta = 1`), preserving step 0's concrete code.
  pub fn move_sequence_step(&mut self, index: usize, delta: isize) -> Result<usize, String> {
    let target = match &self.doc.card {
      Card::Sequence(seq) => {
        if index >= seq.steps.len() {
          return Ok(index);
        }
        let next = index as isize + delta;
        if next < 0 || next >= seq.steps.len() as isize {
          return Ok(index);
        }
        next as usize
      }
      _ => return Err("active document is not a `sequence` card".to_owned()),
    };

    self.mutate_document("Reorder Sequence Step", |doc| {
      if let Card::Sequence(ref mut seq) = doc.card {
        // Materialize resolved code for any moved step before swapping so step 0 never becomes empty.
        let resolved_src = seq.resolved_code(index).map(ToOwned::to_owned);
        let resolved_dst = seq.resolved_code(target).map(ToOwned::to_owned);
        if seq.steps.iter().any(|s| s.at.is_some()) {
          for s in &mut seq.steps {
            s.at = None;
            if s.duration_ms.is_none() {
              s.duration_ms = Some(3000);
            }
          }
        }
        seq.steps.swap(index, target);
        if seq.steps[0].code.is_none() {
          seq.steps[0].code = if target == 0 {
            resolved_src
          } else {
            resolved_dst
          };
        }
      }
    })?;
    self.select_step(target)?;
    Ok(target)
  }

  /// Removes `steps[index]` from a `Card::Sequence` (enforcing minimum 2 steps).
  pub fn remove_sequence_step(&mut self, index: usize) -> Result<(), String> {
    let next_active = match &self.doc.card {
      Card::Sequence(seq) => {
        if seq.steps.len() <= 2 {
          return Err("sequence cards require at least 2 steps".to_owned());
        }
        if index >= seq.steps.len() {
          return Ok(());
        }
        index.min(seq.steps.len() - 2)
      }
      _ => return Err("active document is not a `sequence` card".to_owned()),
    };

    self.mutate_document("Delete Sequence Step", |doc| {
      if let Card::Sequence(ref mut seq) = doc.card {
        let preserved_step0 = seq.resolved_code(0).map(ToOwned::to_owned);
        seq.steps.remove(index);
        if seq.steps[0].code.is_none() {
          seq.steps[0].code = preserved_step0;
        }
      }
      let _ = doc.prune_orphan_overrides();
    })?;
    self.select_step(next_active)
  }

  /// Updates the active step's `duration_ms`, `transition`, and `transition_ms`.
  pub fn set_active_step_timing(
    &mut self,
    duration_ms: Option<u32>,
    transition: Option<TransitionKind>,
    transition_ms: Option<u32>,
  ) -> Result<(), String> {
    let idx = self.active_step;
    self.mutate_document("Edit Step Timing", |doc| {
      if let Card::Sequence(ref mut seq) = doc.card
        && let Some(step) = seq.steps.get_mut(idx)
      {
        if let Some(dur) = duration_ms {
          let clamped = dur.clamp(600, 60_000);
          step.duration_ms = Some(clamped);
          if step.transition_ms >= clamped {
            step.transition_ms = clamped.saturating_sub(100);
          }
        }
        if let Some(tr) = transition {
          step.transition = tr;
          if tr == TransitionKind::Cut {
            step.transition_ms = 0;
          } else if step.transition_ms == 0 {
            step.transition_ms = 650;
          }
        }
        if let Some(tr_ms) = transition_ms {
          let cap = step.duration_ms.unwrap_or(3000).saturating_sub(50);
          step.transition_ms = tr_ms.min(cap);
        }
      }
    })
  }

  /// Updates the active step's camera framing (`fit` vs `focus-zoom` + zoom factor).
  pub fn set_active_step_camera(
    &mut self,
    mode: CameraMode,
    zoom: Option<f32>,
  ) -> Result<(), String> {
    let idx = self.active_step;
    self.mutate_document("Edit Step Camera", |doc| {
      if let Card::Sequence(ref mut seq) = doc.card
        && let Some(step) = seq.steps.get_mut(idx)
      {
        step.camera = match mode {
          CameraMode::Fit => None,
          CameraMode::FocusZoom => Some(CameraSpec {
            mode: CameraMode::FocusZoom,
            zoom: Some(zoom.unwrap_or(1.15).clamp(1.0, 2.0)),
          }),
        };
      }
    })
  }

  /// Toggles whether the active step (index > 0) inherits code from its predecessor.
  pub fn set_active_step_inherit_code(&mut self, inherit: bool) -> Result<(), String> {
    let idx = self.active_step;
    if idx == 0 && inherit {
      return Ok(());
    }
    self.mutate_document(
      if inherit {
        "Inherit Previous Step Code"
      } else {
        "Customize Step Code"
      },
      |doc| {
        if let Card::Sequence(ref mut seq) = doc.card {
          let resolved = seq.resolved_code(idx).map(ToOwned::to_owned);
          if let Some(step) = seq.steps.get_mut(idx) {
            if inherit {
              step.code = None;
            } else if step.code.is_none() {
              step.code = Some(resolved.unwrap_or_default());
            }
          }
        }
      },
    )
  }

  /// Returns the effective terminal dock for the active card (or active `sequence` step).
  #[must_use]
  pub fn active_terminal(&self) -> Option<&TerminalDock> {
    match &self.doc.card {
      Card::Single(c) => c.terminal.as_ref(),
      Card::Split(c) => c.terminal.as_ref(),
      Card::Diff(c) => c.terminal.as_ref(),
      Card::Sequence(c) => c
        .steps
        .get(self.active_step)
        .and_then(|s| s.terminal.as_ref()),
    }
  }

  /// Enables or disables the bottom terminal output dock on the active card/step.
  pub fn set_terminal_enabled(&mut self, enabled: bool) -> Result<(), String> {
    let idx = self.active_step;
    self.mutate_document(
      if enabled {
        "Enable Terminal Dock"
      } else {
        "Disable Terminal Dock"
      },
      |doc| {
        let slot = terminal_slot_mut(doc, idx);
        if let Some(target) = slot {
          if enabled && target.is_none() {
            *target = Some(TerminalDock {
              command: Some("cargo test".to_owned()),
              output: "test result: ok. 1 passed; 0 failed".to_owned(),
              exit_code: Some(0),
              ansi: true,
            });
          } else if !enabled {
            *target = None;
          }
        }
      },
    )
  }

  pub fn set_terminal_command(&mut self, command: String) -> Result<(), String> {
    let idx = self.active_step;
    let next = opt_non_empty(command);
    self.mutate_document_coalesced("term.cmd", "Edit Terminal Command", |doc| {
      if let Some(Some(term)) = terminal_slot_mut(doc, idx) {
        term.command = next;
      }
    })
  }

  pub fn set_terminal_output(&mut self, output: String) -> Result<(), String> {
    let idx = self.active_step;
    self.mutate_document_coalesced("term.out", "Edit Terminal Output", |doc| {
      if let Some(Some(term)) = terminal_slot_mut(doc, idx) {
        term.output = output;
      }
    })
  }

  pub fn set_terminal_exit_code(&mut self, exit_code: Option<i32>) -> Result<(), String> {
    let idx = self.active_step;
    self.mutate_document("Change Exit Code", |doc| {
      if let Some(Some(term)) = terminal_slot_mut(doc, idx) {
        term.exit_code = exit_code;
      }
    })
  }

  pub fn set_terminal_ansi(&mut self, ansi: bool) -> Result<(), String> {
    let idx = self.active_step;
    self.mutate_document("Toggle Terminal ANSI", |doc| {
      if let Some(Some(term)) = terminal_slot_mut(doc, idx) {
        term.ansi = ansi;
      }
    })
  }

  /// Mutates `Document` with keystroke coalescing so continuous typing in one Visual form
  /// input forms a single clean Undo step instead of one entry per character.
  pub fn mutate_document_coalesced(
    &mut self,
    coalesce_key: &str,
    label: &str,
    mutate: impl FnOnce(&mut Document),
  ) -> Result<(), String> {
    let mut next_doc = self.doc.clone();
    mutate(&mut next_doc);
    if next_doc == self.doc {
      return Ok(());
    }
    let serialized = serialize_document(&next_doc, self.format)?;
    self.history.push_undo_coalesced(
      coalesce_key,
      HistoryEntry {
        label: label.to_owned(),
        raw_source: self.raw_source.clone(),
        doc: self.doc.clone(),
        active_step: self.active_step,
      },
    );
    self.doc = next_doc;
    self.raw_source = serialized;
    self.dirty = true;
    self.parse_error = None;
    self.parse_error_report = None;
    self.clamp_active_step();
    self.rebuild_derived()?;
    self.history.touch_coalesce();
    Ok(())
  }

  /// Mutates `Document` (e.g. theme/canvas settings in Inspector) with atomic Undo support.
  pub fn mutate_document(
    &mut self,
    label: &str,
    mutate: impl FnOnce(&mut Document),
  ) -> Result<(), String> {
    let mut next_doc = self.doc.clone();
    mutate(&mut next_doc);
    if next_doc == self.doc {
      return Ok(());
    }
    let serialized = serialize_document(&next_doc, self.format)?;
    self.push_history_snapshot(label);
    self.doc = next_doc;
    self.raw_source = serialized;
    self.dirty = true;
    self.parse_error = None;
    self.parse_error_report = None;
    self.clamp_active_step();
    self.rebuild_derived()?;
    Ok(())
  }

  /// Selects a discrete step index for `sequence` cards and refreshes the SVG preview.
  pub fn select_step(&mut self, step_index: usize) -> Result<(), String> {
    let max_idx = self.step_count().saturating_sub(1);
    let clamped = step_index.min(max_idx);
    self.active_step = clamped;
    self.preview_time_ms = self
      .storyboard
      .as_ref()
      .and_then(|sb| sb.steps.get(clamped))
      .map_or(0, |s| s.start_ms);
    self.refresh_preview_only()
  }

  /// Scrubs a `sequence` card to an arbitrary timestamp `time_ms` (including mid-transition
  /// Magic Move / Typewriter / Camera Zoom frames).
  pub fn scrub_time_ms(&mut self, time_ms: u64) -> Result<(), String> {
    let total = self.total_duration_ms();
    let clamped = time_ms.min(total);
    self.preview_time_ms = clamped;
    if let Some(ref sb) = self.storyboard
      && let Some(step) = sb
        .steps
        .iter()
        .find(|s| clamped >= s.start_ms && clamped < s.end_ms())
        .or_else(|| sb.steps.last())
    {
      self.active_step = step.index;
    }
    self.refresh_preview_only_at_time(Some(clamped))
  }

  /// Reverts the last recorded edit from the Undo stack.
  pub fn undo(&mut self) -> Result<Option<String>, String> {
    let Some(prev) = self.history.undo.pop_back() else {
      return Ok(None);
    };
    self.history.reset_coalesce();
    let label = prev.label.clone();
    self.history.redo.push(HistoryEntry {
      label: label.clone(),
      raw_source: self.raw_source.clone(),
      doc: self.doc.clone(),
      active_step: self.active_step,
    });
    self.raw_source = prev.raw_source;
    self.format = detect_ir_format(&self.raw_source);
    self.doc = prev.doc;
    self.active_step = prev.active_step;
    self.dirty = true;
    self.sync_parse_status_after_history();
    self.rebuild_derived()?;
    Ok(Some(label))
  }

  /// Re-applies the last undone edit from the Redo stack.
  pub fn redo(&mut self) -> Result<Option<String>, String> {
    let Some(next) = self.history.redo.pop() else {
      return Ok(None);
    };
    self.history.reset_coalesce();
    let label = next.label.clone();
    self.history.undo.push_back(HistoryEntry {
      label: label.clone(),
      raw_source: self.raw_source.clone(),
      doc: self.doc.clone(),
      active_step: self.active_step,
    });
    self.raw_source = next.raw_source;
    self.format = detect_ir_format(&self.raw_source);
    self.doc = next.doc;
    self.active_step = next.active_step;
    self.dirty = true;
    self.sync_parse_status_after_history();
    self.rebuild_derived()?;
    Ok(Some(label))
  }

  fn sync_parse_status_after_history(&mut self) {
    match Document::parse_with_diagnostics(&self.raw_source) {
      Ok(_) => {
        self.parse_error = None;
        self.parse_error_report = None;
      }
      Err(report) => {
        let msg = report
          .diagnostics
          .first()
          .map(|d| d.message.clone())
          .unwrap_or_else(|| "IR parse error".to_owned());
        self.parse_error = Some(msg);
        self.parse_error_report = Some(report);
      }
    }
  }

  /// Saves the active buffer atomically to its attached file path.
  pub fn save(&mut self) -> Result<PathBuf, String> {
    let Some(path) = self.file_path.clone() else {
      return Err("no file path attached; use Save As".to_owned());
    };
    self.save_as(path)
  }

  /// Saves the active buffer atomically to `path` and updates self-write suppression.
  pub fn save_as(&mut self, path: PathBuf) -> Result<PathBuf, String> {
    if let Some(ref err) = self.parse_error {
      return Err(format!("fix IR syntax error before saving: {err}"));
    }
    atomic_write(&path, self.raw_source.as_bytes())?;
    self.file_path = Some(path.clone());
    self.active_sample = None;
    self.dirty = false;
    self.last_self_write_at = Some(Instant::now());
    self.last_disk_source = Some(self.raw_source.clone());
    Ok(path)
  }

  /// Reloads the attached file from disk on external modification while enforcing
  /// **`overrides` isolation**:
  ///
  /// - Skips echo events caused by Studio's own `save()` within the guard window.
  /// - If the updated disk file modified `card` while leaving `overrides` empty (the typical
  ///   AI Agent edit workflow), preserves Studio's active `overrides` and surfaces any
  ///   `ORPHAN_OVERRIDE` warnings without losing valid manual tweaks.
  pub fn reload_from_disk(&mut self) -> ReloadOutcome {
    let Some(path) = self.file_path.clone() else {
      return ReloadOutcome::NoFileAttached;
    };
    let disk_raw = match std::fs::read_to_string(&path) {
      Ok(raw) => raw,
      Err(err) => return ReloadOutcome::Error(format!("failed to read {}: {err}", path.display())),
    };

    if let Some(last_at) = self.last_self_write_at
      && last_at.elapsed() <= SELF_WRITE_GUARD_WINDOW
      && self.last_disk_source.as_deref() == Some(disk_raw.as_str())
    {
      return ReloadOutcome::SkippedSelfWrite;
    }

    let next_format = detect_ir_format(&disk_raw);
    let mut disk_doc = match Document::parse_with_diagnostics(&disk_raw) {
      Ok(doc) => doc,
      Err(report) => {
        let msg = report
          .diagnostics
          .first()
          .map(|d| d.message.clone())
          .unwrap_or_else(|| "reload parse error".to_owned());
        self.parse_error = Some(msg.clone());
        self.parse_error_report = Some(report);
        return ReloadOutcome::Error(msg);
      }
    };

    // Overrides isolation: when external AI/editor rewrites `card` without an `overrides`
    // block, preserve Studio's current manual `overrides` so visual tweaks survive reloads.
    let mut preserved_overrides = false;
    if disk_doc.overrides.is_empty() && !self.doc.overrides.is_empty() {
      disk_doc.overrides = self.doc.overrides.clone();
      preserved_overrides = true;
    }

    let resolved = disk_doc.resolve_overrides();
    let orphan_warnings = resolved.warnings.len();

    let effective_source = if preserved_overrides {
      serialize_document(&disk_doc, next_format).unwrap_or(disk_raw.clone())
    } else {
      disk_raw.clone()
    };

    self.format = next_format;
    self.doc = disk_doc;
    self.raw_source = effective_source;
    self.last_disk_source = Some(disk_raw);
    self.dirty = preserved_overrides;
    self.parse_error = None;
    self.parse_error_report = None;
    self.history.clear();
    self.clamp_active_step();

    if let Err(err) = self.rebuild_derived() {
      return ReloadOutcome::Error(err);
    }

    ReloadOutcome::Reloaded {
      preserved_overrides,
      orphan_warnings,
    }
  }

  fn step_count(&self) -> usize {
    match &self.doc.card {
      Card::Sequence(seq) => seq.steps.len().max(1),
      _ => 1,
    }
  }

  fn clamp_active_step(&mut self) {
    let max_idx = self.step_count().saturating_sub(1);
    if self.active_step > max_idx {
      self.active_step = max_idx;
    }
  }

  fn push_history_snapshot(&mut self, label: &str) {
    self.history.push_undo(HistoryEntry {
      label: label.to_owned(),
      raw_source: self.raw_source.clone(),
      doc: self.doc.clone(),
      active_step: self.active_step,
    });
  }

  fn rebuild_derived(&mut self) -> Result<(), String> {
    self.lint_report = build_full_lint_report(&self.raw_source, &self.doc, &mut self.text_engine);
    let (storyboard, compiled, preview) =
      build_preview(&self.doc, self.active_step, None, &mut self.text_engine)?;
    let cur_faces = self.text_engine.bundle().faces().len();
    if cur_faces != self.loaded_face_count {
      self.loaded_face_count = cur_faces;
      self.custom_font_css = build_custom_font_face_css(self.text_engine.bundle());
    }
    self.storyboard = storyboard;
    self.compiled_storyboard = compiled;
    self.preview = preview;
    self.preview_time_ms = self
      .storyboard
      .as_ref()
      .and_then(|sb| sb.steps.get(self.active_step))
      .map_or(0, |s| s.start_ms);
    Ok(())
  }

  fn refresh_preview_only(&mut self) -> Result<(), String> {
    self.refresh_preview_only_at_time(None)
  }

  fn refresh_preview_only_at_time(&mut self, time_ms: Option<u64>) -> Result<(), String> {
    if let (Some(t), Some(compiled), Some(sb)) =
      (time_ms, &self.compiled_storyboard, &self.storyboard)
    {
      let svg = compiled.render_svg_at(t, TextRenderMode::BrowserClean, SvgTarget::Web);
      let step_meta = sb.steps.get(self.active_step);
      self.preview = PreviewSnapshot {
        svg,
        width: sb.canvas_width,
        height: sb.canvas_height,
        effective_font_size: sb.unified_font_size,
        visible_lines: step_meta.map_or(0, |s| s.layout.metrics.visible_code_lines),
        step_index: self.active_step,
        step_count: sb.steps.len(),
        step_title: step_meta.and_then(|s| s.title.clone()),
      };
      return Ok(());
    }

    if let Some(ref sb) = self.storyboard {
      let svg = sb
        .render_step_svg(
          self.active_step,
          TextRenderMode::BrowserClean,
          SvgTarget::Web,
        )
        .map_err(|e| e.to_string())?;
      let step_meta = sb.steps.get(self.active_step);
      self.preview = PreviewSnapshot {
        svg,
        width: sb.canvas_width,
        height: sb.canvas_height,
        effective_font_size: sb.unified_font_size,
        visible_lines: step_meta.map_or(0, |s| s.layout.metrics.visible_code_lines),
        step_index: self.active_step,
        step_count: sb.steps.len(),
        step_title: step_meta.and_then(|s| s.title.clone()),
      };
      return Ok(());
    }

    let svg = render_document_step_svg(&self.doc, 0, &mut self.text_engine, SvgTarget::Web)
      .map_err(|e| e.to_string())?;
    let layout = codecard_core::layout::layout_document_step(
      &self.doc,
      0,
      &mut self.text_engine,
      TextRenderMode::BrowserClean,
    )
    .map_err(|e| e.to_string())?;
    self.preview = PreviewSnapshot {
      svg,
      width: layout.canvas_width,
      height: layout.canvas_height,
      effective_font_size: layout.effective_font_size,
      visible_lines: layout.metrics.visible_code_lines,
      step_index: 0,
      step_count: 1,
      step_title: None,
    };
    Ok(())
  }
}

/// Runs the complete 24-gate strict diagnostic suite matching CLI `codecard validate --strict --verify-render`:
/// pre-parse hygiene warnings + post-parse semantic/layout/visual gates + full-step pure-vector SVG invariant audit.
fn build_full_lint_report(
  raw_source: &str,
  doc: &Document,
  text_engine: &mut TextEngine,
) -> ValidationReport {
  let prescan_warnings: Vec<Diagnostic> = prescan_ir_source(raw_source)
    .into_iter()
    .filter(|d| d.severity == DiagnosticSeverity::Warning)
    .collect();
  let mut report = validate_document_with_options(doc, text_engine, true);
  if !prescan_warnings.is_empty() {
    let mut combined = prescan_warnings;
    combined.extend(report.diagnostics);
    report = ValidationReport::from_diagnostics(combined);
  }
  report
}

fn build_preview(
  doc: &Document,
  step_index: usize,
  time_ms: Option<u64>,
  text_engine: &mut TextEngine,
) -> Result<
  (
    Option<Storyboard>,
    Option<CompiledStoryboard>,
    PreviewSnapshot,
  ),
  String,
> {
  if matches!(doc.card, Card::Sequence(_)) {
    let sb = build_storyboard(doc, text_engine, TextRenderMode::BrowserClean)
      .map_err(|e| e.to_string())?;
    let compiled = CompiledStoryboard::compile(sb.clone());
    let clamped = step_index.min(sb.steps.len().saturating_sub(1));
    let svg = if let Some(t) = time_ms {
      compiled.render_svg_at(t, TextRenderMode::BrowserClean, SvgTarget::Web)
    } else {
      sb.render_step_svg(clamped, TextRenderMode::BrowserClean, SvgTarget::Web)
        .map_err(|e| e.to_string())?
    };
    let step_meta = sb.steps.get(clamped);
    let snap = PreviewSnapshot {
      svg,
      width: sb.canvas_width,
      height: sb.canvas_height,
      effective_font_size: sb.unified_font_size,
      visible_lines: step_meta.map_or(0, |s| s.layout.metrics.visible_code_lines),
      step_index: clamped,
      step_count: sb.steps.len(),
      step_title: step_meta.and_then(|s| s.title.clone()),
    };
    Ok((Some(sb), Some(compiled), snap))
  } else {
    let layout = codecard_core::layout::layout_document_step(
      doc,
      0,
      text_engine,
      TextRenderMode::BrowserClean,
    )
    .map_err(|e| e.to_string())?;
    let svg = codecard_core::render::render_layout_svg(
      &layout,
      &doc.meta.title,
      &doc.effective_alt(),
      TextRenderMode::BrowserClean,
      SvgTarget::Web,
    );
    let snap = PreviewSnapshot {
      svg,
      width: layout.canvas_width,
      height: layout.canvas_height,
      effective_font_size: layout.effective_font_size,
      visible_lines: layout.metrics.visible_code_lines,
      step_index: 0,
      step_count: 1,
      step_title: None,
    };
    Ok((None, None, snap))
  }
}

fn serialize_document(doc: &Document, format: IrFormat) -> Result<String, String> {
  match format {
    IrFormat::Yaml => doc.to_yaml().map_err(|e| e.to_string()),
    IrFormat::Json => doc.to_json_pretty().map_err(|e| e.to_string()),
  }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
  let parent = path
    .parent()
    .ok_or_else(|| format!("target path has no parent directory: {}", path.display()))?;
  let stem = path
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or("codecard");
  let tmp = parent.join(format!(".{stem}.codecard-studio.tmp"));
  std::fs::write(&tmp, bytes).map_err(|e| format!("failed to write temp file: {e}"))?;
  std::fs::rename(&tmp, path).map_err(|e| {
    let _ = std::fs::remove_file(&tmp);
    format!("failed to replace {}: {e}", path.display())
  })
}

fn next_focus_badge(focus: Option<&FocusSpec>) -> String {
  let used: BTreeSet<&str> = focus
    .into_iter()
    .flat_map(|f| f.items.iter())
    .filter_map(|i| i.badge.as_deref())
    .collect();
  for n in 1..=99 {
    let cand = n.to_string();
    if !used.contains(cand.as_str()) {
      return cand;
    }
  }
  "•".to_owned()
}

fn focus_slot_mut(
  doc: &mut Document,
  scope: EditorPaneScope,
  active_step: usize,
) -> Option<&mut Option<FocusSpec>> {
  match &mut doc.card {
    Card::Single(c) => Some(&mut c.focus),
    Card::Split(s) => match scope {
      EditorPaneScope::SplitRight => Some(&mut s.right.focus),
      _ => Some(&mut s.left.focus),
    },
    Card::Diff(d) => Some(&mut d.focus),
    Card::Sequence(seq) => seq.steps.get_mut(active_step).map(|s| &mut s.focus),
  }
}

fn annotations_slot_mut(
  doc: &mut Document,
  scope: EditorPaneScope,
  active_step: usize,
) -> Option<&mut Vec<Annotation>> {
  match &mut doc.card {
    Card::Single(c) => Some(&mut c.annotations),
    Card::Split(s) => match scope {
      EditorPaneScope::SplitRight => Some(&mut s.right.annotations),
      _ => Some(&mut s.left.annotations),
    },
    Card::Diff(d) => Some(&mut d.annotations),
    Card::Sequence(seq) => seq.steps.get_mut(active_step).map(|s| &mut s.annotations),
  }
}

fn fold_slot_mut(
  doc: &mut Document,
  scope: EditorPaneScope,
  active_step: usize,
) -> Option<&mut Vec<FoldRange>> {
  match &mut doc.card {
    Card::Single(c) => Some(&mut c.fold),
    Card::Split(s) => match scope {
      EditorPaneScope::SplitRight => Some(&mut s.right.fold),
      _ => Some(&mut s.left.fold),
    },
    Card::Diff(_) => None,
    Card::Sequence(seq) => seq.steps.get_mut(active_step).map(|s| &mut s.fold),
  }
}

fn diff_marks_slot_mut(
  doc: &mut Document,
  scope: EditorPaneScope,
  active_step: usize,
) -> Option<&mut Vec<DiffMark>> {
  match &mut doc.card {
    Card::Single(c) => Some(&mut c.diff),
    Card::Split(s) => match scope {
      EditorPaneScope::SplitRight => Some(&mut s.right.diff),
      _ => Some(&mut s.left.diff),
    },
    Card::Diff(_) => None,
    Card::Sequence(seq) => seq.steps.get_mut(active_step).map(|s| &mut s.diff),
  }
}

fn values_slot_mut(
  doc: &mut Document,
  scope: EditorPaneScope,
  active_step: usize,
) -> Option<&mut Vec<ValueLens>> {
  match &mut doc.card {
    Card::Single(c) => Some(&mut c.values),
    Card::Split(s) => match scope {
      EditorPaneScope::SplitRight => Some(&mut s.right.values),
      _ => Some(&mut s.left.values),
    },
    Card::Diff(_) => None,
    Card::Sequence(seq) => seq.steps.get_mut(active_step).map(|s| &mut s.values),
  }
}

fn cursor_slot_mut(
  doc: &mut Document,
  scope: EditorPaneScope,
  active_step: usize,
) -> Option<&mut Option<Anchor>> {
  match &mut doc.card {
    Card::Single(c) => Some(&mut c.cursor),
    Card::Split(s) => match scope {
      EditorPaneScope::SplitRight => Some(&mut s.right.cursor),
      _ => Some(&mut s.left.cursor),
    },
    Card::Diff(_) => None,
    Card::Sequence(seq) => seq.steps.get_mut(active_step).map(|s| &mut s.cursor),
  }
}

fn visual_slot_mut(doc: &mut Document, active_step: usize) -> Option<&mut Option<VisualPanel>> {
  match &mut doc.card {
    Card::Single(c) => Some(&mut c.visual),
    Card::Sequence(seq) => seq.steps.get_mut(active_step).map(|s| &mut s.visual),
    Card::Split(_) | Card::Diff(_) => None,
  }
}

fn is_trace_jsonl_path(path: &Path) -> bool {
  path
    .extension()
    .and_then(|e| e.to_str())
    .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"))
}

fn studio_run_git(cwd: &Path, args: &[&str]) -> Result<String, String> {
  let out = Command::new("git")
    .current_dir(cwd)
    .args(args)
    .output()
    .map_err(|e| format!("failed to run `git`: {e}"))?;
  if !out.status.success() {
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    return Err(format!("`git {}` failed: {stderr}", args.join(" ")));
  }
  Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn resolve_studio_git_repo(path: &Path) -> Result<(PathBuf, Option<String>), String> {
  let abs = if path.is_absolute() {
    path.to_path_buf()
  } else {
    std::env::current_dir()
      .map_err(|e| format!("failed to resolve current directory: {e}"))?
      .join(path)
  };
  let canon = std::fs::canonicalize(&abs).unwrap_or(abs);
  let is_dir = canon.is_dir();
  let probe_dir = if is_dir {
    canon.clone()
  } else {
    canon
      .parent()
      .map(Path::to_path_buf)
      .ok_or_else(|| format!("path has no parent directory: '{}'", path.display()))?
  };
  let root_raw = studio_run_git(&probe_dir, &["rev-parse", "--show-toplevel"])?;
  let root_path = PathBuf::from(root_raw.trim());
  let canon_root = std::fs::canonicalize(&root_path).unwrap_or(root_path);
  let rel = if is_dir {
    None
  } else {
    canon
      .strip_prefix(&canon_root)
      .ok()
      .map(|p| p.to_string_lossy().replace('\\', "/"))
      .filter(|s| !s.is_empty())
  };
  Ok((canon_root, rel))
}

fn studio_default_git_range(repo_root: &Path) -> String {
  if studio_run_git(repo_root, &["rev-parse", "--verify", "HEAD~1"]).is_ok() {
    "HEAD~1..HEAD".to_owned()
  } else if studio_run_git(repo_root, &["rev-parse", "--verify", "HEAD"]).is_ok() {
    "HEAD".to_owned()
  } else {
    "WORKTREE".to_owned()
  }
}

fn studio_is_skippable_git_path(path: &str) -> bool {
  let lower = path.to_ascii_lowercase();
  let file_name = Path::new(&lower)
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or(&lower);
  if matches!(
    file_name,
    "cargo.lock" | "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock" | "poetry.lock" | "uv.lock"
  ) {
    return true;
  }
  matches!(
    Path::new(&lower).extension().and_then(|e| e.to_str()),
    Some(
      "png"
        | "jpg"
        | "jpeg"
        | "gif"
        | "webp"
        | "ico"
        | "icns"
        | "pdf"
        | "wasm"
        | "packdump"
        | "ttf"
        | "otf"
        | "woff"
        | "woff2"
        | "zip"
        | "tar"
        | "gz"
        | "pptx"
        | "mp4"
        | "mov"
        | "webm"
        | "apng"
        | "mp3"
        | "wav"
    )
  )
}

fn studio_extract_unified_hunks(raw_diff: &str) -> String {
  let mut out = Vec::new();
  let mut in_hunk = false;
  for line in raw_diff.lines() {
    if line.starts_with("@@ ") {
      in_hunk = true;
      out.push(line);
    } else if in_hunk {
      if line.starts_with("diff --git ") {
        break;
      }
      if line.starts_with('+')
        || line.starts_with('-')
        || line.starts_with(' ')
        || line.starts_with("\\ No newline")
      {
        out.push(line);
      }
    }
  }
  out.join("\n")
}

fn studio_git_file_patch(
  repo_root: &Path,
  git_spec: &str,
  rel_path: &str,
) -> Result<String, String> {
  let trimmed = git_spec.trim();
  let raw = if trimmed.eq_ignore_ascii_case("staged") || trimmed.eq_ignore_ascii_case("index") {
    studio_run_git(repo_root, &["diff", "--cached", "-U3", "--", rel_path])?
  } else if trimmed.eq_ignore_ascii_case("worktree") || trimmed.eq_ignore_ascii_case("unstaged") {
    studio_run_git(repo_root, &["diff", "-U3", "--", rel_path])?
  } else if trimmed.contains("..") {
    studio_run_git(repo_root, &["diff", "-U3", trimmed, "--", rel_path])?
  } else {
    studio_run_git(
      repo_root,
      &[
        "show",
        "--format=",
        "-U3",
        "--root",
        trimmed,
        "--",
        rel_path,
      ],
    )?
  };
  Ok(studio_extract_unified_hunks(&raw))
}

fn studio_collect_git_changes(
  repo_root: &Path,
  git_spec: &str,
) -> Result<(Vec<GitFileChange>, Option<String>), String> {
  let trimmed = git_spec.trim();
  let is_staged = trimmed.eq_ignore_ascii_case("staged") || trimmed.eq_ignore_ascii_case("index");
  let is_worktree =
    trimmed.eq_ignore_ascii_case("worktree") || trimmed.eq_ignore_ascii_case("unstaged");
  let is_range = trimmed.contains("..");

  let name_status_raw = if is_staged {
    studio_run_git(repo_root, &["diff", "--cached", "--name-status"])?
  } else if is_worktree {
    studio_run_git(repo_root, &["diff", "--name-status"])?
  } else if is_range {
    studio_run_git(repo_root, &["diff", "--name-status", trimmed])?
  } else {
    studio_run_git(
      repo_root,
      &["show", "--format=", "--name-status", "--root", trimmed],
    )?
  };

  let head_ref_for_subject = if is_staged || is_worktree {
    None
  } else if let Some((_, right)) = trimmed.split_once("...") {
    Some(if right.is_empty() { "HEAD" } else { right })
  } else if let Some((_, right)) = trimmed.split_once("..") {
    Some(if right.is_empty() { "HEAD" } else { right })
  } else {
    Some(trimmed)
  };
  let commit_subject = head_ref_for_subject
    .and_then(|rev| studio_run_git(repo_root, &["show", "-s", "--format=%s", rev]).ok())
    .map(|s| s.trim().to_owned())
    .filter(|s| !s.is_empty());

  let mut changes = Vec::new();
  for line in name_status_raw.lines() {
    let trimmed_line = line.trim();
    if trimmed_line.is_empty() {
      continue;
    }
    let cols: Vec<&str> = trimmed_line.split('\t').collect();
    if cols.len() < 2 {
      continue;
    }
    let status = cols[0].chars().next().unwrap_or('M').to_string();
    let rel_path = if cols.len() >= 3 && (status == "R" || status == "C") {
      cols[2].trim().to_owned()
    } else {
      cols[1].trim().to_owned()
    };
    if rel_path.is_empty() || studio_is_skippable_git_path(&rel_path) {
      continue;
    }
    let patch = studio_git_file_patch(repo_root, trimmed, &rel_path).unwrap_or_default();
    let after_content = if patch.trim().is_empty() && status != "D" {
      if is_worktree {
        std::fs::read_to_string(repo_root.join(&rel_path)).ok()
      } else if is_staged {
        studio_run_git(repo_root, &["show", &format!(":{rel_path}")]).ok()
      } else if let Some(rev) = head_ref_for_subject {
        studio_run_git(repo_root, &["show", &format!("{rev}:{rel_path}")]).ok()
      } else {
        None
      }
    } else {
      None
    };
    if patch.trim().is_empty() && after_content.is_none() {
      continue;
    }
    changes.push(GitFileChange {
      path: rel_path,
      status,
      patch,
      after_content,
    });
  }
  Ok((changes, commit_subject))
}

fn default_visual_widget(kind: VisualWidgetKind) -> VisualWidget {
  match kind {
    VisualWidgetKind::Array => VisualWidget::Array(VisualArray {
      label: Some("nums".to_owned()),
      values: vec!["2", "5", "8", "12", "16"]
        .into_iter()
        .map(str::to_owned)
        .collect(),
      show_indices: true,
      pointers: vec![
        VisualPointer {
          name: "L".to_owned(),
          index: 0,
          tone: Tone::Info,
          position: PointerPosition::Top,
        },
        VisualPointer {
          name: "R".to_owned(),
          index: 3,
          tone: Tone::Accent,
          position: PointerPosition::Top,
        },
      ],
      ranges: vec![VisualRange {
        start: 0,
        end: 3,
        label: Some("window".to_owned()),
        tone: Tone::Accent,
      }],
      highlights: Vec::new(),
    }),
    VisualWidgetKind::Matrix => VisualWidget::Matrix(VisualMatrix {
      label: Some("dp".to_owned()),
      row_headers: vec!["i=0".to_owned(), "i=1".to_owned()],
      col_headers: vec!["c=0".to_owned(), "1".to_owned(), "2".to_owned()],
      rows: vec![
        vec!["0".to_owned(), "0".to_owned(), "0".to_owned()],
        vec!["0".to_owned(), "1".to_owned(), "3".to_owned()],
      ],
      active: Some(MatrixCoord { row: 1, col: 2 }),
      sources: vec![MatrixCoord { row: 0, col: 2 }],
      highlights: Vec::new(),
      tone: Tone::Accent,
    }),
    VisualWidgetKind::Stack => VisualWidget::Stack(VisualStack {
      label: Some("st".to_owned()),
      items: vec!["73".to_owned(), "71".to_owned(), "69".to_owned()],
      tone: Tone::Info,
      changed_top: true,
    }),
    VisualWidgetKind::Queue => VisualWidget::Queue(VisualQueue {
      label: Some("q".to_owned()),
      items: vec!["A".to_owned(), "B".to_owned(), "C".to_owned()],
      tone: Tone::Accent,
      changed_front: false,
      changed_back: true,
    }),
    VisualWidgetKind::Map => VisualWidget::Map(VisualMap {
      label: Some("freq".to_owned()),
      entries: vec![
        MapEntry {
          key: "a".to_owned(),
          value: "2".to_owned(),
          tone: Some(Tone::Info),
          changed: false,
          dimmed: false,
        },
        MapEntry {
          key: "b".to_owned(),
          value: "1".to_owned(),
          tone: Some(Tone::Success),
          changed: true,
          dimmed: false,
        },
      ],
    }),
    VisualWidgetKind::List => VisualWidget::List(VisualList {
      label: Some("head".to_owned()),
      nodes: vec!["10".to_owned(), "20".to_owned(), "30".to_owned()],
      pointers: vec![VisualPointer {
        name: "curr".to_owned(),
        index: 1,
        tone: Tone::Accent,
        position: PointerPosition::Top,
      }],
      highlights: Vec::new(),
      show_null: true,
    }),
    VisualWidgetKind::Tree => VisualWidget::Tree(VisualTree {
      label: Some("min_heap".to_owned()),
      nodes: ["2", "5", "4", "9", "7", "8"]
        .into_iter()
        .map(|s| Some(s.to_owned()))
        .collect(),
      show_indices: true,
      pointers: vec![VisualPointer {
        name: "i".to_owned(),
        index: 1,
        tone: Tone::Accent,
        position: PointerPosition::Top,
      }],
      highlights: vec![VisualCellHighlight {
        index: 1,
        tone: Tone::Accent,
        changed: true,
        dimmed: false,
      }],
      active_edges: vec![1],
      tone: Tone::Accent,
    }),
    VisualWidgetKind::Graph => VisualWidget::Graph(VisualGraph {
      label: Some("G".to_owned()),
      layout: GraphLayoutMode::Coords,
      directed: true,
      nodes: vec![
        GraphNode {
          id: "A".to_owned(),
          label: None,
          badge: Some("d=0".to_owned()),
          x: Some(0.14),
          y: Some(0.50),
          tone: Some(Tone::Success),
          changed: false,
          dimmed: false,
        },
        GraphNode {
          id: "B".to_owned(),
          label: None,
          badge: Some("d=2".to_owned()),
          x: Some(0.52),
          y: Some(0.20),
          tone: Some(Tone::Accent),
          changed: true,
          dimmed: false,
        },
        GraphNode {
          id: "C".to_owned(),
          label: None,
          badge: Some("d=5".to_owned()),
          x: Some(0.86),
          y: Some(0.50),
          tone: None,
          changed: false,
          dimmed: false,
        },
      ],
      edges: vec![
        GraphEdge {
          from: "A".to_owned(),
          to: "B".to_owned(),
          weight: Some("2".to_owned()),
          tone: Some(Tone::Accent),
          active: true,
          dimmed: false,
        },
        GraphEdge {
          from: "B".to_owned(),
          to: "C".to_owned(),
          weight: Some("3".to_owned()),
          tone: None,
          active: false,
          dimmed: false,
        },
      ],
      pointers: vec![GraphPointer {
        name: "u".to_owned(),
        node: "B".to_owned(),
        tone: Tone::Accent,
      }],
    }),
  }
}

fn normalize_hex_color(raw: &str, fallback: &str) -> String {
  let trimmed = raw.trim();
  let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
  if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
    format!("#{}", hex.to_ascii_lowercase())
  } else {
    fallback.to_owned()
  }
}

fn opt_non_empty(raw: String) -> Option<String> {
  if raw.trim().is_empty() {
    None
  } else {
    Some(raw)
  }
}

fn terminal_slot_mut(doc: &mut Document, active_step: usize) -> Option<&mut Option<TerminalDock>> {
  match &mut doc.card {
    Card::Single(c) => Some(&mut c.terminal),
    Card::Split(c) => Some(&mut c.terminal),
    Card::Diff(c) => Some(&mut c.terminal),
    Card::Sequence(c) => c.steps.get_mut(active_step).map(|s| &mut s.terminal),
  }
}

fn build_new_starter_document(
  kind: NewCardKind,
  theme: ThemePreset,
  font_family: Option<String>,
) -> Document {
  let theme_cfg = ThemeConfig {
    preset: theme,
    chrome: ChromeStyle::Macos,
    shadow: ShadowStyle::Layered,
    font_family: font_family
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(ToOwned::to_owned),
    ..ThemeConfig::default()
  };

  match kind {
    NewCardKind::Single => Document {
      version: IR_VERSION.to_owned(),
      meta: Meta {
        slug: "new-card".to_owned(),
        title: "Untitled Code Card".to_owned(),
        subtitle: Some("Edit code, theme, focus, or watermark on the left".to_owned()),
        caption: None,
        badges: Vec::new(),
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
        allow_placeholders: false,
      },
      canvas: CanvasConfig {
        preset: CanvasPreset::Ppt16x9,
        transparent: true,
        min_font_size: Some(CanvasPreset::Ppt16x9.recommended_min_font_size()),
        ..CanvasConfig::default()
      },
      theme: theme_cfg,
      card: Card::Single(SingleCard {
        filename: Some("src/main.rs".to_owned()),
        language: "rust".to_owned(),
        line_start: 1,
        code: "fn main() {\n  println!(\"Hello, CodeCard!\");\n}\n".to_owned(),
        cursor: None,
        focus: None,
        diff: Vec::new(),
        fold: Vec::new(),
        annotations: Vec::new(),
        values: Vec::new(),
        visual: None,
        terminal: None,
      }),
      overrides: Overrides::default(),
    },
    NewCardKind::Split => Document {
      version: IR_VERSION.to_owned(),
      meta: Meta {
        slug: "split-comparison".to_owned(),
        title: "Before vs After Comparison".to_owned(),
        subtitle: Some("Side-by-side comparison card".to_owned()),
        caption: None,
        badges: Vec::new(),
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
        allow_placeholders: false,
      },
      canvas: CanvasConfig {
        preset: CanvasPreset::Ppt16x9,
        transparent: true,
        min_font_size: Some(CanvasPreset::Ppt16x9.recommended_min_font_size()),
        ..CanvasConfig::default()
      },
      theme: theme_cfg,
      card: Card::Split(Box::new(SplitCard {
        layout: SplitLayout::Horizontal,
        ratio: 0.5,
        left: CodePane {
          label: "Before".to_owned(),
          tone: Some(Tone::Danger),
          filename: Some("before.rs".to_owned()),
          language: "rust".to_owned(),
          line_start: 1,
          code: "let value = items.get(0).unwrap();\nprintln!(\"{value}\");\n".to_owned(),
          cursor: None,
          focus: None,
          diff: Vec::new(),
          fold: Vec::new(),
          annotations: Vec::new(),
          values: Vec::new(),
        },
        right: CodePane {
          label: "After".to_owned(),
          tone: Some(Tone::Success),
          filename: Some("after.rs".to_owned()),
          language: "rust".to_owned(),
          line_start: 1,
          code: "if let Some(value) = items.first() {\n  println!(\"{value}\");\n}\n".to_owned(),
          cursor: None,
          focus: None,
          diff: Vec::new(),
          fold: Vec::new(),
          annotations: Vec::new(),
          values: Vec::new(),
        },
        terminal: None,
      })),
      overrides: Overrides::default(),
    },
    NewCardKind::Diff => Document {
      version: IR_VERSION.to_owned(),
      meta: Meta {
        slug: "code-diff".to_owned(),
        title: "Refactor Diff".to_owned(),
        subtitle: Some("Inline word-level diff".to_owned()),
        caption: None,
        badges: Vec::new(),
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
        allow_placeholders: false,
      },
      canvas: CanvasConfig {
        preset: CanvasPreset::Ppt16x9,
        transparent: true,
        min_font_size: Some(CanvasPreset::Ppt16x9.recommended_min_font_size()),
        ..CanvasConfig::default()
      },
      theme: theme_cfg,
      card: Card::Diff(DiffCard {
        filename: Some("src/lib.rs".to_owned()),
        language: "rust".to_owned(),
        line_start: 1,
        view: DiffView::WordInline,
        before: Some("pub fn greet(name: &str) -> String {\n  format!(\"Hi {name}\")\n}\n".to_owned()),
        after: Some(
          "pub fn greet(name: &str) -> String {\n  format!(\"Hello, {name}!\")\n}\n".to_owned(),
        ),
        patch: None,
        focus: None,
        annotations: Vec::new(),
        terminal: None,
      }),
      overrides: Overrides::default(),
    },
    NewCardKind::Sequence => Document {
      version: IR_VERSION.to_owned(),
      meta: Meta {
        slug: "code-sequence".to_owned(),
        title: "Step-by-Step Code Evolution".to_owned(),
        subtitle: Some("Magic Move animation & progressive slides".to_owned()),
        caption: None,
        badges: Vec::new(),
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
        allow_placeholders: false,
      },
      canvas: CanvasConfig {
        preset: CanvasPreset::Video16x9,
        transparent: true,
        min_font_size: Some(CanvasPreset::Video16x9.recommended_min_font_size()),
        ..CanvasConfig::default()
      },
      theme: theme_cfg,
      card: Card::Sequence(SequenceCard {
        filename: Some("src/handler.rs".to_owned()),
        language: "rust".to_owned(),
        line_start: 1,
        fps: 30,
        progress_badge: false,
        steps: vec![
          SequenceStep {
            id: "step-1".to_owned(),
            title: Some("Initial implementation".to_owned()),
            narration: None,
            at: None,
            duration_ms: Some(2200),
            transition: TransitionKind::Cut,
            transition_ms: 0,
            camera: None,
            cover: None,
            code: Some(
              "pub fn parse_port(raw: &str) -> u16 {\n  raw.parse().unwrap_or(8080)\n}\n".to_owned(),
            ),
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
          },
          SequenceStep {
            id: "step-2".to_owned(),
            title: Some("Explicit error propagation".to_owned()),
            narration: None,
            at: None,
            duration_ms: Some(2600),
            transition: TransitionKind::MagicMove,
            transition_ms: 650,
            camera: None,
            cover: None,
            code: Some(
              "pub fn parse_port(raw: &str) -> Result<u16, ParseIntError> {\n  raw.trim().parse()\n}\n"
                .to_owned(),
            ),
            filename: None,
            language: None,
            cursor: None,
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "raw.trim().parse()".to_owned(),
                  occurrence: None,
                },
                tone: Tone::Success,
                badge: Some("1".to_owned()),
                label: Some("Propagate invalid port errors cleanly".to_owned()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: Vec::new(),
            visual: None,
            terminal: None,
          },
        ],
      }),
      overrides: Overrides::default(),
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn all_four_built_in_samples_load_with_zero_errors_and_pure_svg() {
    for sample in BuiltInSample::ALL {
      let ws = StudioWorkspace::from_sample(sample).expect("load built-in sample");
      assert!(
        ws.lint_report.ok,
        "sample {:?} had errors: {:?}",
        sample, ws.lint_report.diagnostics
      );
      assert!(ws.preview.svg.starts_with("<svg "));
      assert!(!ws.preview.svg.contains("foreignObject"));
      assert!(ws.preview.width > 100.0 && ws.preview.height > 100.0);
    }
  }

  #[test]
  fn hot_reload_preserves_overrides_and_reports_orphans_without_corrupting_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("card.codecard.yaml");
    std::fs::write(&path, SAMPLE_PPT).expect("write initial sample");

    let mut ws = StudioWorkspace::from_file(&path).expect("open from disk");
    ws.nudge_annotation_override("snapshot_copy", 16.0, -8.0)
      .expect("nudge annotation");
    assert_eq!(ws.doc.overrides.annotations["snapshot_copy"].dx, 16.0);
    assert_eq!(ws.doc.overrides.annotations["snapshot_copy"].dy, -8.0);

    // Simulate external AI agent updating the card title on disk without writing `overrides`.
    let ai_updated = SAMPLE_PPT.replace(
      "Avoid Holding std::sync::Mutex Across .await",
      "Release MutexGuard Before .await",
    );
    std::fs::write(&path, &ai_updated).expect("external write");

    let outcome = ws.reload_from_disk();
    assert_eq!(
      outcome,
      ReloadOutcome::Reloaded {
        preserved_overrides: true,
        orphan_warnings: 0,
      }
    );
    assert_eq!(ws.doc.meta.title, "Release MutexGuard Before .await");
    assert_eq!(ws.doc.overrides.annotations["snapshot_copy"].dx, 16.0);
    assert_eq!(ws.doc.overrides.annotations["snapshot_copy"].dy, -8.0);

    // Now simulate external AI renaming the annotation ID -> orphan override warning surfaced.
    let ai_renamed = ai_updated.replace("id: \"snapshot_copy\"", "id: \"copy_val\"");
    std::fs::write(&path, &ai_renamed).expect("external rename");
    let outcome2 = ws.reload_from_disk();
    assert_eq!(
      outcome2,
      ReloadOutcome::Reloaded {
        preserved_overrides: true,
        orphan_warnings: 1,
      }
    );

    // Safe `--fix` cleanly prunes the orphan override while keeping semantic card intact.
    let fix = ws.run_safe_fixes().expect("run safe fixes");
    assert!(!fix.actions.is_empty());
    assert!(!ws.doc.overrides.annotations.contains_key("snapshot_copy"));
  }

  #[test]
  fn self_write_suppresses_immediate_reload_echo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("echo.codecard.yaml");
    std::fs::write(&path, SAMPLE_PPT).expect("seed");

    let mut ws = StudioWorkspace::from_file(&path).expect("open");
    ws.nudge_annotation_override("snapshot_copy", 4.0, 0.0)
      .expect("edit");
    ws.save().expect("save");
    assert!(!ws.dirty);
    assert_eq!(ws.reload_from_disk(), ReloadOutcome::SkippedSelfWrite);
  }

  #[test]
  fn sequence_workspace_supports_step_selection_and_timeline_scrub() {
    let mut ws =
      StudioWorkspace::from_sample(BuiltInSample::VideoSequence).expect("load sequence sample");
    assert_eq!(ws.preview.step_count, 3);
    assert!(ws.total_duration_ms() >= 6_000);

    ws.select_step(1).expect("select step 1");
    assert_eq!(ws.preview.step_index, 1);

    // Scrub into the middle of the Magic Move transition between step 0 and step 1.
    let step1_start = ws.storyboard.as_ref().expect("storyboard").steps[1].start_ms;
    ws.scrub_time_ms(step1_start + 300)
      .expect("scrub mid-transition");
    assert!(ws.preview.svg.starts_with("<svg "));
    assert!(!ws.preview.svg.contains("foreignObject"));
  }

  #[test]
  fn undo_and_redo_roundtrip_overrides_atomically() {
    let mut ws = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load");
    assert!(!ws.history.can_undo());
    ws.nudge_annotation_override("snapshot_copy", 12.0, 6.0)
      .expect("nudge");
    assert!(ws.history.can_undo());
    assert_eq!(ws.doc.overrides.annotations["snapshot_copy"].dx, 12.0);

    let undone = ws.undo().expect("undo");
    assert!(undone.is_some());
    assert!(!ws.doc.overrides.annotations.contains_key("snapshot_copy"));
    assert!(ws.history.can_redo());

    let redone = ws.redo().expect("redo");
    assert!(redone.is_some());
    assert_eq!(ws.doc.overrides.annotations["snapshot_copy"].dx, 12.0);
  }

  #[test]
  fn inspector_theme_and_canvas_mutators_support_undo_and_diagnostic_line_lookup() {
    let mut ws = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load");
    ws.set_theme_preset(ThemePreset::AcademicPrint)
      .expect("switch theme");
    assert_eq!(ws.doc.theme.preset, ThemePreset::AcademicPrint);
    ws.set_canvas_preset(CanvasPreset::A4Print)
      .expect("switch canvas");
    assert_eq!(ws.doc.canvas.preset, CanvasPreset::A4Print);

    let diag = Diagnostic::warning(
      codecard_core::diagnostics::DiagnosticCode::ExcessiveDensity,
      Some("canvas.preset".to_owned()),
      "dense".to_owned(),
      None::<String>,
    );
    let line = ws.locate_diagnostic_line(&diag);
    assert!(
      line.is_some(),
      "expected diagnostic path lookup to find preset line in YAML"
    );

    ws.undo().expect("undo canvas");
    assert_eq!(ws.doc.canvas.preset, CanvasPreset::Ppt16x9);
    ws.undo().expect("undo theme");
    assert_eq!(ws.doc.theme.preset, ThemePreset::TokyoNight);

    // Verify gradient backdrop switching + Undo/Redo atomicity.
    ws.set_backdrop(Some(Backdrop::Preset(
      codecard_core::ir::BackdropPreset::Sunset,
    )))
    .expect("set backdrop");
    assert_eq!(
      ws.doc.canvas.backdrop,
      Some(Backdrop::Preset(codecard_core::ir::BackdropPreset::Sunset))
    );
    assert!(ws.preview.svg.contains("canvas-backdrop-grad"));
    ws.undo().expect("undo backdrop");
    assert!(ws.doc.canvas.backdrop.is_none());
    ws.redo().expect("redo backdrop");
    assert_eq!(
      ws.doc.canvas.backdrop,
      Some(Backdrop::Preset(codecard_core::ir::BackdropPreset::Sunset))
    );
  }

  #[test]
  fn studio_custom_font_selection_supports_undo_and_dynamic_font_face() {
    let mut ws = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load");
    assert_eq!(ws.active_code_font_family(), "JetBrains Mono");

    ws.set_font_family(Some("UnknownCustomMono".to_owned()))
      .expect("set unknown font");
    assert_eq!(
      ws.doc.theme.font_family.as_deref(),
      Some("UnknownCustomMono")
    );
    assert!(
      ws.lint_report
        .diagnostics
        .iter()
        .any(|d| d.code == codecard_core::diagnostics::DiagnosticCode::FontNotFound)
    );

    ws.undo().expect("undo font");
    assert!(ws.doc.theme.font_family.is_none());

    let monaco = Path::new("/System/Library/Fonts/Monaco.ttf");
    if monaco.exists() {
      let family = ws.load_custom_font_file(monaco).expect("load monaco");
      assert_eq!(family, "Monaco");
      assert_eq!(ws.active_code_font_family(), "Monaco");
      assert!(ws.preview.svg.contains("Monaco"));
      assert!(ws.custom_font_face_css().contains("font-family: 'Monaco';"));
      assert!(ws.lint_report.is_strict_ok());
    }
  }

  #[test]
  fn editor_font_preferences_do_not_dirty_document_and_inject_font_face() {
    let mut ws = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load");
    assert!(!ws.dirty);
    assert!(ws.doc.theme.font_family.is_none());

    ws.set_editor_font_family(Some("Menlo".to_owned()));
    assert!(!ws.dirty);
    assert!(ws.doc.theme.font_family.is_none());
    assert_eq!(
      ws.font_options().editor_font_family.as_deref(),
      Some("Menlo")
    );
    assert!(
      ws.available_code_fonts(&[])
        .iter()
        .any(|f| f.eq_ignore_ascii_case("Menlo"))
    );

    let monaco = Path::new("/System/Library/Fonts/Monaco.ttf");
    if monaco.exists() {
      let family = ws
        .load_font_file_for_editor(monaco)
        .expect("load editor monaco");
      assert_eq!(family, "Monaco");
      assert!(!ws.dirty, "loading an editor font must never dirty the IR");
      assert!(
        ws.doc.theme.font_family.is_none(),
        "editor font load must not mutate card theme.font_family"
      );
      assert_eq!(ws.active_code_font_family(), "JetBrains Mono");
      assert!(ws.custom_font_face_css().contains("font-family: 'Monaco';"));

      let (default_name, _) = ws
        .set_default_card_font_family(Some("Monaco".to_owned()))
        .expect("set default card font");
      assert_eq!(default_name, "Monaco");
      assert!(!ws.dirty);
      assert_eq!(ws.active_code_font_family(), "Monaco");
    }
  }

  #[test]
  fn visual_editor_content_mutators_sync_ir_preserve_overrides_and_support_undo() {
    // 1. Single card: metadata, code, terminal dock, overrides preservation, and coalesced Undo.
    let mut ws = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load single");
    ws.nudge_annotation_override("snapshot_copy", 8.0, -4.0)
      .expect("add override");
    ws.set_meta_title("Visual Edited Title".to_owned())
      .expect("set title");
    ws.set_meta_title("Visual Edited Title v2".to_owned())
      .expect("coalesced second title edit");
    assert_eq!(ws.doc.meta.title, "Visual Edited Title v2");
    assert!(ws.raw_source.contains("Visual Edited Title v2"));
    assert!(ws.preview.svg.contains("Visual Edited Title v2"));
    // Manual override must stay intact across visual edits.
    assert_eq!(ws.doc.overrides.annotations["snapshot_copy"].dx, 8.0);

    // Coalesced title edits revert in ONE undo step back to the original title.
    ws.undo().expect("undo coalesced title");
    assert_ne!(ws.doc.meta.title, "Visual Edited Title v2");
    assert_ne!(ws.doc.meta.title, "Visual Edited Title");

    ws.set_single_filename("src/new_worker.rs".to_owned())
      .expect("set filename");
    ws.set_single_language("rust".to_owned()).expect("set lang");
    ws.set_terminal_enabled(false).expect("disable terminal");
    assert!(ws.active_terminal().is_none());
    ws.set_terminal_enabled(true).expect("re-enable terminal");
    ws.set_terminal_command("cargo test --workspace".to_owned())
      .expect("set terminal cmd");
    assert_eq!(
      ws.active_terminal().and_then(|t| t.command.as_deref()),
      Some("cargo test --workspace")
    );

    // 2. Split card: left/right pane editing + layout direction toggle.
    let mut split_ws = StudioWorkspace::from_sample(BuiltInSample::PdfSplit).expect("load split");
    split_ws
      .set_split_layout(SplitLayout::Vertical)
      .expect("set vertical");
    split_ws
      .update_split_pane(true, Some("split.right.label"), "Edit Right Label", |p| {
        p.label = "After (Lock-Free)".to_owned();
      })
      .expect("update right label");
    assert!(split_ws.raw_source.contains("After (Lock-Free)"));
    assert!(split_ws.preview.svg.contains("After (Lock-Free)"));

    // 3. Diff card: before/after editing & view switch.
    let mut diff_ws = StudioWorkspace::from_sample(BuiltInSample::DiffAuth).expect("load diff");
    diff_ws
      .set_diff_view(DiffView::Unified)
      .expect("switch diff view");
    diff_ws
      .set_diff_after("pub fn verify(a: &[u8], b: &[u8]) -> bool { ct_eq(a, b) }".to_owned())
      .expect("edit diff after");
    assert!(diff_ws.raw_source.contains("ct_eq(a, b)"));

    // 4. Sequence card: active step title & code update.
    let mut seq_ws =
      StudioWorkspace::from_sample(BuiltInSample::VideoSequence).expect("load sequence");
    seq_ws.select_step(1).expect("select step 1");
    seq_ws
      .set_active_step_title("Step 2: Constant-Time Guard".to_owned())
      .expect("set step title");
    assert!(seq_ws.raw_source.contains("Constant-Time Guard"));
  }

  #[test]
  fn wysiwyg_focus_and_annotation_editors_prefer_semantic_anchors_and_sync_overrides() {
    let lines = vec![
      "let a = init();".to_owned(),
      "let b = compute(a);".to_owned(),
      "let b = compute(a);".to_owned(),
      "    ".to_owned(),
      "finish(b);".to_owned(),
    ];
    // Single line prefers `Anchor::Match` with exact occurrence disambiguation.
    assert_eq!(
      synthesize_line_anchor(&lines, 10, 2, 2),
      Anchor::Match {
        pattern: "let b = compute(a);".to_owned(),
        occurrence: Some(2),
      }
    );
    // Multi-line prefers `Anchor::Range`.
    assert!(matches!(
      synthesize_line_anchor(&lines, 10, 0, 4),
      Anchor::Range { .. }
    ));
    // Blank line falls back cleanly to display line number.
    assert_eq!(
      synthesize_line_anchor(&lines, 10, 3, 3),
      Anchor::Line { line: 13 }
    );

    // Interactive workspace workflow: add focus highlight + add annotation + drag override + delete + undo.
    let mut ws = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load");
    let before_focus_len = ws
      .pane_authoring_snapshot(EditorPaneScope::Primary)
      .focus
      .map_or(0, |f| f.items.len());
    ws.add_focus_group_for_lines(EditorPaneScope::Primary, 0, 0, Tone::Warning)
      .expect("add focus on line 0");
    let after_focus = ws
      .pane_authoring_snapshot(EditorPaneScope::Primary)
      .focus
      .expect("focus present");
    assert_eq!(after_focus.items.len(), before_focus_len + 1);
    assert!(matches!(
      after_focus.items.last().expect("last").target,
      Anchor::Match { .. }
    ));

    // Edit existing focus item start/end line range (multi-line & reversed bounds + Undo).
    let snap_before = ws.pane_authoring_snapshot(EditorPaneScope::Primary);
    let first_item = &snap_before.focus.as_ref().expect("focus").items[0];
    assert_eq!(
      resolve_anchor_line_bounds(
        &first_item.target,
        &snap_before.lines,
        snap_before.line_start
      ),
      Some((19, 23))
    );
    ws.set_focus_item_line_range(EditorPaneScope::Primary, 0, 24, 20)
      .expect("set reversed focus line range 24..20");
    let snap_after = ws.pane_authoring_snapshot(EditorPaneScope::Primary);
    let updated_item = &snap_after.focus.as_ref().expect("focus").items[0];
    assert_eq!(
      resolve_anchor_line_bounds(
        &updated_item.target,
        &snap_after.lines,
        snap_after.line_start
      ),
      Some((20, 24))
    );
    ws.undo().expect("undo focus line range edit");
    let snap_undone = ws.pane_authoring_snapshot(EditorPaneScope::Primary);
    let restored_item = &snap_undone.focus.as_ref().expect("focus").items[0];
    assert_eq!(
      resolve_anchor_line_bounds(
        &restored_item.target,
        &snap_undone.lines,
        snap_undone.line_start
      ),
      Some((19, 23))
    );

    ws.set_focus_mode(EditorPaneScope::Primary, FocusMode::Popout)
      .expect("switch focus mode");
    assert_eq!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .focus
        .expect("focus")
        .mode,
      FocusMode::Popout
    );

    let ann_id = ws
      .add_annotation_for_line(EditorPaneScope::Primary, 6, Tone::Success)
      .expect("add semantic annotation");
    ws.nudge_annotation_override(&ann_id, 16.0, -8.0)
      .expect("drag new annotation");
    assert!(ws.doc.overrides.annotations.contains_key(&ann_id));

    // Removing the annotation prunes its manual override (zero orphan warnings) and Undo restores both!
    ws.remove_annotation_by_id(&ann_id)
      .expect("delete annotation");
    assert!(!ws.doc.overrides.annotations.contains_key(&ann_id));
    assert!(!ws.doc.card.annotation_ids().contains(&ann_id));

    ws.undo().expect("undo delete annotation");
    assert!(ws.doc.card.annotation_ids().contains(&ann_id));
    assert!(ws.doc.overrides.annotations.contains_key(&ann_id));
  }

  #[test]
  fn sequence_storyboard_step_editor_adds_duplicates_reorders_deletes_and_supports_undo() {
    let mut ws =
      StudioWorkspace::from_sample(BuiltInSample::VideoSequence).expect("load sequence sample");
    assert_eq!(ws.step_count(), 3);

    // Add a 4th step right after step 1 (inherits previous code cleanly).
    let added_idx = ws.add_sequence_step(1).expect("add step");
    assert_eq!(added_idx, 2);
    assert_eq!(ws.step_count(), 4);
    assert_eq!(ws.active_step, 2);
    assert!(ws.lint_report.ok);

    // Adjust transition, duration, camera zoom, and code inheritance.
    ws.set_active_step_timing(Some(2400), Some(TransitionKind::Typewriter), Some(500))
      .expect("set timing");
    ws.set_active_step_camera(CameraMode::FocusZoom, Some(1.25))
      .expect("set camera zoom");
    ws.set_active_step_inherit_code(false)
      .expect("materialize code");
    ws.set_active_step_inherit_code(true)
      .expect("re-inherit code");

    // Duplicate step 2 -> 5 steps total, with unique IDs and valid lint.
    let dup_idx = ws.duplicate_sequence_step(2).expect("duplicate step");
    assert_eq!(dup_idx, 3);
    assert_eq!(ws.step_count(), 5);
    assert!(ws.lint_report.ok);

    // Reorder step 1 up to step 0: step 0 must always retain concrete code (never None).
    let moved = ws.move_sequence_step(1, -1).expect("move step 1 -> 0");
    assert_eq!(moved, 0);
    if let Card::Sequence(ref seq) = ws.doc.card {
      assert!(
        seq.steps[0].code.is_some(),
        "step 0 must always materialize concrete code after reorder"
      );
    }

    // Delete down to 2 steps, then verify deleting below 2 is rejected cleanly.
    ws.remove_sequence_step(4).expect("delete step 4");
    ws.remove_sequence_step(3).expect("delete step 3");
    ws.remove_sequence_step(2).expect("delete step 2");
    assert_eq!(ws.step_count(), 2);
    assert!(ws.remove_sequence_step(1).is_err());

    // Undo restores step 2 cleanly.
    ws.undo().expect("undo delete");
    assert_eq!(ws.step_count(), 3);
  }

  #[test]
  fn new_card_and_smart_open_or_import_work_across_ir_and_source_files() {
    for kind in NewCardKind::ALL {
      let ws = StudioWorkspace::new_card_with_fonts(kind, StudioFontOptions::default())
        .expect("create starter card");
      assert!(ws.file_path.is_none());
      assert!(ws.dirty);
      assert!(
        ws.lint_report.is_strict_ok(),
        "starter {:?} should pass strict lint: {:?}",
        kind,
        ws.lint_report.diagnostics
      );
      assert!(ws.preview.svg.contains("<svg "));
    }

    let dir = tempfile::tempdir().expect("tempdir");
    // 1. Source file (`.rs`) imports cleanly as an unsaved Single card without attaching file_path.
    let rs_path = dir.path().join("demo.rs");
    std::fs::write(
      &rs_path,
      "pub fn add(a: i32, b: i32) -> i32 {\n  a + b\n}\n",
    )
    .expect("write rs");
    let (rs_ws, rs_kind) =
      StudioWorkspace::open_or_import_path_with_fonts(&rs_path, StudioFontOptions::default())
        .expect("import rs");
    assert!(matches!(
      rs_kind,
      PathOpenKind::ImportedSource { ref language, truncated: false, .. } if language == "rust"
    ));
    assert!(
      rs_ws.file_path.is_none(),
      "imported source must never attach original source path as Save target"
    );
    assert!(rs_ws.raw_source.contains("pub fn add"));
    assert!(rs_ws.preview.svg.contains(">pub</tspan>"));
    assert!(rs_ws.preview.svg.contains(">add</tspan>"));

    // 2. Non-IR JSON (`package.json`) imports cleanly as a JSON source card.
    let pkg_path = dir.path().join("package.json");
    std::fs::write(
      &pkg_path,
      "{\n  \"name\": \"demo\",\n  \"version\": \"1.0.0\"\n}\n",
    )
    .expect("write package.json");
    let (pkg_ws, pkg_kind) =
      StudioWorkspace::open_or_import_path_with_fonts(&pkg_path, StudioFontOptions::default())
        .expect("import package.json");
    assert!(matches!(
      pkg_kind,
      PathOpenKind::ImportedSource { ref language, .. } if language == "json"
    ));
    assert!(pkg_ws.file_path.is_none());

    // 3. Valid CodeCard IR `.codecard.yaml` opens with live file_path attached.
    let ir_path = dir.path().join("slide.codecard.yaml");
    std::fs::write(&ir_path, BuiltInSample::PptSingle.source()).expect("write ir");
    let (ir_ws, ir_kind) =
      StudioWorkspace::open_or_import_path_with_fonts(&ir_path, StudioFontOptions::default())
        .expect("open ir");
    assert_eq!(ir_kind, PathOpenKind::IrFile);
    assert_eq!(ir_ws.file_path.as_deref(), Some(ir_path.as_path()));
  }

  #[test]
  fn custom_gradient_layout_sliders_token_anchors_and_folds_support_undo() {
    let mut ws = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load ppt");

    // 1. Custom linear gradient backdrop + padding + explicit font size.
    ws.set_custom_gradient_backdrop(
      120.0,
      "#0ea5e9".to_owned(),
      "#6366f1".to_owned(),
      Some("#8b5cf6".to_owned()),
      20.0,
    )
    .expect("set custom gradient");
    assert!(matches!(ws.doc.canvas.backdrop, Some(Backdrop::Linear(_))));
    assert!(
      ws.preview
        .svg
        .contains("<linearGradient id=\"canvas-backdrop-grad\"")
    );

    ws.set_canvas_padding(48).expect("set padding");
    assert_eq!(ws.doc.canvas.padding, 48);

    ws.set_canvas_font_size(Some(18.5)).expect("set font size");
    assert_eq!(ws.doc.canvas.font_size, Some(18.5));
    ws.set_canvas_font_size(None).expect("reset font size auto");
    assert_eq!(ws.doc.canvas.font_size, None);

    // 2. Inline token extraction + token-targeted annotation + live anchor resolution.
    let tokens = extract_line_tokens("  let mut guard = state.counter.lock()?;");
    assert!(tokens.iter().any(|t| t.contains("state.counter.lock")));

    let ann_id = ws
      .add_annotation_for_token(
        EditorPaneScope::Primary,
        "state.counter.lock",
        Some(2),
        Tone::Info,
      )
      .expect("add token annotation");
    let snap = ws.pane_authoring_snapshot(EditorPaneScope::Primary);
    let ann = snap
      .annotations
      .iter()
      .find(|a| a.id == ann_id)
      .expect("annotation present");
    assert!(resolve_anchor_badge(&ann.target, &snap.lines, snap.line_start).is_ok());

    // 3. Semantic code folding CRUD + Undo.
    ws.add_fold_for_lines(
      EditorPaneScope::Primary,
      0,
      1,
      Some("... setup omitted ...".to_owned()),
    )
    .expect("add fold");
    assert_eq!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .folds
        .len(),
      1
    );
    assert!(ws.preview.svg.contains("setup omitted"));

    ws.update_fold_label(EditorPaneScope::Primary, 0, "... hidden ...".to_owned())
      .expect("edit fold label");
    assert!(ws.preview.svg.contains("hidden"));

    ws.remove_fold(EditorPaneScope::Primary, 0)
      .expect("remove fold");
    assert_eq!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .folds
        .len(),
      0
    );

    ws.undo().expect("undo remove fold");
    assert_eq!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .folds
        .len(),
      1
    );

    // 4. Visual line diff marks (`card.diff`) CRUD + semantic anchor + atomic Undo.
    ws.add_diff_mark_for_lines(EditorPaneScope::Primary, 2, 2, DiffMarkKind::Added)
      .expect("add diff mark");
    let marks = ws
      .pane_authoring_snapshot(EditorPaneScope::Primary)
      .diff_marks;
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].kind, DiffMarkKind::Added);

    ws.update_diff_mark_kind(EditorPaneScope::Primary, 0, DiffMarkKind::Removed)
      .expect("change diff mark kind");
    assert_eq!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .diff_marks[0]
        .kind,
      DiffMarkKind::Removed
    );

    ws.remove_diff_mark(EditorPaneScope::Primary, 0)
      .expect("remove diff mark");
    assert!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .diff_marks
        .is_empty()
    );
    ws.undo().expect("undo remove diff mark");
    assert_eq!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .diff_marks
        .len(),
      1
    );
  }

  #[test]
  fn v06_creative_editors_cover_progress_badge_step_lang_and_values_support_undo() {
    // 1. Live Value Lenses CRUD + Undo on Single card.
    let mut ws = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load ppt");
    ws.add_value_lens_for_line(EditorPaneScope::Primary, 1, Tone::Warning)
      .expect("add value lens");
    assert_eq!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .values
        .len(),
      1
    );
    ws.update_value_lens(
      EditorPaneScope::Primary,
      0,
      Some("val.0.text"),
      "Edit Value Lens",
      |v| {
        v.text = "payload = 42".to_owned();
        v.changed = true;
      },
    )
    .expect("update value lens");
    assert!(ws.preview.svg.contains("payload = 42"));
    ws.remove_value_lens(EditorPaneScope::Primary, 0)
      .expect("remove value lens");
    assert!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .values
        .is_empty()
    );
    ws.undo().expect("undo remove value lens");
    assert_eq!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .values
        .len(),
      1
    );

    // 2. Social Carousel Cover + Progress Badge + Per-Step Language Override + Undo.
    let mut seq_ws =
      StudioWorkspace::from_sample(BuiltInSample::SocialCarousel).expect("load social carousel");
    assert!(seq_ws.preview.svg.contains("progress-badge"));
    assert!(seq_ws.preview.svg.contains("id=\"cover-slide\""));

    seq_ws
      .set_sequence_progress_badge(false)
      .expect("disable progress badge");
    assert!(!seq_ws.preview.svg.contains("progress-badge"));
    seq_ws.undo().expect("undo progress badge");
    assert!(seq_ws.preview.svg.contains("progress-badge"));

    seq_ws
      .update_active_step_cover(None, "Edit Cover Title", |c| {
        c.title = "Custom Cover Headline".to_owned();
      })
      .expect("edit cover title");
    assert!(seq_ws.preview.svg.contains("Custom Cover Headline"));

    seq_ws.select_step(1).expect("select step 1");
    seq_ws
      .set_active_step_language("typescript".to_owned())
      .expect("set step language");
    if let Card::Sequence(ref seq) = seq_ws.doc.card {
      assert_eq!(seq.steps[1].language.as_deref(), Some("typescript"));
    } else {
      panic!("expected sequence card");
    }
    seq_ws.undo().expect("undo step language");
    if let Card::Sequence(ref seq) = seq_ws.doc.card {
      assert_eq!(seq.steps[1].language, None);
    }
  }

  #[test]
  fn v07_algorithm_editors_cover_badges_cursor_visual_dock_trace_import_and_undo() {
    // 1. Complexity badges + execution cursor + all 6 visual widgets + atomic Undo/Redo.
    let mut ws = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load ppt");
    ws.add_meta_badge("Time O(n)".to_owned(), Tone::Success)
      .expect("add badge");
    assert_eq!(ws.doc.meta.badges.len(), 1);
    assert!(ws.preview.svg.contains("id=\"header-badges\""));
    ws.remove_meta_badge(0).expect("remove badge");
    assert!(ws.doc.meta.badges.is_empty());
    ws.undo().expect("undo remove badge");
    assert_eq!(ws.doc.meta.badges.len(), 1);

    ws.set_cursor_for_line(EditorPaneScope::Primary, 2)
      .expect("set cursor");
    assert!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .cursor
        .is_some()
    );
    ws.clear_cursor(EditorPaneScope::Primary)
      .expect("clear cursor");
    assert!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .cursor
        .is_none()
    );
    ws.undo().expect("undo clear cursor");
    assert!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .cursor
        .is_some()
    );

    for kind in VisualWidgetKind::ALL {
      ws.add_visual_widget(kind).expect("add visual widget");
    }
    let snap = ws.pane_authoring_snapshot(EditorPaneScope::Primary);
    assert_eq!(snap.visual.as_ref().expect("visual panel").items.len(), 8);
    assert!(ws.preview.svg.contains("id=\"visual-panel\""));
    assert!(ws.preview.svg.contains("class=\"visual-tree\""));
    assert!(ws.preview.svg.contains("class=\"visual-graph\""));
    ws.set_visual_placement(VisualPlacement::Bottom)
      .expect("set placement");
    ws.set_visual_note("Invariant holds".to_owned())
      .expect("set note");
    assert!(ws.preview.svg.contains("Invariant holds"));
    ws.remove_visual_widget(0).expect("remove widget");
    assert_eq!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .visual
        .as_ref()
        .expect("visual")
        .items
        .len(),
      7
    );
    ws.undo().expect("undo remove widget");
    assert_eq!(
      ws.pane_authoring_snapshot(EditorPaneScope::Primary)
        .visual
        .as_ref()
        .expect("visual")
        .items
        .len(),
      8
    );

    // 1b. Binary Heap (Tree) and Dijkstra (Graph) built-in samples load strictly green.
    let heap_ws = StudioWorkspace::from_sample(BuiltInSample::AlgorithmBinaryHeap)
      .expect("load binary heap sample");
    assert!(heap_ws.lint_report.is_strict_ok());
    assert!(heap_ws.preview.svg.contains("class=\"visual-tree\""));
    let dijkstra_ws =
      StudioWorkspace::from_sample(BuiltInSample::AlgorithmDijkstra).expect("load dijkstra sample");
    assert!(dijkstra_ws.lint_report.is_strict_ok());
    assert!(dijkstra_ws.preview.svg.contains("class=\"visual-graph\""));

    // 2. Real trace.jsonl import via `open_or_import_path_with_fonts`.
    let dir = tempfile::tempdir().expect("tempdir");
    let trace_path = dir.path().join("demo.trace.jsonl");
    std::fs::write(
      &trace_path,
      r#"{"kind":"meta","title":"Trace Import Test","language":"python","code":"x = 1\ny = x + 1\n","badges":[{"text":"Time O(1)","tone":"success"}]}
{"line":1,"title":"Init x","vars":{"x":1},"visual":[{"kind":"array","label":"a","values":[1,2],"pointers":[{"name":"i","index":0}]}]}
{"line":2,"title":"Compute y","vars":{"x":1,"y":2},"visual":[{"kind":"array","label":"a","values":[1,3],"pointers":[{"name":"i","index":1}]}]}
"#,
    )
    .expect("write trace");
    let (trace_ws, open_kind) =
      StudioWorkspace::open_or_import_path_with_fonts(&trace_path, StudioFontOptions::default())
        .expect("import trace");
    assert!(matches!(
      open_kind,
      PathOpenKind::ImportedTrace {
        emitted_steps: 2,
        ..
      }
    ));
    assert!(trace_ws.preview.svg.contains("id=\"visual-panel\""));
    assert!(trace_ws.lint_report.is_strict_ok());
  }

  #[test]
  fn git_import_storyboard_and_single_diff_support_atomic_undo_redo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = dir.path();
    let git_ok = |args: &[&str]| {
      let out = Command::new("git")
        .current_dir(repo)
        .args(args)
        .env("GIT_AUTHOR_NAME", "CodeCard Studio")
        .env("GIT_AUTHOR_EMAIL", "studio@codecard.dev")
        .env("GIT_COMMITTER_NAME", "CodeCard Studio")
        .env("GIT_COMMITTER_EMAIL", "studio@codecard.dev")
        .output()
        .expect("git");
      assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
      );
    };

    git_ok(&["init", "-b", "main"]);
    std::fs::write(
      repo.join("server.rs"),
      "pub fn ping() -> &'static str {\n  \"ok\"\n}\n",
    )
    .expect("v1");
    git_ok(&["add", "server.rs"]);
    git_ok(&["commit", "-m", "chore: initial server"]);

    std::fs::write(
      repo.join("server.rs"),
      "pub fn ping(ready: bool) -> &'static str {\n  if ready { \"ok\" } else { \"warming\" }\n}\n",
    )
    .expect("v2 server");
    std::fs::write(
      repo.join("client.ts"),
      "export async function checkHealth() {\n  const res = await fetch('/health');\n  return res.text();\n}\n",
    )
    .expect("v2 client");
    git_ok(&["add", "server.rs", "client.ts"]);
    git_ok(&[
      "commit",
      "-m",
      "feat(health): readiness probe across server and client",
    ]);

    let mut ws = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load ppt");
    let orig_slug = ws.doc.meta.slug.clone();

    let summary = ws
      .import_git_in_place(repo, "HEAD~1..HEAD", true, 6)
      .expect("import multi-file git storyboard");
    assert_eq!(summary.card_kind, "sequence");
    assert_eq!(summary.file_count, 2);
    assert_eq!(summary.step_count, 3);
    assert!(ws.lint_report.is_strict_ok());
    assert!(ws.preview.svg.contains("id=\"cover-slide\""));

    // Single-file diff mode works cleanly too.
    let diff_sum = ws
      .import_git_in_place(&repo.join("server.rs"), "HEAD~1..HEAD", false, 6)
      .expect("import single file diff");
    assert_eq!(diff_sum.card_kind, "diff");
    assert_eq!(diff_sum.file_count, 1);
    assert!(ws.lint_report.is_strict_ok());

    // Two Undos restore the multi-file storyboard and then the original PPT card atomically.
    ws.undo().expect("undo diff");
    assert_eq!(ws.doc.card.kind_str(), "sequence");
    ws.undo().expect("undo storyboard");
    assert_eq!(ws.doc.meta.slug, orig_slug);
    ws.redo().expect("redo storyboard");
    assert_eq!(ws.doc.card.kind_str(), "sequence");
  }

  #[test]
  fn v10_24_gate_lint_prescan_autofix_render_audit_and_allow_placeholders() {
    let mut ws = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load ppt");
    assert!(
      ws.lint_report.is_strict_ok(),
      "built-in sample must pass all 24 gates + render audit: {:?}",
      ws.lint_report.diagnostics
    );

    // 1. Pasting Markdown-fenced + Tab-indented + unquoted version triggers fixable parse_error.
    let messy = "```yaml\nversion: 0.1\nmeta:\n\tslug: \"healed-studio\"\n  title: \"Healed Studio\"\ncard:\n  kind: \"single\"\n  language: \"rust\"\n  code: |\n    fn main() {\n      println!(\"hi\");\n    }\n```\n";
    assert!(ws.apply_raw_source(messy.to_owned(), "Paste IR").is_err());
    assert!(ws.parse_error.is_some());
    assert!(
      ws.effective_report().diagnostics.iter().any(|d| d.fixable),
      "expected fixable pre-parse hygiene diagnostic: {:?}",
      ws.effective_report().diagnostics
    );

    // One-click Auto-Fix heals pre-parse hygiene atomically even during parse_error state!
    let fix_res = ws.run_safe_fixes().expect("auto-fix hygiene");
    assert!(!fix_res.actions.is_empty());
    assert!(ws.parse_error.is_none());
    assert_eq!(ws.doc.meta.slug, "healed-studio");
    assert!(
      ws.lint_report.is_strict_ok(),
      "healed card must pass all 24 gates: {:?}",
      ws.lint_report.diagnostics
    );

    // Atomic Undo restores the pre-fix state cleanly (including parse_error status).
    ws.undo().expect("undo auto-fix");
    assert!(ws.parse_error.is_some());
    ws.redo().expect("redo auto-fix");
    assert!(ws.parse_error.is_none());
    assert_eq!(ws.doc.meta.slug, "healed-studio");

    // 2. Placeholder stub triggers PLACEHOLDER_CONTENT warning; Visual toggle clears it cleanly.
    ws.set_single_code("fn demo() {\n  // ... rest of implementation\n}\n".to_owned())
      .expect("set placeholder code");
    assert!(
      ws.lint_report
        .diagnostics
        .iter()
        .any(|d| d.code == codecard_core::diagnostics::DiagnosticCode::PlaceholderContent),
      "expected PLACEHOLDER_CONTENT warning: {:?}",
      ws.lint_report.diagnostics
    );

    ws.set_meta_allow_placeholders(true)
      .expect("enable allow_placeholders");
    assert!(
      !ws
        .lint_report
        .diagnostics
        .iter()
        .any(|d| d.code == codecard_core::diagnostics::DiagnosticCode::PlaceholderContent),
      "allow_placeholders=true must clear PLACEHOLDER_CONTENT: {:?}",
      ws.lint_report.diagnostics
    );
    ws.undo().expect("undo allow_placeholders");
    assert!(
      ws.lint_report
        .diagnostics
        .iter()
        .any(|d| d.code == codecard_core::diagnostics::DiagnosticCode::PlaceholderContent)
    );
  }

  #[test]
  fn v10_sequence_narration_editing_auto_timing_and_srt_tts_export() {
    let mut ws = StudioWorkspace::from_sample(BuiltInSample::VideoSequence).expect("load seq");
    assert_eq!(ws.narration_step_count(), 0);
    assert!(ws.apply_narration_auto_timing().is_err());

    // Edit narration across two steps with coalesced Undo/Redo.
    ws.set_step_narration(
      0,
      "首先看这里，直接用等号比较哈希会泄露时间侧信道。".to_owned(),
    )
    .expect("set step 0 narration");
    ws.set_step_narration(
      1,
      "Switching to constant_time_eq eliminates timing leaks across every byte.".to_owned(),
    )
    .expect("set step 1 narration");
    assert_eq!(ws.narration_step_count(), 2);

    // Auto-time recomputes monotonic `at` / `duration_ms` from bilingual speaking rates.
    let (steps, total_ms) = ws.apply_narration_auto_timing().expect("apply auto timing");
    assert!(steps >= 2);
    assert!(total_ms >= 3000);
    assert!(
      ws.lint_report.is_strict_ok(),
      "auto-timed narrated sequence must pass all 24 strict gates: {:?}",
      ws.lint_report.diagnostics
    );

    if let Card::Sequence(ref seq) = ws.doc.card {
      assert_eq!(seq.steps[0].at.as_deref(), Some("00:00.000"));
      assert!(seq.steps[1].at.is_some());
    } else {
      panic!("expected sequence card");
    }

    // Export pure-Rust `.srt` and `-tts.json` and verify roundtrip parsing.
    let dir = tempfile::tempdir().expect("tempdir");
    let snap = crate::export::ExportSnapshot::from_workspace(&ws);
    let srt_path = dir.path().join("demo.srt");
    let tts_path = dir.path().join("demo-tts.json");
    crate::export::export_snapshot_to_path(
      &snap,
      crate::export::StudioExportFormat::SubtitlesSrt,
      &srt_path,
    )
    .expect("export srt");
    crate::export::export_snapshot_to_path(
      &snap,
      crate::export::StudioExportFormat::TtsManifestJson,
      &tts_path,
    )
    .expect("export tts json");

    let srt_text = std::fs::read_to_string(&srt_path).expect("read srt");
    let srt_cues = codecard_core::animate::parse_srt(&srt_text).expect("roundtrip parse srt");
    assert_eq!(srt_cues.len(), 2);
    assert!(srt_cues[0].text.contains("时间侧信道"));

    let tts_text = std::fs::read_to_string(&tts_path).expect("read tts");
    let tts_cues = codecard_core::animate::parse_tts_json(&tts_text).expect("roundtrip parse tts");
    assert_eq!(tts_cues.len(), 2);
    assert!(tts_cues[1].text.contains("constant_time_eq"));

    // Undo restores previous timing atomically.
    ws.undo().expect("undo auto timing");
    assert_eq!(ws.narration_step_count(), 2);
  }
}
