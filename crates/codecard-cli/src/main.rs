//! Single-binary `codecard` CLI and stdio MCP Server entrypoint.

mod dap;
mod from_file;
mod markdown;
mod mcp;
mod specdraw_bridge;
mod templates;
mod trace;
mod validate;
mod video;

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;
use codecard_core::animate::{
  TimelineCue, bind_cues_to_document, build_storyboard, parse_srt, parse_tts_json,
};
use codecard_core::config::{UserConfig, apply_theme_policy};
use codecard_core::diagnostics::{Diagnostic, DiagnosticCode};
use codecard_core::export::html_player::{HtmlPlayerOptions, export_document_html_player};
use codecard_core::export::pdf::{
  PdfCoordOrigin, PdfOverlayPlacement, inspect_pdf_pages, overlay_document_on_pdf,
};
use codecard_core::export::pptx::{
  PptxImagePayload, export_document_pptx, export_pptx_slides, inject_pptx_placeholders,
  render_document_slides, render_document_step_payload, scan_pptx_placeholders,
};
use codecard_core::ir::{Card, Document, ThemePreset};
use codecard_core::lint::validate_document;
use codecard_core::render::{
  SvgTarget, render_document_all_steps_pdf, render_document_step_pdf, render_document_step_png,
  render_document_step_svg,
};
use codecard_core::text::{
  CodeFontPolicy, DEFAULT_CODE_FONT_FAMILY, FontBundle, TextEngine, TextRenderMode,
  discover_system_monospace_fonts,
};
use codecard_core::theme::{ThemeCategory, builtin_backdrops, builtin_themes};
use codecard_core::{IrFormat, detect_ir_format};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::json;

use crate::from_file::{FromFileArgs, run_from_file};
use crate::markdown::{MdArgs, run_md};
use crate::mcp::{parse_canvas_preset, parse_theme_preset, write_file_creating_parents};
use crate::templates::{StarterKind, starter_content};
use crate::trace::{TraceCommand, run_trace};
use crate::video::{VideoCommand, run_video};

#[derive(Debug, Parser)]
#[command(
  name = "codecard",
  version,
  about = "Pure-Rust declarative code card and code animation engine"
)]
struct Cli {
  /// Override the color theme preset (20 WCAG-AA presets, e.g. `dracula`, `nord`, `catppuccin-latte`).
  #[arg(long, global = true)]
  theme: Option<String>,

  /// Override the monospace code font family (e.g. `Monaco`, `Monaco Nerd Font`, `Fira Code`).
  #[arg(long, global = true)]
  font: Option<String>,

  /// Load custom `.ttf`/`.otf`/`.ttc` font file(s) (repeatable).
  #[arg(long = "font-file", global = true)]
  font_files: Vec<PathBuf>,

  /// Load all `.ttf`/`.otf`/`.ttc` font files from directory(ies) (repeatable).
  #[arg(long = "font-dir", global = true)]
  font_dirs: Vec<PathBuf>,

  /// Disable on-demand local OS system font lookup (strict bundled-only / CI mode).
  #[arg(long, global = true)]
  no_system_fonts: bool,

  #[command(subcommand)]
  command: Command,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum KindArg {
  Single,
  Split,
  Diff,
  Sequence,
  AlgorithmTrace,
  AlgorithmBinarySearch,
  AlgorithmDpKnapsack,
  AlgorithmMonotonicStack,
  AlgorithmBinaryHeap,
  AlgorithmDijkstra,
  PromptCompare,
  LogTriage,
  SocialCarousel,
  MultiTabFlow,
}

impl From<KindArg> for StarterKind {
  fn from(value: KindArg) -> Self {
    match value {
      KindArg::Single => Self::Single,
      KindArg::Split => Self::Split,
      KindArg::Diff => Self::Diff,
      KindArg::Sequence => Self::Sequence,
      KindArg::AlgorithmTrace => Self::AlgorithmTrace,
      KindArg::AlgorithmBinarySearch => Self::AlgorithmBinarySearch,
      KindArg::AlgorithmDpKnapsack => Self::AlgorithmDpKnapsack,
      KindArg::AlgorithmMonotonicStack => Self::AlgorithmMonotonicStack,
      KindArg::AlgorithmBinaryHeap => Self::AlgorithmBinaryHeap,
      KindArg::AlgorithmDijkstra => Self::AlgorithmDijkstra,
      KindArg::PromptCompare => Self::PromptCompare,
      KindArg::LogTriage => Self::LogTriage,
      KindArg::SocialCarousel => Self::SocialCarousel,
      KindArg::MultiTabFlow => Self::MultiTabFlow,
    }
  }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum IrFormatArg {
  Yaml,
  Json,
}

impl From<IrFormatArg> for IrFormat {
  fn from(value: IrFormatArg) -> Self {
    match value {
      IrFormatArg::Yaml => Self::Yaml,
      IrFormatArg::Json => Self::Json,
    }
  }
}

#[derive(Debug, Subcommand)]
enum Command {
  /// Prints engine version, supported IR version, and bundled syntax coverage.
  Info {
    /// Output machine-readable JSON instead of plain text.
    #[arg(long)]
    json: bool,
  },
  /// Lists bundled/local monospace fonts or sets your persistent default code font (e.g. `Monaco`).
  Fonts {
    #[command(subcommand)]
    action: Option<FontsCommand>,
  },
  /// Lists all 20 built-in WCAG-AA themes & 10 backdrops, or persists your default theme (`~/.config/codecard/config.yaml`).
  Themes {
    #[command(subcommand)]
    action: Option<ThemesCommand>,
  },
  /// Generates a clean, 0-lint starter `.codecard.yaml` or `.codecard.json` file.
  Init {
    /// Card kind to scaffold.
    #[arg(value_enum, default_value_t = KindArg::Single)]
    kind: KindArg,
    /// Card slug used for output filenames and PPTX `{{code:<slug>}}` slots.
    #[arg(long, default_value = "code-card")]
    slug: String,
    /// Optional canvas preset override (`auto`, `ppt-16x9`, `video-16x9`, `a4-print`, ...).
    #[arg(long)]
    preset: Option<String>,
    /// Serialization format (`yaml` or `json`).
    #[arg(long, value_enum, default_value_t = IrFormatArg::Yaml)]
    format: IrFormatArg,
    /// Write starter document to a file instead of stdout.
    #[arg(short, long)]
    output: Option<PathBuf>,
  },
  /// Extracts a real source file slice, Git diff, or Git commit history directly into IR.
  FromFile(FromFileArgs),
  /// Compiles real algorithm execution traces (`trace.jsonl`) into verified CodeCard IR.
  Trace {
    #[command(subcommand)]
    action: TraceCommand,
  },
  /// Strict IR validator with 24 deterministic quality gates, `--recursive`, `--verify-render`, `--source-root`, `--explain`, and lossless `--fix`.
  Validate(validate::ValidateArgs),
  /// Renders a CodeCard IR file to SVG, high-DPI PNG, pure-vector PDF, 16:9 PPTX, or offline interactive HTML player.
  Render {
    /// Input `.codecard.yaml` / `.codecard.json` file (or `-` for stdin).
    input: PathBuf,
    /// Comma-separated output formats (`svg`, `png`, `pdf`, `pptx`, `html-player`).
    #[arg(long, default_value = "svg,png")]
    format: String,
    /// Output directory (or exact file path when rendering a single format).
    #[arg(short, long, default_value = ".")]
    out: PathBuf,
    /// Raster scale factor for PNG / PPTX (default 2.0; use 3.0 for 300 DPI).
    #[arg(long, default_value_t = 2.0)]
    scale: f32,
    /// Optional canvas preset override without modifying the IR file.
    #[arg(long)]
    preset: Option<String>,
    /// 0-based step index when rendering a single step from a `sequence` card.
    #[arg(long, default_value_t = 0)]
    step: usize,
    /// Export every step of a `sequence` card as `<slug>-step-01.<ext>` ...
    #[arg(long)]
    all_steps: bool,
    /// Compact borderless `html-player` mode designed for blog / Slidev / docs `<iframe>` embeds.
    #[arg(long)]
    embed: bool,
    /// Refuse to render if any lint warning is present.
    #[arg(long)]
    strict: bool,
    /// Emit machine-readable JSON output manifest.
    #[arg(long)]
    json: bool,
  },
  /// Pure-Rust PPTX slide deck generation and existing `.pptx` placeholder injection.
  Pptx {
    #[command(subcommand)]
    action: PptxCommand,
  },
  /// Pure-Rust existing PDF page inspection and lossless vector code-card overlay.
  Pdf {
    #[command(subcommand)]
    action: PdfCommand,
  },
  /// Parallel transparent video animation rendering and background video compositing.
  Video {
    #[command(subcommand)]
    action: VideoCommand,
  },
  /// Incrementally renders or verifies fenced ```codecard blocks in Markdown/Slidev/Marp docs.
  Md(MdArgs),
  /// Canonicalizes YAML/JSON IR formatting and converts between YAML and JSON.
  Fmt {
    /// Input `.codecard.yaml` / `.codecard.json` file (or `-` for stdin).
    input: PathBuf,
    /// Convert output to `yaml` or `json` (defaults to preserving input format).
    #[arg(long, value_enum)]
    to: Option<IrFormatArg>,
    /// Rewrite input file in-place.
    #[arg(short, long)]
    write: bool,
    /// Exit non-zero if input is not canonically formatted.
    #[arg(long)]
    check: bool,
    /// Remove stale `overrides` entries while formatting.
    #[arg(long)]
    prune_overrides: bool,
    /// Explicitly upgrade legacy IR `"0.1"` documents to canonical `"1.0"` (preserves original version when omitted).
    #[arg(long)]
    upgrade_ir: bool,
  },
  /// Watches a `.codecard` file and re-validates + re-renders automatically on save.
  Watch {
    /// Input `.codecard.yaml` / `.codecard.json` file.
    input: PathBuf,
    /// Comma-separated output formats (`svg`, `png`, `pdf`, `pptx`).
    #[arg(long, default_value = "svg,png")]
    format: String,
    /// Output directory (or exact file path for a single format).
    #[arg(short, long, default_value = ".")]
    out: PathBuf,
    /// PNG raster scale factor.
    #[arg(long, default_value_t = 2.0)]
    scale: f32,
  },
  /// Exports the CodeCard IR v1.0 JSON Schema.
  Schema {
    /// Write schema to a file instead of stdout.
    #[arg(short, long)]
    output: Option<PathBuf>,
  },
  /// Generates shell completion scripts (`bash`, `zsh`, `fish`, `powershell`, `elvish`).
  Completions {
    /// Target shell.
    #[arg(value_enum)]
    shell: Shell,
  },
  /// Starts the zero-dependency stdio JSON-RPC 2.0 MCP Server.
  Mcp,
}

#[derive(Debug, Subcommand)]
enum PptxCommand {
  /// Exports one or more `.codecard` files into a widescreen 16:9 `.pptx` deck.
  Export {
    /// One or more input `.codecard.yaml` / `.codecard.json` files.
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// Output `.pptx` file path.
    #[arg(short, long)]
    output: PathBuf,
    /// Render scale factor (default 3.0 for crisp 300 DPI slides).
    #[arg(long, default_value_t = 3.0)]
    scale: f32,
    /// Emit JSON summary.
    #[arg(long)]
    json: bool,
  },
  /// Scans an existing `.pptx` template for `{{code:<slug>}}`, `{{diagram:<slug>}}`, `{{asset:<slug>}}`, and `descr="..."` slots.
  Scan {
    /// Existing `.pptx` template file path.
    template: PathBuf,
    /// Emit JSON placeholder report.
    #[arg(long)]
    json: bool,
  },
  /// Renders `.codecard` files (and optional `--specdraw` diagrams / `--asset` PNGs) and injects them in-place into matching `.pptx` placeholders.
  Inject {
    /// Existing `.pptx` template file path.
    template: PathBuf,
    /// Zero or more `.codecard.yaml` / `.codecard.json` files matched by `meta.slug`.
    cards: Vec<PathBuf>,
    /// Optional SpecDraw `.specdraw.yaml`/`.json` files (`<path>` or `<slug>=<path>`) rendered via optional `specdraw` CLI.
    #[arg(long = "specdraw")]
    specdraw: Vec<String>,
    /// Theme passed to optional `specdraw render` (`light`, `dark`, `doc`, `blueprint`, `academic`, `sketch`).
    #[arg(long = "specdraw-theme", default_value = "light")]
    specdraw_theme: String,
    /// Optional pre-rendered PNG assets (`<slug>=<path.png>` or `<path.png>`) for `{{diagram:...}}` / `{{asset:...}}` slots.
    #[arg(long = "asset")]
    assets: Vec<String>,
    /// Output `.pptx` file path.
    #[arg(short, long)]
    output: PathBuf,
    /// Render scale factor (default 3.0 for 300 DPI transparent PNGs).
    #[arg(long, default_value_t = 3.0)]
    scale: f32,
    /// Emit JSON injection summary.
    #[arg(long)]
    json: bool,
  },
}

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
enum PdfOriginArg {
  #[default]
  TopLeft,
  BottomLeft,
}

impl From<PdfOriginArg> for PdfCoordOrigin {
  fn from(value: PdfOriginArg) -> Self {
    match value {
      PdfOriginArg::TopLeft => Self::TopLeft,
      PdfOriginArg::BottomLeft => Self::BottomLeft,
    }
  }
}

#[derive(Debug, Subcommand)]
enum PdfCommand {
  /// Inspects an existing PDF and prints 1-based page numbers and MediaBox dimensions (pt).
  Info {
    /// Existing `.pdf` document path.
    input: PathBuf,
    /// Emit machine-readable JSON.
    #[arg(long)]
    json: bool,
  },
  /// Overlays a CodeCard IR document losslessly as a pure-vector Form XObject onto a PDF page.
  Overlay {
    /// Existing `.pdf` document path.
    base_pdf: PathBuf,
    /// CodeCard `.codecard.yaml` / `.codecard.json` file.
    card: PathBuf,
    /// 1-based target page number (default `1`).
    #[arg(long, default_value_t = 1)]
    page: u32,
    /// Left offset in PDF points (`1 pt = 1/72 in`).
    #[arg(long)]
    x: f32,
    /// Vertical offset in PDF points (from top edge by default; see `--origin`).
    #[arg(long)]
    y: f32,
    /// Target whitespace box width in PDF points.
    #[arg(long)]
    width: f32,
    /// Optional target whitespace box height in PDF points (defaults to card aspect ratio).
    #[arg(long)]
    height: Option<f32>,
    /// Coordinate origin (`top-left` or `bottom-left`).
    #[arg(long, value_enum, default_value_t = PdfOriginArg::TopLeft)]
    origin: PdfOriginArg,
    /// 0-based step index when overlaying a `sequence` card.
    #[arg(long, default_value_t = 0)]
    step: usize,
    /// Output `.pdf` file path.
    #[arg(short, long)]
    output: PathBuf,
    /// Emit machine-readable JSON placement summary.
    #[arg(long)]
    json: bool,
  },
}

#[derive(Debug, Subcommand)]
enum FontsCommand {
  /// Lists active font policy, loaded fonts, and discovered local monospace fonts.
  List {
    /// Emit machine-readable JSON instead of a human-readable list.
    #[arg(long)]
    json: bool,
  },
  /// Saves your default code font family (e.g. `codecard fonts set Monaco`) in `~/.config/codecard/config.yaml`.
  Set {
    /// Monospace font family name (e.g. `Monaco`, `Monaco Nerd Font`, `Menlo`, `Fira Code`).
    family: String,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    json: bool,
  },
  /// Clears your custom default code font back to bundled `JetBrains Mono`.
  Unset {
    /// Emit machine-readable JSON output.
    #[arg(long)]
    json: bool,
  },
}

#[derive(Debug, Subcommand)]
enum ThemesCommand {
  /// Lists all 20 built-in WCAG-AA themes (grouped dark/light) and 10 gradient backdrops.
  List {
    /// Show only dark themes.
    #[arg(long, conflicts_with = "light")]
    dark: bool,
    /// Show only light/print themes.
    #[arg(long, conflicts_with = "dark")]
    light: bool,
    /// Emit machine-readable JSON instead of a human-readable table.
    #[arg(long)]
    json: bool,
  },
  /// Saves your default theme preset (e.g. `codecard themes set dracula`) in `~/.config/codecard/config.yaml`.
  Set {
    /// Built-in theme preset ID (e.g. `tokyo-night`, `dracula`, `nord`, `catppuccin-latte`).
    preset: String,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    json: bool,
  },
  /// Clears your custom default theme back to built-in `tokyo-night`.
  Unset {
    /// Emit machine-readable JSON output.
    #[arg(long)]
    json: bool,
  },
}

/// Resolved 5-level theme policy shared across CLI commands and MCP:
/// `--theme` > IR `theme.preset` > `CODECARD_THEME` > user config > `tokyo-night`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ThemePolicy {
  pub cli: Option<ThemePreset>,
  pub env: Option<ThemePreset>,
  pub config: Option<ThemePreset>,
}

impl ThemePolicy {
  pub(crate) fn resolve(cli_theme: Option<&str>) -> Result<Self, String> {
    let cli = match cli_theme.map(str::trim).filter(|s| !s.is_empty()) {
      Some(raw) => Some(parse_theme_preset(raw).ok_or_else(|| {
        format!(
          "unknown theme preset '{raw}'; run `codecard themes list` to see all {} built-in themes",
          ThemePreset::ALL.len()
        )
      })?),
      None => None,
    };
    let env = if cfg!(test) && std::env::var_os("CODECARD_THEME").is_none() {
      None
    } else {
      UserConfig::env_theme()?
    };
    let cfg = load_effective_user_config()?;
    Ok(Self {
      cli,
      env,
      config: cfg.theme,
    })
  }

