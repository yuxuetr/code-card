//! Single-binary `codecard` CLI and stdio MCP Server entrypoint.

mod from_file;
mod markdown;
mod mcp;
mod templates;
mod video;

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;
use codecard_core::animate::{bind_cues_to_document, build_storyboard, parse_srt, parse_tts_json};
use codecard_core::config::UserConfig;
use codecard_core::diagnostics::{Diagnostic, DiagnosticCode, ValidationReport};
use codecard_core::export::pdf::{
  PdfCoordOrigin, PdfOverlayPlacement, inspect_pdf_pages, overlay_document_on_pdf,
};
use codecard_core::export::pptx::{
  export_document_pptx, export_pptx_slides, inject_pptx_placeholders, render_document_slides,
  render_document_step_payload, scan_pptx_placeholders,
};
use codecard_core::ir::{Card, Document};
use codecard_core::lint::{fix_document, validate_document};
use codecard_core::render::{
  SvgTarget, render_document_pdf, render_document_step_png, render_document_step_svg,
};
use codecard_core::text::{
  CodeFontPolicy, DEFAULT_CODE_FONT_FAMILY, FontBundle, TextEngine, TextRenderMode,
  discover_system_monospace_fonts,
};
use codecard_core::{IrFormat, detect_ir_format};
use serde_json::json;

use crate::from_file::{FromFileArgs, run_from_file};
use crate::markdown::{MdArgs, run_md};
use crate::mcp::{parse_canvas_preset, parse_theme_preset, write_file_creating_parents};
use crate::templates::{StarterKind, starter_content};
use crate::video::{VideoCommand, run_video};

#[derive(Debug, Parser)]
#[command(
  name = "codecard",
  version,
  about = "Pure-Rust declarative code card and code animation engine"
)]
struct Cli {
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
}