  pub(crate) fn apply(self, doc: &mut Document, raw_source: &str) {
    apply_theme_policy(doc, raw_source, self.cli, self.env, self.config);
  }

  pub(crate) fn default_for_generator(self) -> Option<ThemePreset> {
    self.cli.or(self.env).or(self.config)
  }

  pub(crate) fn active_default(self) -> (&'static str, ThemePreset) {
    if let Some(t) = self.cli {
      ("cli-override", t)
    } else if let Some(t) = self.env {
      ("env-CODECARD_THEME", t)
    } else if let Some(t) = self.config {
      ("user-config", t)
    } else {
      ("built-in", ThemePreset::default())
    }
  }
}

fn load_effective_user_config() -> Result<UserConfig, String> {
  if cfg!(test) && std::env::var_os("CODECARD_CONFIG").is_none() {
    return Ok(UserConfig::default());
  }
  UserConfig::load_default()
}

fn build_text_engine(
  font_override: Option<&str>,
  font_dirs: &[PathBuf],
  font_files: &[PathBuf],
  no_system_fonts: bool,
) -> Result<TextEngine, String> {
  let user_cfg = load_effective_user_config()?;
  let mut bundle = FontBundle::default_bundle();

  for dir in &user_cfg.font_dirs {
    if dir.is_dir() {
      bundle
        .load_dir(dir)
        .map_err(|e| format!("failed to load config font dir '{}': {e}", dir.display()))?;
    }
  }
  for dir in UserConfig::env_font_dirs() {
    if dir.is_dir() {
      bundle
        .load_dir(&dir)
        .map_err(|e| format!("failed to load CODECARD_FONT_DIR '{}': {e}", dir.display()))?;
    }
  }
  for dir in font_dirs {
    bundle
      .load_dir(dir)
      .map_err(|e| format!("failed to load fonts from '{}': {e}", dir.display()))?;
  }

  for file in &user_cfg.font_files {
    if file.is_file() {
      bundle
        .load_file(file)
        .map_err(|e| format!("failed to load config font file '{}': {e}", file.display()))?;
    }
  }
  for file in font_files {
    bundle
      .load_file(file)
      .map_err(|e| format!("failed to load font file '{}': {e}", file.display()))?;
  }

  let policy = if let Some(forced) = font_override.map(str::trim).filter(|s| !s.is_empty()) {
    CodeFontPolicy::ForceOverride(forced.to_owned())
  } else if let Some(env_font) = UserConfig::env_font_family() {
    CodeFontPolicy::FallbackDefault(env_font)
  } else if let Some(cfg_font) = user_cfg
    .font_family
    .as_deref()
    .map(str::trim)
    .filter(|s| !s.is_empty())
  {
    CodeFontPolicy::FallbackDefault(cfg_font.to_owned())
  } else {
    CodeFontPolicy::DocumentOrBundled
  };

  let allow_system = !no_system_fonts && user_cfg.system_fonts;
  let mut engine = TextEngine::new(bundle)
    .with_system_font_lookup(allow_system)
    .with_code_font_policy(policy);

  if let Some(req) = engine.requested_code_family(None).map(str::to_owned) {
    engine.ensure_family_loaded(&req);
  }

  Ok(engine)
}

fn run_fonts(
  action: Option<FontsCommand>,
  font_override: Option<&str>,
  font_dirs: &[PathBuf],
  font_files: &[PathBuf],
  no_system_fonts: bool,
) -> Result<Option<String>, String> {
  match action.unwrap_or(FontsCommand::List { json: false }) {
    FontsCommand::List { json: as_json } => {
      let engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      let user_cfg = load_effective_user_config()?;
      let config_path = UserConfig::default_path().map(|p| p.display().to_string());
      let loaded = engine.loaded_families();
      let system_mono = if no_system_fonts {
        Vec::new()
      } else {
        discover_system_monospace_fonts()
      };
      let (policy_kind, active_default) = match engine.code_font_policy() {
        CodeFontPolicy::ForceOverride(f) => ("cli-override", f.as_str()),
        CodeFontPolicy::FallbackDefault(f) => ("user-default", f.as_str()),
        CodeFontPolicy::DocumentOrBundled => ("bundled", DEFAULT_CODE_FONT_FAMILY),
      };
      let active_available = engine.has_family(active_default);

      if as_json {
        let out = serde_json::to_string_pretty(&json!({
          "ok": true,
          "policy": policy_kind,
          "active_default": active_default,
          "active_available": active_available,
          "config_path": config_path,
          "config_font_family": user_cfg.font_family,
          "loaded": loaded,
          "system_monospace": system_mono,
        }))
        .map_err(|e| e.to_string())?;
        return Ok(Some(out));
      }

      let mut lines = Vec::new();
      lines.push(format!(
        "Active code font default: {} ({}, {})",
        active_default,
        policy_kind,
        if active_available {
          "available"
        } else {
          "NOT FOUND - falls back to JetBrains Mono"
        }
      ));
      if let Some(ref cfg_path) = config_path {
        lines.push(format!("User config: {cfg_path}"));
      }
      lines.push(String::new());
      lines.push("Loaded fonts (bundled + custom):".to_owned());
      for f in &loaded {
        let tag = if f.bundled { "bundled" } else { "custom" };
        let mono = if f.monospaced { " [mono]" } else { "" };
        lines.push(format!("  - {} ({tag}){mono}", f.family));
      }
      if !system_mono.is_empty() {
        lines.push(String::new());
        lines.push(format!(
          "Discovered local monospace fonts ({}):",
          system_mono.len()
        ));
        for f in &system_mono {
          let path_note = f
            .path
            .as_deref()
            .map_or_else(String::new, |p| format!("  ({p})"));
          lines.push(format!("  - {}{path_note}", f.family));
        }
      }
      lines.push(String::new());
      lines.push(
        "Tip: run `codecard fonts set Monaco` to make Monaco your default code font.".to_owned(),
      );
      Ok(Some(lines.join("\n")))
    }
    FontsCommand::Set {
      family,
      json: as_json,
    } => {
      let trimmed = family.trim();
      if trimmed.is_empty() {
        return Err("font family name cannot be empty".to_owned());
      }
      let mut cfg = load_effective_user_config()?;
      cfg.font_family = Some(trimmed.to_owned());
      for dir in font_dirs {
        if !cfg.font_dirs.contains(dir) {
          cfg.font_dirs.push(dir.clone());
        }
      }
      for file in font_files {
        if !cfg.font_files.contains(file) {
          cfg.font_files.push(file.clone());
        }
      }
      if no_system_fonts {
        cfg.system_fonts = false;
      }

      // Probe availability immediately so the user gets instant confirmation.
      let mut bundle = FontBundle::default_bundle();
      for dir in &cfg.font_dirs {
        if dir.is_dir() {
          let _ = bundle.load_dir(dir);
        }
      }
      for file in &cfg.font_files {
        if file.is_file() {
          let _ = bundle.load_file(file);
        }
      }
      let mut probe = TextEngine::new(bundle).with_system_font_lookup(cfg.system_fonts);
      let available = probe.ensure_family_loaded(trimmed);
      let resolved = probe
        .canonical_family_name(trimmed)
        .unwrap_or_else(|| trimmed.to_owned());
      cfg.font_family = Some(resolved.clone());

      let saved_path = cfg.save_default()?;
      if as_json {
        let out = serde_json::to_string_pretty(&json!({
          "ok": true,
          "font_family": resolved,
          "available": available,
          "config_path": saved_path.display().to_string(),
        }))
        .map_err(|e| e.to_string())?;
        Ok(Some(out))
      } else if available {
        Ok(Some(format!(
          "default code font set to '{}' (verified available) -> {}",
          resolved,
          saved_path.display()
        )))
      } else {
        Ok(Some(format!(
          "default code font saved as '{}' -> {}\nwarning: '{}' was not found in bundled/system fonts yet; pass `--font-file <path.ttf>` or `--font-dir <dir>` when setting it.",
          resolved,
          saved_path.display(),
          resolved
        )))
      }
    }
    FontsCommand::Unset { json: as_json } => {
      let mut cfg = load_effective_user_config()?;
      cfg.font_family = None;
      let saved_path = cfg.save_default()?;
      if as_json {
        let out = serde_json::to_string_pretty(&json!({
          "ok": true,
          "font_family": null,
          "fallback": DEFAULT_CODE_FONT_FAMILY,
          "config_path": saved_path.display().to_string(),
        }))
        .map_err(|e| e.to_string())?;
        Ok(Some(out))
      } else {
        Ok(Some(format!(
          "cleared default code font (restored '{}') -> {}",
          DEFAULT_CODE_FONT_FAMILY,
          saved_path.display()
        )))
      }
    }
  }
}

fn run_themes(
  action: Option<ThemesCommand>,
  theme_override: Option<&str>,
) -> Result<Option<String>, String> {
  match action.unwrap_or(ThemesCommand::List {
    dark: false,
    light: false,
    json: false,
  }) {
    ThemesCommand::List {
      dark,
      light,
      json: as_json,
    } => {
      let policy = ThemePolicy::resolve(theme_override)?;
      let user_cfg = load_effective_user_config()?;
      let config_path = UserConfig::default_path().map(|p| p.display().to_string());
      let (source, active) = policy.active_default();

      let themes: Vec<_> = builtin_themes()
        .into_iter()
        .filter(|t| {
          if dark {
            t.category == ThemeCategory::Dark
          } else if light {
            t.category == ThemeCategory::Light
          } else {
            true
          }
        })
        .collect();
      let backdrops = builtin_backdrops();

      if as_json {
        let theme_rows: Vec<_> = themes
          .iter()
          .map(|t| {
            json!({
              "id": t.id,
              "label": t.label,
              "category": t.category,
              "description": t.description,
              "default": t.preset == active,
              "swatch": {
                "background": t.swatch.background.to_hex(),
                "foreground": t.swatch.foreground.to_hex(),
                "accent": t.swatch.accent.to_hex(),
                "keyword": t.swatch.keyword.to_hex(),
                "string": t.swatch.string.to_hex(),
              }
            })
          })
          .collect();
        let backdrop_rows: Vec<_> = backdrops
          .iter()
          .map(|b| {
            json!({
              "id": b.id,
              "label": b.label,
              "css_gradient": b.css_gradient,
              "start_color": b.start_color.to_hex(),
              "end_color": b.end_color.to_hex(),
            })
          })
          .collect();
        let out = serde_json::to_string_pretty(&json!({
          "ok": true,
          "active_default": active.id(),
          "source": source,
          "config_path": config_path,
          "config_theme": user_cfg.theme.map(ThemePreset::id),
          "theme_count": themes.len(),
          "themes": theme_rows,
          "backdrop_count": backdrops.len(),
          "backdrops": backdrop_rows,
        }))
        .map_err(|e| e.to_string())?;
        return Ok(Some(out));
      }

      let mut lines = Vec::new();
      lines.push(format!(
        "Active default theme: {} ({}) [source: {source}]",
        active.id(),
        active.label()
      ));
      if let Some(ref cfg_path) = config_path {
        lines.push(format!("User config: {cfg_path}"));
      }

      for (heading, cat) in [
        ("Dark themes", ThemeCategory::Dark),
        ("Light themes", ThemeCategory::Light),
      ] {
        let group: Vec<_> = themes.iter().filter(|t| t.category == cat).collect();
        if group.is_empty() {
          continue;
        }
        lines.push(String::new());
        lines.push(format!("{heading} ({}):", group.len()));
        for t in group {
          let marker = if t.preset == active { "*" } else { " " };
          lines.push(format!(
            " {marker} {:<18} {:<18} bg={} accent={}  {}",
            t.id,
            t.label,
            t.swatch.background.to_hex(),
            t.swatch.accent.to_hex(),
            t.description
          ));
        }
      }

      lines.push(String::new());
      lines.push(format!(
        "Gradient backdrops ({}): {}",
        backdrops.len(),
        backdrops
          .iter()
          .map(|b| b.id)
          .collect::<Vec<_>>()
          .join(", ")
      ));
      lines.push(String::new());
      lines.push(
        "Tip: run `codecard themes set dracula` to persist your default theme (precedence: --theme > IR theme.preset > CODECARD_THEME > config > tokyo-night)."
          .to_owned(),
      );
      Ok(Some(lines.join("\n")))
    }
    ThemesCommand::Set {
      preset,
      json: as_json,
    } => {
      let parsed = parse_theme_preset(&preset).ok_or_else(|| {
        format!(
          "unknown theme preset '{preset}'; run `codecard themes list` to see all {} built-in themes",
          ThemePreset::ALL.len()
        )
      })?;
      let mut cfg = load_effective_user_config()?;
      cfg.theme = Some(parsed);
      let saved_path = cfg.save_default()?;
      if as_json {
        let out = serde_json::to_string_pretty(&json!({
          "ok": true,
          "theme": parsed.id(),
          "label": parsed.label(),
          "config_path": saved_path.display().to_string(),
        }))
        .map_err(|e| e.to_string())?;
        Ok(Some(out))
      } else {
        Ok(Some(format!(
          "default theme set to '{}' ({}) -> {}",
          parsed.id(),
          parsed.label(),
          saved_path.display()
        )))
      }
    }
    ThemesCommand::Unset { json: as_json } => {
      let mut cfg = load_effective_user_config()?;
      cfg.theme = None;
      let saved_path = cfg.save_default()?;
      if as_json {
        let out = serde_json::to_string_pretty(&json!({
          "ok": true,
          "theme": null,
          "fallback": ThemePreset::default().id(),
          "config_path": saved_path.display().to_string(),
        }))
        .map_err(|e| e.to_string())?;
        Ok(Some(out))
      } else {
        Ok(Some(format!(
          "cleared default theme (restored '{}') -> {}",
          ThemePreset::default().id(),
          saved_path.display()
        )))
      }
    }
  }
}

pub(crate) fn read_input(path: &Path) -> Result<String, String> {
  if path == Path::new("-") {
    let mut buf = String::new();
    io::stdin()
      .read_to_string(&mut buf)
      .map_err(|e| format!("failed to read stdin: {e}"))?;
    Ok(buf)
  } else {
    fs::read_to_string(path).map_err(|e| format!("failed to read '{}': {e}", path.display()))
  }
}

fn run(cli: Cli) -> Result<Option<String>, String> {
  let theme_override = cli.theme.as_deref();
  let font_override = cli.font.as_deref();
  let font_dirs = &cli.font_dirs;
  let font_files = &cli.font_files;
  let no_system_fonts = cli.no_system_fonts;
  match cli.command {
    Command::Info { json: as_json } => {
      if as_json {
        let out = serde_json::to_string_pretty(&codecard_core::engine_capabilities())
          .map_err(|err| format!("failed to serialize info JSON: {err}"))?;
        Ok(Some(out))
      } else {
        Ok(Some(codecard_core::engine_banner()))
      }
    }
    Command::Fonts { action } => run_fonts(
      action,
      font_override,
      font_dirs,
      font_files,
      no_system_fonts,
    ),
    Command::Themes { action } => run_themes(action, theme_override),
    Command::Init {
      kind,
      slug,
      preset,
      format,
      output,
    } => {
      let policy = ThemePolicy::resolve(theme_override)?;
      let preset_val = match preset.as_deref() {
        Some(raw) => {
          Some(parse_canvas_preset(raw).ok_or_else(|| format!("unknown canvas preset '{raw}'"))?)
        }
        None => None,
      };
      let content = starter_content(
        kind.into(),
        &slug,
        preset_val,
        policy.default_for_generator(),
        font_override,
        format.into(),
      )?;
      if let Some(out_path) = output {
        write_file_creating_parents(&out_path, content.as_bytes())?;
        Ok(Some(format!("wrote {}", out_path.display())))
      } else {
        Ok(Some(content))
      }
    }
    Command::FromFile(args) => {
      let policy = ThemePolicy::resolve(theme_override)?;
      run_from_file(args, font_override, policy.default_for_generator())
    }
    Command::Trace { action } => {
      let policy = ThemePolicy::resolve(theme_override)?;
      run_trace(action, font_override, policy.default_for_generator())
    }
    Command::Validate(args) => {
      let policy = ThemePolicy::resolve(theme_override)?;
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      validate::run_validate(args, policy, &mut engine)
    }
    Command::Render {
      input,
      format,
      out,
      scale,
      preset,
      step,
      all_steps,
      embed,
      strict,
      json: as_json,
    } => {
      let policy = ThemePolicy::resolve(theme_override)?;
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      let summary = render_once(
        &input,
        &format,
        &out,
        scale,
        policy,
        preset.as_deref(),
        step,
        all_steps,
        embed,
        strict,
        &mut engine,
      )?;
      if as_json {
        Ok(Some(
          serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?,
        ))
      } else {
        let files = summary["written_files"]
          .as_array()
          .map(|a| {
            a.iter()
              .filter_map(serde_json::Value::as_str)
              .collect::<Vec<_>>()
              .join(", ")
          })
          .unwrap_or_default();
        Ok(Some(format!(
          "rendered ({:.1} ms): {files}",
          summary["elapsed_ms"].as_f64().unwrap_or(0.0)
        )))
      }
    }
    Command::Pptx { action } => {
      let policy = ThemePolicy::resolve(theme_override)?;
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      run_pptx(action, policy, &mut engine)
    }
    Command::Pdf { action } => {
      let policy = ThemePolicy::resolve(theme_override)?;
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      run_pdf(action, policy, &mut engine)
    }
    Command::Video { action } => {
      let policy = ThemePolicy::resolve(theme_override)?;
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      run_video(action, policy, &mut engine)
    }
    Command::Md(args) => {
      let policy = ThemePolicy::resolve(theme_override)?;
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      run_md(args, policy, &mut engine)
    }
    Command::Fmt {
      input,
      to,
      write,
      check,
      prune_overrides,
      upgrade_ir,
    } => {
      let raw = read_input(&input)?;
      let mut doc = Document::parse_with_diagnostics(&raw).map_err(|r| format_report_human(&r))?;
      if prune_overrides {
        let _ = doc.prune_orphan_overrides();
      }
      if upgrade_ir {
        doc.version = codecard_core::IR_VERSION.to_string();
      }
      let target_fmt = to
        .map(IrFormat::from)
        .unwrap_or_else(|| detect_ir_format(&raw));
      let formatted = match target_fmt {
        IrFormat::Json => doc.to_json_pretty().map_err(|e| e.to_string())?,
        IrFormat::Yaml => doc.to_yaml().map_err(|e| e.to_string())?,
      };
      if check {
        if raw.trim() == formatted.trim() {
          return Ok(Some(format!("{}: formatted cleanly", input.display())));
        }
        return Err(format!(
          "{}: formatting differs; run `codecard fmt --write {}`",
          input.display(),
          input.display()
        ));
      }
      if write {
        if input == Path::new("-") {
          return Err("cannot use `--write` with stdin `-`".to_string());
        }
        fs::write(&input, &formatted)
          .map_err(|e| format!("failed to write '{}': {e}", input.display()))?;
        Ok(Some(format!("formatted {}", input.display())))
      } else {
        Ok(Some(formatted))
      }
    }
    Command::Watch {
      input,
      format,
      out,
      scale,
    } => {
      let policy = ThemePolicy::resolve(theme_override)?;
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      watch_and_render(&input, &format, &out, scale, policy, &mut engine)?;
      Ok(None)
    }
    Command::Schema { output } => {
      let schema = Document::json_schema_pretty().map_err(|e| e.to_string())?;
      if let Some(out_path) = output {
        write_file_creating_parents(&out_path, schema.as_bytes())?;
        Ok(Some(format!("wrote schema to {}", out_path.display())))
      } else {
        Ok(Some(schema))
      }
    }
    Command::Completions { shell } => {
      let mut cmd = Cli::command();
      let mut buf = Vec::new();
      clap_complete::generate(shell, &mut cmd, "codecard", &mut buf);
      let script = String::from_utf8(buf).map_err(|e| e.to_string())?;
      Ok(Some(script))
    }
    Command::Mcp => {
      let engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      let stdin = io::stdin();
      let stdout = io::stdout();
      mcp::serve_stdio(stdin.lock(), stdout.lock(), engine)?;
      Ok(None)
    }
  }
}

#[allow(clippy::too_many_arguments)]
fn watch_and_render(
  input: &Path,
  format: &str,
  out: &Path,
  scale: f32,
  policy: ThemePolicy,
  engine: &mut TextEngine,
) -> Result<(), String> {
  match render_once(
    input, format, out, scale, policy, None, 0, false, false, false, engine,
  ) {
    Ok(val) => println!(
      "[watch] rendered {} ({:.1} ms)",
      input.display(),
      val["elapsed_ms"].as_f64().unwrap_or(0.0)
    ),
    Err(err) => eprintln!("[watch] error: {err}"),
  }

  let (watcher, rx) = start_file_change_receiver(input)?;
  let _keep_watcher_alive = watcher;
  println!(
    "[watch] listening for event-driven updates on {} (0 polling)",
    input.display()
  );

  let debounce = Duration::from_millis(120);
  while rx.recv().is_ok() {
    // Coalesce burst editor write + atomic rename events within 120ms.
    while rx.recv_timeout(debounce).is_ok() {}
    match render_once(
      input, format, out, scale, policy, None, 0, false, false, false, engine,
    ) {
      Ok(val) => println!(
        "[watch] re-rendered {} ({:.1} ms)",
        input.display(),
        val["elapsed_ms"].as_f64().unwrap_or(0.0)
      ),
      Err(err) => eprintln!("[watch] error: {err}"),
    }
  }
  Ok(())
}

/// Starts a zero-polling `notify` watcher on `target`'s parent directory so both direct
/// writes and atomic editor temp-file renames emit a single notification on the channel.
fn start_file_change_receiver(
  target: &Path,
) -> Result<(RecommendedWatcher, mpsc::Receiver<()>), String> {
  let abs_target = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
  let watch_dir = abs_target
    .parent()
    .filter(|p| !p.as_os_str().is_empty())
    .unwrap_or_else(|| Path::new("."))
    .to_path_buf();
  let target_name = abs_target.file_name().map(std::ffi::OsStr::to_os_string);

  let (tx, rx) = mpsc::channel();
  let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
    let Ok(ev) = res else {
      return;
    };
    let matches_target = ev.paths.iter().any(|p| {
      p == &abs_target || (target_name.is_some() && p.file_name() == target_name.as_deref())
    });
    if matches_target {
      let _ = tx.send(());
    }
  })
  .map_err(|e| format!("failed to initialize file watcher: {e}"))?;

  watcher
    .watch(&watch_dir, RecursiveMode::NonRecursive)
    .map_err(|e| format!("failed to watch '{}': {e}", watch_dir.display()))?;

  Ok((watcher, rx))
}