impl From<KindArg> for StarterKind {
  fn from(value: KindArg) -> Self {
    match value {
      KindArg::Single => Self::Single,
      KindArg::Split => Self::Split,
      KindArg::Diff => Self::Diff,
      KindArg::Sequence => Self::Sequence,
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
    /// Optional theme preset override (`tokyo-night`, `academic-print`, ...).
    #[arg(long)]
    theme: Option<String>,
    /// Serialization format (`yaml` or `json`).
    #[arg(long, value_enum, default_value_t = IrFormatArg::Yaml)]
    format: IrFormatArg,
    /// Write starter document to a file instead of stdout.
    #[arg(short, long)]
    output: Option<PathBuf>,
  },
  /// Extracts a real source file slice, Git diff, or Git commit history directly into IR.
  FromFile(FromFileArgs),
  /// Parses and runs all 13 deterministic readability and visual quality gates.
  Validate {
    /// Input `.codecard.yaml` / `.codecard.json` file (or `-` for stdin).
    input: PathBuf,
    /// Optional `.srt` subtitle file to bind and validate against `sequence` steps.
    #[arg(long)]
    srt: Option<PathBuf>,
    /// Optional TTS/ASR word or segment timestamp JSON to bind and validate against `sequence` steps.
    #[arg(long)]
    tts_json: Option<PathBuf>,
    /// Treat warnings as errors (exit non-zero if any warning exists).
    #[arg(long)]
    strict: bool,
    /// Apply safe lossless auto-fixes (orphan overrides, overflow wrapping, collisions).
    #[arg(long)]
    fix: bool,
    /// Output structured machine-readable JSON report.
    #[arg(long)]
    json: bool,
  },
  /// Renders a CodeCard IR file to SVG, high-DPI PNG, pure-vector PDF, or 16:9 PPTX.
  Render {
    /// Input `.codecard.yaml` / `.codecard.json` file (or `-` for stdin).
    input: PathBuf,
    /// Comma-separated output formats (`svg`, `png`, `pdf`, `pptx`).
    #[arg(long, default_value = "svg,png")]
    format: String,
    /// Output directory (or exact file path when rendering a single format).
    #[arg(short, long, default_value = ".")]
    out: PathBuf,
    /// Raster scale factor for PNG / PPTX (default 2.0; use 3.0 for 300 DPI).
    #[arg(long, default_value_t = 2.0)]
    scale: f32,
    /// Optional theme preset override without modifying the IR file.
    #[arg(long)]
    theme: Option<String>,
    /// Optional canvas preset override without modifying the IR file.
    #[arg(long)]
    preset: Option<String>,
    /// 0-based step index when rendering a single step from a `sequence` card.
    #[arg(long, default_value_t = 0)]
    step: usize,
    /// Export every step of a `sequence` card as `<slug>-step-01.<ext>` ...
    #[arg(long)]
    all_steps: bool,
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
  /// Exports the CodeCard IR v0.1 JSON Schema.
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
  /// Scans an existing `.pptx` template for `{{code:<slug>}}` and `descr="codecard:<slug>"` slots.
  Scan {
    /// Existing `.pptx` template file path.
    template: PathBuf,
    /// Emit JSON placeholder report.
    #[arg(long)]
    json: bool,
  },
  /// Renders `.codecard` files and injects them in-place into matching `.pptx` template placeholders.
  Inject {
    /// Existing `.pptx` template file path.
    template: PathBuf,
    /// One or more `.codecard.yaml` / `.codecard.json` files matched by `meta.slug`.
    #[arg(required = true)]
    cards: Vec<PathBuf>,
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
    Command::Init {
      kind,
      slug,
      preset,
      theme,
      format,
      output,
    } => {
      let preset_val = match preset.as_deref() {
        Some(raw) => {
          Some(parse_canvas_preset(raw).ok_or_else(|| format!("unknown canvas preset '{raw}'"))?)
        }
        None => None,
      };
      let theme_val = match theme.as_deref() {
        Some(raw) => {
          Some(parse_theme_preset(raw).ok_or_else(|| format!("unknown theme preset '{raw}'"))?)
        }
        None => None,
      };
      let content = starter_content(
        kind.into(),
        &slug,
        preset_val,
        theme_val,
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
    Command::FromFile(args) => run_from_file(args, font_override),
    Command::Validate {
      input,
      srt,
      tts_json,
      strict,
      fix,
      json: as_json,
    } => {
      let raw = read_input(&input)?;
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      let mut doc = match Document::parse_with_diagnostics(&raw) {
        Ok(d) => d,
        Err(report) => {
          let rendered = if as_json {
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
          } else {
            format_report_human(&report)
          };
          return Err(rendered);
        }
      };

      let mut report = if fix {
        let fixed = fix_document(&mut doc, &mut engine);
        if !fixed.actions.is_empty() && input != Path::new("-") {
          let serialized = match detect_ir_format(&raw) {
            IrFormat::Json => doc.to_json_pretty().map_err(|e| e.to_string())?,
            IrFormat::Yaml => doc.to_yaml().map_err(|e| e.to_string())?,
          };
          fs::write(&input, serialized)
            .map_err(|e| format!("failed to write fixed IR '{}': {e}", input.display()))?;
        }
        fixed.report
      } else {
        validate_document(&doc, &mut engine)
      };

      if srt.is_some() || tts_json.is_some() {
        let mut extra = report.diagnostics;
        match load_and_bind_external_timeline(&doc, srt.as_deref(), tts_json.as_deref()) {
          Ok(schedule) => extra.extend(schedule.diagnostics),
          Err(err_diag) => extra.push(err_diag),
        }
        report = ValidationReport::from_diagnostics(extra);
      }

      let passed = if strict {
        report.is_strict_ok()
      } else {
        report.ok
      };
      let rendered = if as_json {
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
      } else {
        format_report_human(&report)
      };
      if passed {
        Ok(Some(rendered))
      } else {
        Err(rendered)
      }
    }
    Command::Render {
      input,
      format,
      out,
      scale,
      theme,
      preset,
      step,
      all_steps,
      strict,
      json: as_json,
    } => {
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      let summary = render_once(
        &input,
        &format,
        &out,
        scale,
        theme.as_deref(),
        preset.as_deref(),
        step,
        all_steps,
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
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      run_pptx(action, &mut engine)
    }
    Command::Pdf { action } => {
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      run_pdf(action, &mut engine)
    }
    Command::Video { action } => {
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      run_video(action, &mut engine)
    }
    Command::Md(args) => {
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      run_md(args, &mut engine)
    }
    Command::Fmt {
      input,
      to,
      write,
      check,
      prune_overrides,
    } => {
      let raw = read_input(&input)?;
      let mut doc = Document::parse_with_diagnostics(&raw).map_err(|r| format_report_human(&r))?;
      if prune_overrides {
        let _ = doc.prune_orphan_overrides();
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
      let mut engine = build_text_engine(font_override, font_dirs, font_files, no_system_fonts)?;
      let mut last_mtime = fs::metadata(&input).and_then(|m| m.modified()).ok();
      match render_once(
        &input,
        &format,
        &out,
        scale,
        None,
        None,
        0,
        false,
        false,
        &mut engine,
      ) {
        Ok(val) => println!(
          "[watch] rendered {} ({:.1} ms)",
          input.display(),
          val["elapsed_ms"].as_f64().unwrap_or(0.0)
        ),
        Err(err) => eprintln!("[watch] error: {err}"),
      }
      loop {
        thread::sleep(Duration::from_millis(250));
        let cur_mtime = fs::metadata(&input).and_then(|m| m.modified()).ok();
        if cur_mtime != last_mtime {
          last_mtime = cur_mtime;
          match render_once(
            &input,
            &format,
            &out,
            scale,
            None,
            None,
            0,
            false,
            false,
            &mut engine,
          ) {
            Ok(val) => println!(
              "[watch] re-rendered {} ({:.1} ms)",
              input.display(),
              val["elapsed_ms"].as_f64().unwrap_or(0.0)
            ),
            Err(err) => eprintln!("[watch] error: {err}"),
          }
        }
      }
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
fn render_once(
  input: &Path,
  format_csv: &str,
  out: &Path,
  scale: f32,
  theme_override: Option<&str>,
  preset_override: Option<&str>,
  step: usize,
  all_steps: bool,
  strict: bool,
  engine: &mut TextEngine,
) -> Result<serde_json::Value, String> {
  let started = Instant::now();
  let raw = read_input(input)?;
  let mut doc = Document::parse_with_diagnostics(&raw).map_err(|r| format_report_human(&r))?;

  if let Some(t) = theme_override {
    doc.theme.preset =
      parse_theme_preset(t).ok_or_else(|| format!("unknown theme preset '{t}'"))?;
  }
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
    return Err("`--format` must specify at least one of svg, png, pdf, pptx".to_string());
  }

  let single_format = formats.len() == 1 && !all_steps;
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
        let pdf = render_document_pdf(&doc, engine).map_err(|e| e.to_string())?;
        let path = resolve_cli_out_path(out, &doc.meta.slug, "pdf", single_format, false, 0);
        write_file_creating_parents(&path, &pdf)?;
        written_files.push(path.display().to_string());
      }
      "pptx" => {
        let pptx = export_document_pptx(&doc, engine, scale.max(2.0)).map_err(|e| e.to_string())?;
        let path = resolve_cli_out_path(out, &doc.meta.slug, "pptx", single_format, false, 0);
        write_file_creating_parents(&path, &pptx)?;
        written_files.push(path.display().to_string());
      }
      other => {
        return Err(format!(
          "unsupported format '{other}'; expected svg|png|pdf|pptx"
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

fn run_pptx(action: PptxCommand, engine: &mut TextEngine) -> Result<Option<String>, String> {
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
        let doc = Document::parse_with_diagnostics(&raw).map_err(|r| format_report_human(&r))?;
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
            "  slide {} · slug='{}' ({:?}) · {}x{} px @300dpi",
            s.slide_index, s.slug, s.match_kind, s.target_width_300dpi, s.target_height_300dpi
          ));
        }
        Ok(Some(lines.join("\n")))
      }
    }
    PptxCommand::Inject {
      template,
      cards,
      output,
      scale,
      json: as_json,
    } => {
      let tpl_bytes =
        fs::read(&template).map_err(|e| format!("failed to read '{}': {e}", template.display()))?;
      let mut payloads = BTreeMap::new();
      for path in &cards {
        let raw = read_input(path)?;
        let doc = Document::parse_with_diagnostics(&raw).map_err(|r| format_report_human(&r))?;
        let payload =
          render_document_step_payload(&doc, 0, engine, scale).map_err(|e| e.to_string())?;
        payloads.insert(doc.meta.slug, payload);
      }
      let res = inject_pptx_placeholders(&tpl_bytes, &payloads).map_err(|e| e.to_string())?;
      write_file_creating_parents(&output, &res.pptx_bytes)?;
      if as_json {
        Ok(Some(
          serde_json::to_string_pretty(&json!({
            "ok": true,
            "output": output.display().to_string(),
            "injected": res.injected,
            "unmatched_placeholders": res.unmatched_placeholders,
            "unused_cards": res.unused_cards
          }))
          .map_err(|e| e.to_string())?,
        ))
      } else {
        Ok(Some(format!(
          "injected {} card(s) into {} (unmatched placeholders: {}, unused cards: {})",
          res.injected.len(),
          output.display(),
          res.unmatched_placeholders.len(),
          res.unused_cards.len()
        )))
      }
    }
  }
}

fn run_pdf(action: PdfCommand, engine: &mut TextEngine) -> Result<Option<String>, String> {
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
      let doc = Document::parse_with_diagnostics(&raw).map_err(|r| format_report_human(&r))?;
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

pub(crate) fn load_and_bind_external_timeline(
  doc: &Document,
  srt_path: Option<&Path>,
  tts_json_path: Option<&Path>,
) -> Result<codecard_core::animate::TimelineSchedule, Diagnostic> {
  if srt_path.is_some() && tts_json_path.is_some() {
    return Err(Diagnostic::error(
      DiagnosticCode::InvalidTimeline,
      Some("timeline"),
      "Cannot pass both `--srt` and `--tts-json` at the same time",
      Some("Provide either `--srt <file.srt>` or `--tts-json <words.json>`."),
    ));
  }
  let cues = if let Some(path) = srt_path {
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
    })?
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
    })?
  } else {
    return Err(Diagnostic::error(
      DiagnosticCode::InvalidTimeline,
      Some("timeline"),
      "No external timeline input provided",
      None::<String>,
    ));
  };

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
    assert_eq!(parsed["ir_version"], "0.1");
    assert!(parsed["syntax_count"].as_u64().unwrap_or(0) >= 150);
  }

  #[test]
  fn all_four_starter_templates_pass_strict_validation() {
    let mut engine = TextEngine::with_default_fonts();
    for kind in [
      StarterKind::Single,
      StarterKind::Split,
      StarterKind::Diff,
      StarterKind::Sequence,
    ] {
      let yaml = starter_content(kind, "starter-check", None, None, None, IrFormat::Yaml)
        .expect("generate starter");
      let doc = Document::parse(&yaml).expect("parse starter");
      let report = validate_document(&doc, &mut engine);
      assert!(
        report.is_strict_ok(),
        "{kind:?} starter failed strict lint: {} -> {:?}",
        report.summary,
        report.diagnostics
      );
    }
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
}