#[allow(clippy::too_many_arguments)]
fn render_once(
  input: &Path,
  format_csv: &str,
  out: &Path,
  scale: f32,
  theme_policy: ThemePolicy,
  preset_override: Option<&str>,
  step: usize,
  all_steps: bool,
  embed_html: bool,
  strict: bool,
  engine: &mut TextEngine,
) -> Result<serde_json::Value, String> {
  let started = Instant::now();
  let raw = read_input(input)?;
  let mut doc = Document::parse_with_diagnostics(&raw).map_err(|r| format_report_human(&r))?;

  theme_policy.apply(&mut doc, &raw);
  if let Some(p) = preset_override {
    doc.canvas.preset =
      parse_canvas_preset(p).ok_or_else(|| format!("unknown canvas preset '{p}'"))?;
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

  let formats: Vec<String> = format_csv
    .split(',')
    .map(|s| s.trim().to_ascii_lowercase())
    .filter(|s| !s.is_empty())
    .collect();
  if formats.is_empty() {
    return Err(
      "`--format` must specify at least one of svg, png, pdf, pptx, html-player".to_string(),
    );
  }

  let single_format = formats.len() == 1 && !all_steps;
  let single_document_format = formats.len() == 1;
  let is_sequence = matches!(doc.card, Card::Sequence(_));
  let step_indices: Vec<usize> = if all_steps && let Card::Sequence(ref seq) = doc.card {
    (0..seq.steps.len()).collect()
  } else {
    vec![step]
  };

  // For `sequence` cards with `--all-steps`, build one unified storyboard so every
  // exported SVG/PNG shares locked font size, canvas dimensions, gutter, and card top.
  let web_storyboard = if all_steps && is_sequence && formats.iter().any(|f| f == "svg") {
    Some(build_storyboard(&doc, engine, TextRenderMode::BrowserClean).map_err(|e| e.to_string())?)
  } else {
    None
  };
  let raster_storyboard = if all_steps && is_sequence && formats.iter().any(|f| f == "png") {
    Some(build_storyboard(&doc, engine, TextRenderMode::UsvgExact).map_err(|e| e.to_string())?)
  } else {
    None
  };

  let mut written_files = Vec::new();
  for fmt in &formats {
    match fmt.as_str() {
      "svg" => {
        for &s_idx in &step_indices {
          let svg = if let Some(ref sb) = web_storyboard {
            sb.render_step_svg(s_idx, TextRenderMode::BrowserClean, SvgTarget::Web)
              .map_err(|e| e.to_string())?
          } else {
            render_document_step_svg(&doc, s_idx, engine, SvgTarget::Web)
              .map_err(|e| e.to_string())?
          };
          let path =
            resolve_cli_out_path(out, &doc.meta.slug, "svg", single_format, all_steps, s_idx);
          write_file_creating_parents(&path, svg.as_bytes())?;
          written_files.push(path.display().to_string());
        }
      }
      "png" => {
        for &s_idx in &step_indices {
          let png = if let Some(ref sb) = raster_storyboard {
            sb.render_step_png(s_idx, engine.usvg_fontdb(), scale)
              .map_err(|e| e.to_string())?
          } else {
            render_document_step_png(&doc, s_idx, engine, scale).map_err(|e| e.to_string())?
          };
          let path =
            resolve_cli_out_path(out, &doc.meta.slug, "png", single_format, all_steps, s_idx);
          write_file_creating_parents(&path, &png)?;
          written_files.push(path.display().to_string());
        }
      }
      "pdf" => {
        let pdf = if all_steps && is_sequence {
          render_document_all_steps_pdf(&doc, engine).map_err(|e| e.to_string())?
        } else {
          render_document_step_pdf(&doc, step, engine).map_err(|e| e.to_string())?
        };
        let path =
          resolve_cli_out_path(out, &doc.meta.slug, "pdf", single_document_format, false, 0);
        write_file_creating_parents(&path, &pdf)?;
        written_files.push(path.display().to_string());
      }
      "pptx" => {
        let pptx = export_document_pptx(&doc, engine, scale.max(2.0)).map_err(|e| e.to_string())?;
        let path = resolve_cli_out_path(
          out,
          &doc.meta.slug,
          "pptx",
          single_document_format,
          false,
          0,
        );
        write_file_creating_parents(&path, &pptx)?;
        written_files.push(path.display().to_string());
      }
      "html-player" | "html" => {
        let opts = HtmlPlayerOptions {
          embed: embed_html,
          initial_step: step,
          autoplay: false,
        };
        let html = export_document_html_player(&doc, engine, &opts).map_err(|e| e.to_string())?;
        let path = resolve_cli_out_path(
          out,
          &doc.meta.slug,
          "html",
          single_document_format,
          false,
          0,
        );
        write_file_creating_parents(&path, html.as_bytes())?;
        written_files.push(path.display().to_string());
      }
      other => {
        return Err(format!(
          "unsupported format '{other}'; expected svg|png|pdf|pptx|html-player"
        ));
      }
    }
  }

  let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
  Ok(json!({
    "ok": true,
    "slug": doc.meta.slug,
    "formats": formats,
    "written_files": written_files,
    "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
    "report": report
  }))
}

fn resolve_cli_out_path(
  out: &Path,
  slug: &str,
  ext: &str,
  single_format: bool,
  all_steps: bool,
  step_idx: usize,
) -> PathBuf {
  if single_format
    && out
      .extension()
      .and_then(|e| e.to_str())
      .is_some_and(|e| e.eq_ignore_ascii_case(ext))
  {
    return out.to_path_buf();
  }
  let name = if all_steps {
    format!("{slug}-step-{:02}.{ext}", step_idx + 1)
  } else {
    format!("{slug}.{ext}")
  };
  out.join(name)
}

fn run_pptx(
  action: PptxCommand,
  theme_policy: ThemePolicy,
  engine: &mut TextEngine,
) -> Result<Option<String>, String> {
  match action {
    PptxCommand::Export {
      inputs,
      output,
      scale,
      json: as_json,
    } => {
      let mut slides = Vec::new();
      for path in &inputs {
        let raw = read_input(path)?;
        let mut doc =
          Document::parse_with_diagnostics(&raw).map_err(|r| format_report_human(&r))?;
        theme_policy.apply(&mut doc, &raw);
        let doc_slides = render_document_slides(&doc, engine, scale).map_err(|e| e.to_string())?;
        slides.extend(doc_slides);
      }
      let pptx_bytes = export_pptx_slides(&slides).map_err(|e| e.to_string())?;
      write_file_creating_parents(&output, &pptx_bytes)?;
      if as_json {
        Ok(Some(
          serde_json::to_string_pretty(&json!({
            "ok": true,
            "output": output.display().to_string(),
            "slide_count": slides.len(),
            "bytes": pptx_bytes.len()
          }))
          .map_err(|e| e.to_string())?,
        ))
      } else {
        Ok(Some(format!(
          "exported {} slide(s) to {} ({} bytes)",
          slides.len(),
          output.display(),
          pptx_bytes.len()
        )))
      }
    }
    PptxCommand::Scan {
      template,
      json: as_json,
    } => {
      let bytes =
        fs::read(&template).map_err(|e| format!("failed to read '{}': {e}", template.display()))?;
      let slots = scan_pptx_placeholders(&bytes).map_err(|e| e.to_string())?;
      if as_json {
        Ok(Some(
          serde_json::to_string_pretty(&json!({
            "ok": true,
            "template": template.display().to_string(),
            "placeholder_count": slots.len(),
            "placeholders": slots
          }))
          .map_err(|e| e.to_string())?,
        ))
      } else if slots.is_empty() {
        Ok(Some(format!(
          "no codecard placeholders found in {}",
          template.display()
        )))
      } else {
        let mut lines = vec![format!(
          "found {} placeholder(s) in {}:",
          slots.len(),
          template.display()
        )];
        for s in slots {
          lines.push(format!(
            "  slide {} · {}:{} ({:?}) · {}x{} px @300dpi",
            s.slide_index,
            s.namespace.as_str(),
            s.slug,
            s.match_kind,
            s.target_width_300dpi,
            s.target_height_300dpi
          ));
        }
        Ok(Some(lines.join("\n")))
      }
    }
    PptxCommand::Inject {
      template,
      cards,
      specdraw,
      specdraw_theme,
      assets,
      output,
      scale,
      json: as_json,
    } => {
      if cards.is_empty() && specdraw.is_empty() && assets.is_empty() {
        return Err(
          "provide at least one `.codecard` file, `--specdraw <file>`, or `--asset <slug>=<png>`"
            .to_string(),
        );
      }
      let tpl_bytes =
        fs::read(&template).map_err(|e| format!("failed to read '{}': {e}", template.display()))?;
      let (payloads, specdraw_version) = load_pptx_inject_payloads(
        &cards,
        &specdraw,
        &specdraw_theme,
        &assets,
        scale,
        theme_policy,
        engine,
      )?;
      let res = inject_pptx_placeholders(&tpl_bytes, &payloads).map_err(|e| e.to_string())?;
      write_file_creating_parents(&output, &res.pptx_bytes)?;
      if as_json {
        Ok(Some(
          serde_json::to_string_pretty(&json!({
            "ok": true,
            "output": output.display().to_string(),
            "specdraw": specdraw_version,
            "injected": res.injected,
            "unmatched_placeholders": res.unmatched_placeholders,
            "unused_cards": res.unused_cards
          }))
          .map_err(|e| e.to_string())?,
        ))
      } else {
        Ok(Some(format!(
          "injected {} slot(s) into {} (unmatched placeholders: {}, unused inputs: {})",
          res.injected.len(),
          output.display(),
          res.unmatched_placeholders.len(),
          res.unused_cards.len()
        )))
      }
    }
  }
}

/// Shared loader for `codecard pptx inject` and MCP `codecard_pptx` (`action: "inject"`).
///
/// Renders `.codecard` files via `codecard-core`, optional `--specdraw` diagrams via local
/// `specdraw` CLI, and loads pre-rendered `--asset` PNGs into one unified payload map.
pub(crate) fn load_pptx_inject_payloads(
  cards: &[PathBuf],
  specdraw_specs: &[String],
  specdraw_theme: &str,
  asset_specs: &[String],
  scale: f32,
  theme_policy: ThemePolicy,
  engine: &mut TextEngine,
) -> Result<(BTreeMap<String, PptxImagePayload>, Option<String>), String> {
  let mut payloads: BTreeMap<String, PptxImagePayload> = BTreeMap::new();
  let mut specdraw_version: Option<String> = None;

  for path in cards {
    if specdraw_bridge::is_specdraw_ir_path(path) {
      let slug = specdraw_bridge::infer_specdraw_slug(path);
      let (png_bytes, ver) =
        specdraw_bridge::render_specdraw_to_png_bytes(path, specdraw_theme, scale)?;
      specdraw_version = Some(ver);
      let payload = PptxImagePayload::from_png_bytes(png_bytes, format!("SpecDraw {slug}"))
        .map_err(|e| e.to_string())?;
      payloads.insert(format!("diagram:{slug}"), payload);
      continue;
    }
    let raw = read_input(path)?;
    let mut doc = Document::parse_with_diagnostics(&raw).map_err(|r| format_report_human(&r))?;
    theme_policy.apply(&mut doc, &raw);
    let payload =
      render_document_step_payload(&doc, 0, engine, scale).map_err(|e| e.to_string())?;
    payloads.insert(format!("code:{}", doc.meta.slug), payload);
  }

  for spec in specdraw_specs {
    let (slug, path) =
      specdraw_bridge::parse_slug_path_spec(spec, specdraw_bridge::infer_specdraw_slug);
    let (png_bytes, ver) =
      specdraw_bridge::render_specdraw_to_png_bytes(&path, specdraw_theme, scale)?;
    specdraw_version = Some(ver);
    let payload = PptxImagePayload::from_png_bytes(png_bytes, format!("SpecDraw {slug}"))
      .map_err(|e| e.to_string())?;
    payloads.insert(format!("diagram:{slug}"), payload);
  }

  for spec in asset_specs {
    let (slug, path) =
      specdraw_bridge::parse_slug_path_spec(spec, specdraw_bridge::infer_asset_slug);
    let png_bytes =
      fs::read(&path).map_err(|e| format!("failed to read PNG asset '{}': {e}", path.display()))?;
    let payload = PptxImagePayload::from_png_bytes(png_bytes, format!("Asset {slug}"))
      .map_err(|e| e.to_string())?;
    // Bare slug allows `--asset` to satisfy either `{{asset:<slug>}}` or `{{diagram:<slug>}}`
    // fallback slots when `specdraw` CLI is absent.
    payloads.insert(slug, payload);
  }

  Ok((payloads, specdraw_version))
}

fn run_pdf(
  action: PdfCommand,
  theme_policy: ThemePolicy,
  engine: &mut TextEngine,
) -> Result<Option<String>, String> {
  match action {
    PdfCommand::Info {
      input,
      json: as_json,
    } => {
      let bytes =
        fs::read(&input).map_err(|e| format!("failed to read '{}': {e}", input.display()))?;
      let pages = inspect_pdf_pages(&bytes).map_err(|e| e.to_string())?;
      if as_json {
        Ok(Some(
          serde_json::to_string_pretty(&json!({
            "ok": true,
            "input": input.display().to_string(),
            "page_count": pages.len(),
            "pages": pages,
          }))
          .map_err(|e| e.to_string())?,
        ))
      } else {
        let mut lines = vec![format!("{}: {} page(s)", input.display(), pages.len())];
        for p in pages {
          lines.push(format!(
            "  page {}: {:.1} × {:.1} pt",
            p.page, p.width_pt, p.height_pt
          ));
        }
        Ok(Some(lines.join("\n")))
      }
    }
    PdfCommand::Overlay {
      base_pdf,
      card,
      page,
      x,
      y,
      width,
      height,
      origin,
      step,
      output,
      json: as_json,
    } => {
      let base_bytes =
        fs::read(&base_pdf).map_err(|e| format!("failed to read '{}': {e}", base_pdf.display()))?;
      let raw = read_input(&card)?;
      let mut doc = Document::parse_with_diagnostics(&raw).map_err(|r| format_report_human(&r))?;
      theme_policy.apply(&mut doc, &raw);
      let placement = PdfOverlayPlacement {
        page,
        x_pt: x,
        y_pt: y,
        width_pt: width,
        height_pt: height,
        origin: PdfCoordOrigin::from(origin),
      };
      let (out_bytes, summary) =
        overlay_document_on_pdf(&base_bytes, &doc, step, engine, &placement)
          .map_err(|e| e.to_string())?;
      write_file_creating_parents(&output, &out_bytes)?;
      if as_json {
        Ok(Some(
          serde_json::to_string_pretty(&json!({
            "ok": true,
            "output": output.display().to_string(),
            "bytes": out_bytes.len(),
            "overlay": summary,
          }))
          .map_err(|e| e.to_string())?,
        ))
      } else {
        Ok(Some(format!(
          "overlaid pure-vector {} onto page {} of {} -> {} ({:.1}×{:.1} pt at ({:.1}, {:.1}))",
          summary.form_xobject_name,
          summary.page,
          base_pdf.display(),
          output.display(),
          summary.placed_width_pt,
          summary.placed_height_pt,
          summary.placed_x_pt,
          summary.placed_y_pt,
        )))
      }
    }
  }
}

pub(crate) fn load_external_cues(
  srt_path: Option<&Path>,
  tts_json_path: Option<&Path>,
) -> Result<Vec<TimelineCue>, Diagnostic> {
  if srt_path.is_some() && tts_json_path.is_some() {
    return Err(Diagnostic::error(
      DiagnosticCode::InvalidTimeline,
      Some("timeline"),
      "Cannot pass both `--srt` and `--tts-json` at the same time",
      Some("Provide either `--srt <file.srt>` or `--tts-json <words.json>`."),
    ));
  }
  if let Some(path) = srt_path {
    let raw = fs::read_to_string(path).map_err(|e| {
      Diagnostic::error(
        DiagnosticCode::InvalidTimeline,
        Some("srt"),
        format!("Failed to read SRT '{}': {e}", path.display()),
        Some("Check that the `.srt` file exists and is UTF-8 encoded."),
      )
    })?;
    parse_srt(&raw).map_err(|e| {
      Diagnostic::error(
        DiagnosticCode::InvalidTimeline,
        Some("srt"),
        e.to_string(),
        Some("Ensure SRT cues use `HH:MM:SS,mmm --> HH:MM:SS,mmm` in ascending order."),
      )
    })
  } else if let Some(path) = tts_json_path {
    let raw = fs::read_to_string(path).map_err(|e| {
      Diagnostic::error(
        DiagnosticCode::InvalidTimeline,
        Some("tts_json"),
        format!("Failed to read TTS JSON '{}': {e}", path.display()),
        Some("Check that the JSON timestamp file exists and is readable."),
      )
    })?;
    parse_tts_json(&raw).map_err(|e| {
      Diagnostic::error(
        DiagnosticCode::InvalidTimeline,
        Some("tts_json"),
        e.to_string(),
        Some("Provide `{ \"words\": [...] }`, `{ \"segments\": [...] }`, or a JSON cue array."),
      )
    })
  } else {
    Err(Diagnostic::error(
      DiagnosticCode::InvalidTimeline,
      Some("timeline"),
      "No external timeline input provided",
      None::<String>,
    ))
  }
}

pub(crate) fn load_and_bind_external_timeline(
  doc: &Document,
  srt_path: Option<&Path>,
  tts_json_path: Option<&Path>,
) -> Result<codecard_core::animate::TimelineSchedule, Diagnostic> {
  let cues = load_external_cues(srt_path, tts_json_path)?;
  bind_cues_to_document(doc, &cues).map_err(|e| {
    Diagnostic::error(
      DiagnosticCode::InvalidTimeline,
      Some("card.steps"),
      e.to_string(),
      Some("Ensure the target document uses `card.kind: \"sequence\"` with valid steps."),
    )
  })
}

pub(crate) fn format_report_human(report: &codecard_core::diagnostics::ValidationReport) -> String {
  let mut lines = vec![report.summary.clone()];
  for d in &report.diagnostics {
    let loc = match (d.line, d.column) {
      (Some(l), Some(c)) => format!(" (line {l}, col {c})"),
      (Some(l), None) => format!(" (line {l})"),
      _ => String::new(),
    };
    let path = d
      .path
      .as_deref()
      .map_or_else(String::new, |p| format!(" [{p}]"));
    lines.push(format!(
      "  [{:?}] {}{path}{loc}: {}",
      d.severity, d.code, d.message
    ));
    if let Some(ref sug) = d.suggestion {
      lines.push(format!("    hint: {sug}"));
    }
  }
  lines.join("\n")
}

fn main() -> ExitCode {
  let cli = Cli::parse();
  match run(cli) {
    Ok(Some(output)) => {
      println!("{output}");
      ExitCode::SUCCESS
    }
    Ok(None) => ExitCode::SUCCESS,
    Err(err) => {
      eprintln!("{err}");
      ExitCode::FAILURE
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn info_command_emits_banner_and_valid_json() {
    let text_cli = Cli::try_parse_from(["codecard", "info"]).expect("parse info");
    let text_out = run(text_cli).expect("run info").expect("output");
    assert!(text_out.contains("codecard-core"));

    let json_cli = Cli::try_parse_from(["codecard", "info", "--json"]).expect("parse info --json");
    let json_out = run(json_cli).expect("run info --json").expect("output");
    let parsed: serde_json::Value = serde_json::from_str(&json_out).expect("valid json");
    assert_eq!(parsed["ir_version"], "1.0");
    assert!(parsed["syntax_count"].as_u64().unwrap_or(0) >= 150);

    // `codecard fmt` preserves legacy `0.1` by default and upgrades to `1.0` with `--upgrade-ir`.
    let tmp = std::env::temp_dir().join(format!("codecard-cli-fmt-up-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");
    let legacy = tmp.join("legacy.codecard.yaml");
    fs::write(
      &legacy,
      "version: \"0.1\"\nmeta:\n  slug: \"legacy\"\n  title: \"Legacy Card\"\ncard:\n  kind: \"single\"\n  language: \"rust\"\n  code: \"fn main() {}\\n\"\n",
    )
    .expect("write legacy");
    let keep_cli = Cli::try_parse_from(["codecard", "fmt", legacy.to_str().expect("str")])
      .expect("parse fmt keep");
    let keep_out = run(keep_cli).expect("run fmt keep").expect("out");
    assert!(
      keep_out.contains("version: \"0.1\"") || keep_out.contains("version: '0.1'"),
      "default fmt must preserve version 0.1:\n{keep_out}"
    );
    let up_cli = Cli::try_parse_from([
      "codecard",
      "fmt",
      legacy.to_str().expect("str"),
      "--upgrade-ir",
    ])
    .expect("parse fmt upgrade");
    let up_out = run(up_cli).expect("run fmt upgrade").expect("out");
    assert!(
      up_out.contains("version: \"1.0\"") || up_out.contains("version: '1.0'"),
      "`--upgrade-ir` must promote version to 1.0:\n{up_out}"
    );
    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn all_starter_templates_and_fixtures_pass_strict_validation() {
    let mut engine = TextEngine::with_default_fonts();
    for &kind in StarterKind::ALL {
      let yaml = starter_content(kind, "starter-check", None, None, None, IrFormat::Yaml)
        .expect("generate starter");
      let report = codecard_core::lint::validate_source_with_options(&yaml, &mut engine, true);
      assert!(
        report.is_strict_ok(),
        "{kind:?} starter failed strict + verify-render lint: {} -> {:?}",
        report.summary,
        report.diagnostics
      );
    }

    let crate_fixtures_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut crate_fixture_count = 0usize;
    for entry in fs::read_dir(&crate_fixtures_dir).expect("read crate tests/fixtures dir") {
      let path = entry.expect("dir entry").path();
      if !path.is_file() {
        continue;
      }
      let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
      if !name.contains(".codecard.") {
        continue;
      }
      let raw = fs::read_to_string(&path).expect("read fixture");
      let report = codecard_core::lint::validate_source_with_options(&raw, &mut engine, true);
      assert!(
        report.is_strict_ok(),
        "crate fixture {name} failed strict + verify-render lint: {} -> {:?}",
        report.summary,
        report.diagnostics
      );
      crate_fixture_count += 1;
    }
    assert!(
      crate_fixture_count >= 4,
      "expected at least 4 crate-local fixtures, found {crate_fixture_count}"
    );

    // When running inside the full monorepo workspace (not an unpacked crates.io tarball),
    // also validate every golden fixture under the workspace root `fixtures/` directory.
    let fixtures_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    if fixtures_dir.is_dir() {
      let mut fixture_count = 0usize;
      for entry in fs::read_dir(&fixtures_dir).expect("read fixtures dir") {
        let path = entry.expect("dir entry").path();
        if !path.is_file() {
          continue;
        }
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if !name.contains(".codecard.") {
          continue;
        }
        let raw = fs::read_to_string(&path).expect("read fixture");
        let report = codecard_core::lint::validate_source_with_options(&raw, &mut engine, true);
        assert!(
          report.is_strict_ok(),
          "fixture {name} failed strict + verify-render lint: {} -> {:?}",
          report.summary,
          report.diagnostics
        );
        fixture_count += 1;
      }
      assert!(
        fixture_count >= 13,
        "expected at least 13 golden fixtures, found {fixture_count}"
      );
    }
  }

  #[test]
  fn cli_render_offline_html_player_standalone_and_embed() {
    let tmp = std::env::temp_dir().join(format!("codecard-cli-html-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("tests/fixtures/algorithm-binary-search.codecard.yaml");
    let standalone_out = tmp.join("bsearch.html");
    let embed_out = tmp.join("bsearch-embed.html");

    let cli = Cli::try_parse_from([
      "codecard",
      "render",
      fixture.to_str().expect("str"),
      "--format",
      "html-player",
      "-o",
      standalone_out.to_str().expect("str"),
      "--strict",
      "--json",
    ])
    .expect("parse html-player render");
    let out = run(cli).expect("run html-player").expect("json");
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(parsed["ok"], true);
    let html = fs::read_to_string(&standalone_out).expect("read html");
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("<header class=\"cc-header\">"));
    assert!(html.contains("data-step=\"3\""));

    let cli_embed = Cli::try_parse_from([
      "codecard",
      "render",
      fixture.to_str().expect("str"),
      "--format",
      "html-player",
      "--embed",
      "--step",
      "1",
      "-o",
      embed_out.to_str().expect("str"),
    ])
    .expect("parse embed render");
    run(cli_embed).expect("run embed");
    let embed_html = fs::read_to_string(&embed_out).expect("read embed html");
    assert!(embed_html.contains("cc-embed"));
    assert!(!embed_html.contains("<header class=\"cc-header\">"));
    assert!(embed_html.contains("\"initialStep\":1"));
    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn cli_end_to_end_init_validate_render_fmt_schema_completions() {
    let tmp = std::env::temp_dir().join(format!("codecard-cli-e2e-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");
    let ir_path = tmp.join("demo.codecard.yaml");

    // 1. init
    let cli = Cli::try_parse_from([
      "codecard",
      "init",
      "single",
      "--slug",
      "cli-demo",
      "-o",
      ir_path.to_str().expect("str"),
    ])
    .expect("parse init");
    run(cli).expect("run init");

    // 2. validate --strict --json
    let cli = Cli::try_parse_from([
      "codecard",
      "validate",
      ir_path.to_str().expect("str"),
      "--strict",
      "--json",
    ])
    .expect("parse validate");
    let val_out = run(cli).expect("run validate").expect("output");
    let val_json: serde_json::Value = serde_json::from_str(&val_out).expect("json");
    assert_eq!(val_json["ok"], true);
    assert_eq!(val_json["warning_count"], 0);

    // 3. render svg,png,pdf,pptx
    let out_dir = tmp.join("out");
    let cli = Cli::try_parse_from([
      "codecard",
      "render",
      ir_path.to_str().expect("str"),
      "--format",
      "svg,png,pdf,pptx",
      "-o",
      out_dir.to_str().expect("str"),
      "--json",
    ])
    .expect("parse render");
    let ren_out = run(cli).expect("run render").expect("output");
    let ren_json: serde_json::Value = serde_json::from_str(&ren_out).expect("json");
    assert_eq!(ren_json["ok"], true);
    assert!(out_dir.join("cli-demo.svg").exists());
    assert!(out_dir.join("cli-demo.png").exists());
    assert!(out_dir.join("cli-demo.pdf").exists());
    assert!(out_dir.join("cli-demo.pptx").exists());

    // 4. fmt --to json
    let cli = Cli::try_parse_from([
      "codecard",
      "fmt",
      ir_path.to_str().expect("str"),
      "--to",
      "json",
    ])
    .expect("parse fmt");
    let fmt_out = run(cli).expect("run fmt").expect("output");
    assert!(fmt_out.trim_start().starts_with('{'));

    // 5. schema & completions
    let schema_cli = Cli::try_parse_from(["codecard", "schema"]).expect("parse schema");
    let schema_out = run(schema_cli).expect("run schema").expect("output");
    assert!(schema_out.contains("ppt-16x9"));

    let comp_cli =
      Cli::try_parse_from(["codecard", "completions", "zsh"]).expect("parse completions");
    let comp_out = run(comp_cli).expect("run completions").expect("output");
    assert!(comp_out.contains("#compdef codecard"));

    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn cli_validate_srt_accepts_valid_and_rejects_short_or_inverted_srt() {
    let tmp = std::env::temp_dir().join(format!("codecard-cli-srt-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");
    let seq_path = tmp.join("seq.codecard.yaml");
    let good_srt = tmp.join("good.srt");
    let bad_srt = tmp.join("bad.srt");

    let init_cli = Cli::try_parse_from([
      "codecard",
      "init",
      "sequence",
      "--slug",
      "srt-demo",
      "-o",
      seq_path.to_str().expect("str"),
    ])
    .expect("parse init sequence");
    run(init_cli).expect("run init sequence");

    fs::write(
      &good_srt,
      "1\n00:00:00,000 --> 00:00:02,500\n第一段\n\n2\n00:00:02,500 --> 00:00:05,500\n第二段\n",
    )
    .expect("write good srt");
    fs::write(&bad_srt, "1\n00:00:04,000 --> 00:00:02,000\n倒挂\n").expect("write bad srt");

    let ok_cli = Cli::try_parse_from([
      "codecard",
      "validate",
      seq_path.to_str().expect("str"),
      "--srt",
      good_srt.to_str().expect("str"),
      "--strict",
      "--json",
    ])
    .expect("parse validate good srt");
    let ok_out = run(ok_cli).expect("good srt must pass").expect("output");
    let ok_json: serde_json::Value = serde_json::from_str(&ok_out).expect("json");
    assert_eq!(ok_json["ok"], true);
    assert_eq!(ok_json["warning_count"], 0);

    let err_cli = Cli::try_parse_from([
      "codecard",
      "validate",
      seq_path.to_str().expect("str"),
      "--srt",
      bad_srt.to_str().expect("str"),
      "--json",
    ])
    .expect("parse validate bad srt");
    let err_out = run(err_cli).expect_err("inverted srt must fail");
    assert!(err_out.contains("INVALID_TIMELINE"));

    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn cli_fonts_list_and_explicit_font_override_work() {
    let list_cli =
      Cli::try_parse_from(["codecard", "fonts", "list", "--json"]).expect("parse fonts list");
    let list_out = run(list_cli).expect("run fonts list").expect("output");
    let parsed: serde_json::Value = serde_json::from_str(&list_out).expect("valid json");
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["active_available"], true);
    assert!(
      parsed["loaded"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|f| f["family"] == "JetBrains Mono"))
    );

    let init_cli = Cli::try_parse_from(["codecard", "--font", "Monaco", "init", "single"])
      .expect("parse init --font");
    let init_yaml = run(init_cli).expect("run init --font").expect("output");
    assert!(init_yaml.contains("font_family: Monaco"));

    if Path::new("/System/Library/Fonts/Monaco.ttf").exists() {
      let tmp = std::env::temp_dir().join(format!("codecard-cli-monaco-{}", std::process::id()));
      let _ = fs::remove_dir_all(&tmp);
      fs::create_dir_all(&tmp).expect("mkdir");
      let ir_path = tmp.join("monaco.codecard.yaml");
      fs::write(&ir_path, &init_yaml).expect("write ir");

      let out_dir = tmp.join("out");
      let ren_cli = Cli::try_parse_from([
        "codecard",
        "--font",
        "Monaco",
        "render",
        ir_path.to_str().expect("str"),
        "--format",
        "svg,png,pdf",
        "-o",
        out_dir.to_str().expect("str"),
        "--strict",
      ])
      .expect("parse render monaco");
      run(ren_cli).expect("render monaco must pass --strict");
      let svg = fs::read_to_string(out_dir.join("code-card.svg")).expect("read svg");
      assert!(svg.contains("Monaco"), "expected Monaco in rendered SVG");
      let pdf = fs::read(out_dir.join("code-card.pdf")).expect("read pdf");
      assert!(pdf.starts_with(b"%PDF-"));
      assert!(
        !pdf
          .windows(b"/Subtype /Image".len())
          .any(|w| w == b"/Subtype /Image"),
        "Monaco PDF must contain 0 raster images"
      );
      let _ = fs::remove_dir_all(&tmp);
    }
  }

  #[test]
  fn cli_themes_list_and_global_theme_override_work() {
    let list_cli =
      Cli::try_parse_from(["codecard", "themes", "list", "--json"]).expect("parse themes list");
    let list_out = run(list_cli).expect("run themes list").expect("output");
    let parsed: serde_json::Value = serde_json::from_str(&list_out).expect("valid json");
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["theme_count"], 20);
    assert_eq!(parsed["backdrop_count"], 10);

    let dark_cli = Cli::try_parse_from(["codecard", "themes", "list", "--dark", "--json"])
      .expect("parse themes --dark");
    let dark_out = run(dark_cli).expect("run themes --dark").expect("output");
    let dark_json: serde_json::Value = serde_json::from_str(&dark_out).expect("valid json");
    assert_eq!(dark_json["theme_count"], 13);

    let light_cli = Cli::try_parse_from(["codecard", "themes", "list", "--light", "--json"])
      .expect("parse themes --light");
    let light_out = run(light_cli).expect("run themes --light").expect("output");
    let light_json: serde_json::Value = serde_json::from_str(&light_out).expect("valid json");
    assert_eq!(light_json["theme_count"], 7);

    // Global `--theme` works both before and after subcommand!
    let init_before = Cli::try_parse_from(["codecard", "--theme", "dracula", "init", "single"])
      .expect("parse global --theme before init");
    let yaml_before = run(init_before).expect("run init").expect("output");
    assert!(yaml_before.contains("preset: dracula"));

    let init_after = Cli::try_parse_from(["codecard", "init", "single", "--theme", "nord"])
      .expect("parse global --theme after init");
    let yaml_after = run(init_after).expect("run init").expect("output");
    assert!(yaml_after.contains("preset: nord"));

    // Verify rendering with `--theme catppuccin-latte` overrides an explicit `dracula` IR.
    let tmp = std::env::temp_dir().join(format!("codecard-cli-themes-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");
    let ir_path = tmp.join("card.codecard.yaml");
    fs::write(&ir_path, &yaml_before).expect("write ir");
    let out_svg = tmp.join("latte.svg");
    let render_cli = Cli::try_parse_from([
      "codecard",
      "render",
      ir_path.to_str().expect("str"),
      "--theme",
      "catppuccin-latte",
      "--format",
      "svg",
      "-o",
      out_svg.to_str().expect("str"),
      "--strict",
    ])
    .expect("parse render --theme");
    run(render_cli).expect("render with theme override");
    let svg = fs::read_to_string(&out_svg).expect("read svg");
    assert!(
      svg.contains("#eff1f5"),
      "expected Catppuccin Latte card_bg #eff1f5 in SVG"
    );
    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn cli_render_sequence_step_and_multipage_vector_pdf() {
    let tmp = std::env::temp_dir().join(format!("codecard-cli-seq-pdf-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");
    let seq_path = tmp.join("seq.codecard.yaml");
    let init_cli = Cli::try_parse_from([
      "codecard",
      "init",
      "sequence",
      "--slug",
      "seq-handout",
      "-o",
      seq_path.to_str().expect("str"),
    ])
    .expect("parse init sequence");
    run(init_cli).expect("init sequence");

    let step1_pdf = tmp.join("step1.pdf");
    let step_cli = Cli::try_parse_from([
      "codecard",
      "render",
      seq_path.to_str().expect("str"),
      "--format",
      "pdf",
      "--step",
      "1",
      "-o",
      step1_pdf.to_str().expect("str"),
      "--strict",
    ])
    .expect("parse render step pdf");
    run(step_cli).expect("render step 1 pdf");
    let step1_bytes = fs::read(&step1_pdf).expect("read step 1 pdf");
    assert_eq!(
      inspect_pdf_pages(&step1_bytes)
        .expect("inspect step 1")
        .len(),
      1
    );

    let all_pdf = tmp.join("all-steps.pdf");
    let all_cli = Cli::try_parse_from([
      "codecard",
      "render",
      seq_path.to_str().expect("str"),
      "--format",
      "pdf",
      "--all-steps",
      "-o",
      all_pdf.to_str().expect("str"),
      "--strict",
    ])
    .expect("parse render all-steps pdf");
    run(all_cli).expect("render all-steps pdf");
    let all_bytes = fs::read(&all_pdf).expect("read all-steps pdf");
    assert!(
      inspect_pdf_pages(&all_bytes).expect("inspect all").len() >= 2,
      "all-steps PDF must contain every sequence step as its own page"
    );
    assert!(
      !all_bytes
        .windows(b"/Subtype /Image".len())
        .any(|w| w == b"/Subtype /Image"),
      "all-steps PDF must stay 0-raster pure vector"
    );
    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn event_driven_watch_detects_direct_and_atomic_saves_without_polling() {
    let tmp = std::env::temp_dir().join(format!("codecard-cli-watch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");
    let target = tmp.join("watched.codecard.yaml");
    fs::write(&target, "version: \"0.1\"\n").expect("write initial");

    let (_watcher, rx) = start_file_change_receiver(&target).expect("start watcher");
    // Atomic save via temp file + rename (the Vim/VS Code/macOS pattern).
    let tmp_swap = tmp.join(".watched.tmp");
    fs::write(&tmp_swap, "version: \"0.1\"\n# updated\n").expect("write swap");
    fs::rename(&tmp_swap, &target).expect("atomic rename");

    assert!(
      rx.recv_timeout(Duration::from_secs(3)).is_ok(),
      "event-driven notify watcher must detect atomic rename without polling"
    );
    let _ = fs::remove_dir_all(&tmp);
  }

  #[test]
  fn cli_pptx_dual_engine_inject_codecard_specdraw_and_asset() {
    let tmp = std::env::temp_dir().join(format!("codecard-cli-pptx-dual-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    // 1. Export a baseline 1-slide PPTX via `codecard`, then inject a second synthetic template slide
    //    or build a minimal template with python/zip? Even cleaner: export a valid 1-slide PPTX from
    //    codecard and rewrite slide1.xml inside it to hold `{{code:...}}`, `{{diagram:...}}`, and `{{asset:...}}`!
    //    Actually `codecard_core::export::pptx::export_pptx_slides` creates a real OOXML PPTX; let's
    //    use `specdraw` or a helper PNG + minimal ZIP via `std::process::Command("zip")`? No external
    //    zip needed — `codecard_core` already exposes `scan_pptx_placeholders`, and we can craft a
    //    real `.pptx` template via a tiny uncompressed PKZIP builder or reuse python3? Even simpler:
    //    check if `specdraw` is installed to also verify live dual-engine injection!
    let fixture_card =
      Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ppt-tokio-mutex.codecard.yaml");
    let asset_png = tmp.join("badge.png");
    let render_png_cli = Cli::try_parse_from([
      "codecard",
      "render",
      fixture_card.to_str().expect("str"),
      "--format",
      "png",
      "--scale",
      "1.0",
      "-o",
      asset_png.to_str().expect("str"),
    ])
    .expect("parse render png");
    run(render_png_cli).expect("render asset png");

    // Build a valid minimal OOXML `.pptx` template containing 3 slots on slide 1 using python3 zipfile
    // (or skip if python3 is unavailable; on macOS/Linux python3 is standard).
    let tpl_pptx = tmp.join("template.pptx");
    let build_tpl = std::process::Command::new("python3")
      .args([
        "-c",
        r#"
import sys, zipfile
out = sys.argv[1]
slide1 = '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
    <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
    <p:sp><p:nvSpPr><p:cNvPr id="10" name="Diagram"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="304800" y="685800"/><a:ext cx="5486400" cy="5486400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{{diagram:system-arch}}</a:t></a:r></a:p></p:txBody></p:sp>
    <p:sp><p:nvSpPr><p:cNvPr id="11" name="Code"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="6248400" y="685800"/><a:ext cx="5486400" cy="5486400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{{code:tokio-mutex-guard}}</a:t></a:r></a:p></p:txBody></p:sp>
    <p:sp><p:nvSpPr><p:cNvPr id="12" name="Badge"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="10300000" y="120000"/><a:ext cx="1400000" cy="400000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{{asset:brand-badge}}</a:t></a:r></a:p></p:txBody></p:sp>
  </p:spTree></p:cSld>
</p:sld>'''
ct = '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/></Types>'''
pres = '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/></p:presentation>'''
pres_rels = '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>'''
root_rels = '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/></Relationships>'''
sld_rels = '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>'''
with zipfile.ZipFile(out, 'w', zipfile.ZIP_DEFLATED) as z:
  z.writestr('[Content_Types].xml', ct)
  z.writestr('_rels/.rels', root_rels)
  z.writestr('ppt/presentation.xml', pres)
  z.writestr('ppt/_rels/presentation.xml.rels', pres_rels)
  z.writestr('ppt/slides/slide1.xml', slide1)
  z.writestr('ppt/slides/_rels/slide1.xml.rels', sld_rels)
"#,
        tpl_pptx.to_str().expect("str"),
      ])
      .output();

    let Ok(py_out) = build_tpl else {
      let _ = fs::remove_dir_all(&tmp);
      return;
    };
    if !py_out.status.success() {
      let _ = fs::remove_dir_all(&tmp);
      return;
    }

    // Verify `pptx scan --json` finds all 3 namespaces (diagram, code, asset).
    let scan_cli = Cli::try_parse_from([
      "codecard",
      "pptx",
      "scan",
      tpl_pptx.to_str().expect("str"),
      "--json",
    ])
    .expect("parse scan");
    let scan_str = run(scan_cli).expect("run scan").expect("scan out");
    let scan_json: serde_json::Value = serde_json::from_str(&scan_str).expect("scan json");
    assert_eq!(scan_json["placeholder_count"], 3);

    // Inject CodeCard + Asset (+ live SpecDraw when installed on PATH).
    let out_pptx = tmp.join("injected.pptx");
    let mut inject_args = vec![
      "codecard".to_string(),
      "pptx".to_string(),
      "inject".to_string(),
      tpl_pptx.to_str().expect("str").to_string(),
      fixture_card.to_str().expect("str").to_string(),
      "--asset".to_string(),
      format!("brand-badge={}", asset_png.display()),
      "-o".to_string(),
      out_pptx.to_str().expect("str").to_string(),
      "--scale".to_string(),
      "1.5".to_string(),
      "--json".to_string(),
    ];

    let specdraw_ir = tmp.join("system-arch.specdraw.yaml");
    let expected_injected = if specdraw_bridge::detect_specdraw().is_some() {
      let init_out = std::process::Command::new("specdraw")
        .args(["init", "--kind", "arch"])
        .output()
        .expect("specdraw init");
      assert!(init_out.status.success());
      let yaml = String::from_utf8(init_out.stdout)
        .expect("utf8")
        .replace("slug: \"diagram\"", "slug: \"system-arch\"");
      fs::write(&specdraw_ir, yaml).expect("write specdraw");
      inject_args.push("--specdraw".to_string());
      inject_args.push(specdraw_ir.to_str().expect("str").to_string());
      3usize
    } else {
      // Fallback: supply diagram via `--asset system-arch=...` when `specdraw` CLI isn't installed.
      inject_args.push("--asset".to_string());
      inject_args.push(format!("system-arch={}", asset_png.display()));
      3usize
    };

    let inject_cli = Cli::try_parse_from(&inject_args).expect("parse inject");
    let inject_str = run(inject_cli).expect("run inject").expect("inject out");
    let inject_json: serde_json::Value = serde_json::from_str(&inject_str).expect("inject json");
    assert_eq!(inject_json["ok"], true);
    assert_eq!(
      inject_json["injected"].as_array().map(Vec::len),
      Some(expected_injected)
    );
    assert!(
      inject_json["unmatched_placeholders"]
        .as_array()
        .is_some_and(Vec::is_empty)
    );
    assert!(out_pptx.exists());

    let _ = fs::remove_dir_all(&tmp);
  }
}
