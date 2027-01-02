//! Strongly typed declarative Intermediate Representation (`IR v1.0`, with 100% `0.1` compatibility).
//!
//! Provides lossless YAML (`.codecard.yaml`) and JSON (`.codecard.json`) round-trip
//! codecs, strict unknown-field rejection with `line`/`column` + `Did you mean` error
//! diagnostics, `overrides` merging and orphan detection, and JSON Schema export.

pub mod syntax;

use std::collections::{BTreeMap, BTreeSet};

#[cfg(feature = "schema")]
use schemars::{JsonSchema, Schema, schema_for};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticSeverity, ValidationReport};
use crate::is_supported_ir_version;
#[cfg(not(target_arch = "wasm32"))]
use crate::{IrFormat, detect_ir_format};

pub use syntax::{
  damerau_levenshtein, extract_location_from_message, fix_ir_source_hygiene, prescan_ir_source,
  suggest_closest, syntax_error_diagnostic, syntax_error_report,
};

/// Errors produced while parsing or serializing CodeCard IR documents.
#[derive(Debug, Error)]
pub enum IrError {
  #[error("YAML parse error: {0}")]
  YamlParse(String),
  #[error("YAML serialize error: {0}")]
  YamlSerialize(String),
  #[error("JSON parse error: {0}")]
  JsonParse(#[from] serde_json::Error),
  #[error("Unsupported IR version '{0}'; supported versions: \"1.0\", \"0.1\"")]
  UnsupportedVersion(String),
}

/// Top-level declarative CodeCard document (`docs/ir-spec-v1.0.md`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Document {
  /// IR schema version. Canonical value is `"1.0"` (legacy `"0.1"` permanently supported).
  pub version: String,
  /// Document metadata, export slug, and accessibility fields.
  pub meta: Meta,
  /// Canvas preset, dimensions, readability floor, and wrapping policy.
  #[serde(default)]
  pub canvas: CanvasConfig,
  /// Visual theme preset, chrome frame, shadow mode, and token overrides.
  #[serde(default)]
  pub theme: ThemeConfig,
  /// Semantic card payload discriminated by `kind`.
  pub card: Card,
  /// Optional manual/Studio layout tweaks isolated from semantic card content.
  #[serde(default, skip_serializing_if = "Overrides::is_empty")]
  pub overrides: Overrides,
}

impl Document {
  /// Parses a document from YAML (`.codecard.yaml` or `.codecard`).
  pub fn from_yaml(input: &str) -> Result<Self, IrError> {
    let doc: Self = serde_saphyr::from_str(input).map_err(|err| {
      let rendered = err.to_string();
      if let Some(loc) = err.location()
        && loc.line() > 0
        && extract_location_from_message(&rendered).0.is_none()
      {
        IrError::YamlParse(format!(
          "{rendered} at line {}, column {}",
          loc.line(),
          loc.column().max(1)
        ))
      } else {
        IrError::YamlParse(rendered)
      }
    })?;
    doc.check_version()?;
    Ok(doc)
  }

  /// Parses a document from JSON (`.codecard.json`).
  pub fn from_json(input: &str) -> Result<Self, IrError> {
    let doc: Self = serde_json::from_str(input)?;
    doc.check_version()?;
    Ok(doc)
  }

  /// Auto-detects JSON vs YAML input and parses a `Document`.
  ///
  /// On `wasm32`, YAML 1.2 (`serde-saphyr`) parses both YAML and JSON directly so the
  /// entire 45-struct IR schema is not double-monomorphized across two serde deserializers.
  pub fn parse(input: &str) -> Result<Self, IrError> {
    #[cfg(target_arch = "wasm32")]
    {
      Self::from_yaml(input)
    }
    #[cfg(not(target_arch = "wasm32"))]
    match detect_ir_format(input) {
      IrFormat::Json => Self::from_json(input),
      IrFormat::Yaml => Self::from_yaml(input),
    }
  }

  /// Parses `input` after running zero-dependency pre-parse structural checks
  /// (`DUPLICATE_KEY`, stray Markdown fences, YAML Tab indent) and converts any
  /// parse/version error into a structured [`ValidationReport`].
  pub fn parse_with_diagnostics(input: &str) -> Result<Self, ValidationReport> {
    let prescan = prescan_ir_source(input);
    if prescan
      .iter()
      .any(|d| d.severity == DiagnosticSeverity::Error)
    {
      return Err(ValidationReport::from_diagnostics(prescan));
    }
    Self::parse(input).map_err(|err| {
      let mut diags = prescan;
      diags.push(syntax_error_diagnostic(input, &err));
      ValidationReport::from_diagnostics(diags)
    })
  }

  /// Serializes this document to canonical YAML.
  pub fn to_yaml(&self) -> Result<String, IrError> {
    serde_saphyr::to_string(self).map_err(|err| IrError::YamlSerialize(err.to_string()))
  }

  /// Serializes this document to pretty-printed JSON.
  pub fn to_json_pretty(&self) -> Result<String, IrError> {
    Ok(serde_json::to_string_pretty(self)?)
  }

  /// Serializes this document to compact single-line JSON.
  pub fn to_json_compact(&self) -> Result<String, IrError> {
    Ok(serde_json::to_string(self)?)
  }

  /// Returns the JSON Schema for [`Document`] (`IR v0.1`).
  #[cfg(feature = "schema")]
  #[must_use]
  pub fn json_schema() -> Schema {
    schema_for!(Document)
  }

  /// Returns the pretty-printed JSON Schema string for [`Document`].
  #[cfg(feature = "schema")]
  pub fn json_schema_pretty() -> Result<String, IrError> {
    Ok(serde_json::to_string_pretty(&Self::json_schema())?)
  }

  /// Returns explicit `meta.alt` or synthesizes an accessible description.
  #[must_use]
  pub fn effective_alt(&self) -> String {
    if let Some(alt) = self.meta.alt.as_deref().filter(|s| !s.trim().is_empty()) {
      return alt.to_string();
    }
    match &self.card {
      Card::Single(c) => format!("{} ({} code card)", self.meta.title, c.language),
      Card::Split(c) => format!(
        "{} (split comparison: {} vs {})",
        self.meta.title, c.left.label, c.right.label
      ),
      Card::Diff(c) => format!("{} ({} code diff)", self.meta.title, c.language),
      Card::Sequence(c) => format!(
        "{} ({}-step {} code sequence)",
        self.meta.title,
        c.steps.len(),
        c.language
      ),
    }
  }

  /// Resolves active `overrides` against current annotation IDs and focus label keys,
  /// returning active overrides plus `ORPHAN_OVERRIDE` warnings for stale entries.
  #[must_use]
  pub fn resolve_overrides(&self) -> ResolvedOverrides {
    let valid_annotations = self.card.annotation_ids();
    let valid_focus_keys = self.card.focus_label_keys();

    let mut annotations = BTreeMap::new();
    let mut focus_labels = BTreeMap::new();
    let mut warnings = Vec::new();

    for (key, ov) in &self.overrides.annotations {
      if valid_annotations.contains(key) {
        annotations.insert(key.clone(), ov.clone());
      } else {
        warnings.push(
          Diagnostic::warning(
            DiagnosticCode::OrphanOverride,
            Some(format!("overrides.annotations.{key}")),
            format!("Override targets annotation '{key}', which does not exist in `card`"),
            Some("Run `codecard validate --fix` to remove stale override entries."),
          )
          .with_fixable(true),
        );
      }
    }

    for (key, ov) in &self.overrides.focus_labels {
      if valid_focus_keys.contains(key) {
        focus_labels.insert(key.clone(), ov.clone());
      } else {
        warnings.push(
          Diagnostic::warning(
            DiagnosticCode::OrphanOverride,
            Some(format!("overrides.focus_labels.{key}")),
            format!("Override targets focus label '{key}', which does not exist in `card`"),
            Some("Run `codecard validate --fix` to remove stale override entries."),
          )
          .with_fixable(true),
        );
      }
    }

    ResolvedOverrides {
      annotations,
      focus_labels,
      viewport: self.overrides.viewport.clone(),
      warnings,
    }
  }

  /// Merges incoming `overrides` into `self.overrides`, preserving unrelated entries,
  /// and returns any resulting `ORPHAN_OVERRIDE` warnings.
  pub fn merge_overrides(&mut self, incoming: Overrides) -> Vec<Diagnostic> {
    for (id, ov) in incoming.annotations {
      let entry = self.overrides.annotations.entry(id).or_default();
      entry.dx += ov.dx;
      entry.dy += ov.dy;
      if ov.placement.is_some() {
        entry.placement = ov.placement;
      }
    }
    for (key, ov) in incoming.focus_labels {
      let entry = self.overrides.focus_labels.entry(key).or_default();
      entry.dx += ov.dx;
      entry.dy += ov.dy;
    }
    if incoming.viewport.is_some() {
      self.overrides.viewport = incoming.viewport;
    }
    self.resolve_overrides().warnings
  }

  /// Removes stale entries from `overrides.annotations` and `overrides.focus_labels`,
  /// returning the removed dotted override paths.
  pub fn prune_orphan_overrides(&mut self) -> Vec<String> {
    let valid_annotations = self.card.annotation_ids();
    let valid_focus_keys = self.card.focus_label_keys();
    let mut removed = Vec::new();

    self.overrides.annotations.retain(|key, _| {
      let keep = valid_annotations.contains(key);
      if !keep {
        removed.push(format!("overrides.annotations.{key}"));
      }
      keep
    });
    self.overrides.focus_labels.retain(|key, _| {
      let keep = valid_focus_keys.contains(key);
      if !keep {
        removed.push(format!("overrides.focus_labels.{key}"));
      }
      keep
    });

    removed
  }

  fn check_version(&self) -> Result<(), IrError> {
    if is_supported_ir_version(&self.version) {
      Ok(())
    } else {
      Err(IrError::UnsupportedVersion(self.version.clone()))
    }
  }
}

/// Compact complexity or category pill displayed in the card header (`meta.badges`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MetaBadge {
  pub text: String,
  #[serde(default)]
  pub tone: Tone,
}

/// Document metadata, export filename slug, accessibility description, and forbidden terms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Meta {
  #[serde(default = "default_slug")]
  pub slug: String,
  pub title: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub subtitle: Option<String>,
  /// Optional compact header pills (e.g., `Time O(n)`, `Space O(1)`, `Two Pointers`).
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub badges: Vec<MetaBadge>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub caption: Option<String>,
  /// Optional subtle creator attribution / handle rendered right-aligned below the card frame.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub watermark: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub alt: Option<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub forbidden: Vec<String>,
  /// Explicit opt-out allowing intentional placeholder snippets (`// ...`, `FIXME`, `<YOUR_...>`)
  /// when illustrating stubs rather than executable code.
  #[serde(default, skip_serializing_if = "is_false")]
  pub allow_placeholders: bool,
}

/// Target canvas size presets for PPT, PDF, video, and documentation deliverables.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub enum CanvasPreset {
  #[default]
  #[serde(rename = "auto")]
  Auto,
  #[serde(rename = "ppt-16x9")]
  Ppt16x9,
  #[serde(rename = "ppt-half")]
  PptHalf,
  #[serde(rename = "video-16x9")]
  Video16x9,
  #[serde(rename = "video-9x16")]
  Video9x16,
  #[serde(rename = "social-3x4")]
  Social3x4,
  #[serde(rename = "square")]
  Square,
  #[serde(rename = "a4-print")]
  A4Print,
}

impl CanvasPreset {
  /// Default logical `(width, height)` in px (`None` means content-driven auto sizing).
  #[must_use]
  pub const fn default_dimensions(self) -> (Option<u32>, Option<u32>) {
    match self {
      Self::Auto => (None, None),
      Self::Ppt16x9 => (Some(1280), Some(720)),
      Self::PptHalf => (Some(640), Some(720)),
      Self::Video16x9 => (Some(1920), Some(1080)),
      Self::Video9x16 => (Some(1080), Some(1920)),
      Self::Social3x4 => (Some(1080), Some(1440)),
      Self::Square => (Some(1080), Some(1080)),
      Self::A4Print => (Some(794), None),
    }
  }

  /// Recommended minimum readable font size (px) when `canvas.min_font_size` is omitted.
  #[must_use]
  pub const fn recommended_min_font_size(self) -> f32 {
    match self {
      Self::Auto => 14.0,
      Self::Ppt16x9 => 16.0,
      Self::PptHalf => 15.0,
      Self::Video16x9 => 20.0,
      Self::Video9x16 => 22.0,
      Self::Social3x4 => 20.0,
      Self::Square => 18.0,
      Self::A4Print => 11.5,
    }
  }

  /// Recommended visible code line cap before emitting `EXCESSIVE_DENSITY` warning.
  #[must_use]
  pub const fn recommended_max_lines(self) -> Option<usize> {
    match self {
      Self::Ppt16x9 | Self::PptHalf => Some(22),
      Self::Video16x9 => Some(20),
      Self::Video9x16 => Some(18),
      Self::Social3x4 => Some(20),
      Self::Square => Some(24),
      Self::Auto | Self::A4Print => None,
    }
  }
}

/// Long-line wrapping policy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum WrapMode {
  None,
  #[default]
  Auto,
  Hard,
}

/// Built-in outer gradient wallpaper presets around the code card (`canvas.backdrop`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum BackdropPreset {
  Sunset,
  Ocean,
  Aurora,
  Midnight,
  Peach,
  Slate,
  Mint,
  Lavender,
  Hyper,
  Ember,
}

impl BackdropPreset {
  /// All 10 built-in gradient wallpaper presets in canonical order.
  pub const ALL: &'static [Self] = &[
    Self::Sunset,
    Self::Ocean,
    Self::Aurora,
    Self::Midnight,
    Self::Peach,
    Self::Slate,
    Self::Mint,
    Self::Lavender,
    Self::Hyper,
    Self::Ember,
  ];

  /// Canonical kebab-case IR identifier matching serde serialization.
  #[must_use]
  pub const fn id(self) -> &'static str {
    match self {
      Self::Sunset => "sunset",
      Self::Ocean => "ocean",
      Self::Aurora => "aurora",
      Self::Midnight => "midnight",
      Self::Peach => "peach",
      Self::Slate => "slate",
      Self::Mint => "mint",
      Self::Lavender => "lavender",
      Self::Hyper => "hyper",
      Self::Ember => "ember",
    }
  }

  /// Human-readable display label for CLI listings and Studio pickers.
  #[must_use]
  pub const fn label(self) -> &'static str {
    match self {
      Self::Sunset => "Sunset",
      Self::Ocean => "Ocean",
      Self::Aurora => "Aurora",
      Self::Midnight => "Midnight",
      Self::Peach => "Peach",
      Self::Slate => "Slate",
      Self::Mint => "Mint",
      Self::Lavender => "Lavender",
      Self::Hyper => "Hyper",
      Self::Ember => "Ember",
    }
  }

  /// Parses a backdrop preset ID (case-insensitive, trimmed).
  #[must_use]
  pub fn parse(raw: &str) -> Option<Self> {
    let key = raw.trim().to_ascii_lowercase();
    Self::ALL.iter().copied().find(|preset| preset.id() == key)
  }
}

impl std::fmt::Display for BackdropPreset {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(self.id())
  }
}

impl std::str::FromStr for BackdropPreset {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    Self::parse(s).ok_or_else(|| format!("unknown backdrop preset '{s}'"))
  }
}

/// One color stop inside a custom [`LinearGradientBackdrop`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GradientStop {
  /// Opaque sRGB hex color (`#RRGGBB`).
  pub color: String,
  /// Optional stop position percentage in `0.0..=100.0` (evenly spaced when omitted).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub offset: Option<f32>,
}

/// Custom linear-gradient outer wallpaper (`angle` in CSS degrees: `0` = bottom→top, `135` = top-left→bottom-right).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LinearGradientBackdrop {
  #[serde(default = "default_backdrop_angle")]
  pub angle: f32,
  pub stops: Vec<GradientStop>,
  /// Optional outer canvas corner radius in px (`0.0..=96.0`, defaults to `0.0`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub radius: Option<f32>,
}

const fn default_backdrop_angle() -> f32 {
  135.0
}

/// Outer wallpaper backdrop rendered behind the card (`canvas.backdrop`).
///
/// When present, takes precedence over `canvas.transparent` for outer canvas fill
/// and embeds the card header inside the card surface to preserve WCAG-AA contrast.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(untagged)]
pub enum Backdrop {
  /// Named built-in gradient preset (`sunset`, `ocean`, `aurora`, ...).
  Preset(BackdropPreset),
  /// Custom pure-vector linear gradient (`angle` + 2..=8 `#RRGGBB` `stops`).
  Linear(LinearGradientBackdrop),
}

/// Canvas geometry, transparency, outer backdrop, font readability floor, and wrapping settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CanvasConfig {
  #[serde(default)]
  pub preset: CanvasPreset,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub width: Option<u32>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub height: Option<u32>,
  #[serde(default = "default_padding")]
  pub padding: u32,
  #[serde(default = "default_true")]
  pub transparent: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub backdrop: Option<Backdrop>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub font_size: Option<f32>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub min_font_size: Option<f32>,
  #[serde(default)]
  pub wrap: WrapMode,
  #[serde(default = "default_tab_size")]
  pub tab_size: u8,
}

impl Default for CanvasConfig {
  fn default() -> Self {
    Self {
      preset: CanvasPreset::Auto,
      width: None,
      height: None,
      padding: default_padding(),
      transparent: true,
      backdrop: None,
      font_size: None,
      min_font_size: None,
      wrap: WrapMode::Auto,
      tab_size: default_tab_size(),
    }
  }
}

impl CanvasConfig {
  /// Returns the active minimum readable font size floor (explicit override or preset default).
  #[must_use]
  pub fn effective_min_font_size(&self) -> f32 {
    self
      .min_font_size
      .unwrap_or_else(|| self.preset.recommended_min_font_size())
  }
}

/// Built-in WCAG-AA color theme presets (13 dark + 7 light).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum ThemePreset {
  #[default]
  TokyoNight,
  CatppuccinMocha,
  GithubDark,
  Dracula,
  Nord,
  OneDarkPro,
  MonokaiPro,
  GruvboxDark,
  SolarizedDark,
  RosePine,
  Kanagawa,
  NightOwl,
  VitesseDark,
  GithubLight,
  AcademicPrint,
  CatppuccinLatte,
  RosePineDawn,
  SolarizedLight,
  GruvboxLight,
  VitesseLight,
}

impl ThemePreset {
  /// All 20 built-in theme presets in canonical order (13 dark followed by 7 light).
  pub const ALL: &'static [Self] = &[
    Self::TokyoNight,
    Self::CatppuccinMocha,
    Self::GithubDark,
    Self::Dracula,
    Self::Nord,
    Self::OneDarkPro,
    Self::MonokaiPro,
    Self::GruvboxDark,
    Self::SolarizedDark,
    Self::RosePine,
    Self::Kanagawa,
    Self::NightOwl,
    Self::VitesseDark,
    Self::GithubLight,
    Self::AcademicPrint,
    Self::CatppuccinLatte,
    Self::RosePineDawn,
    Self::SolarizedLight,
    Self::GruvboxLight,
    Self::VitesseLight,
  ];

  /// Canonical kebab-case IR identifier matching serde serialization.
  #[must_use]
  pub const fn id(self) -> &'static str {
    match self {
      Self::TokyoNight => "tokyo-night",
      Self::CatppuccinMocha => "catppuccin-mocha",
      Self::GithubDark => "github-dark",
      Self::Dracula => "dracula",
      Self::Nord => "nord",
      Self::OneDarkPro => "one-dark-pro",
      Self::MonokaiPro => "monokai-pro",
      Self::GruvboxDark => "gruvbox-dark",
      Self::SolarizedDark => "solarized-dark",
      Self::RosePine => "rose-pine",
      Self::Kanagawa => "kanagawa",
      Self::NightOwl => "night-owl",
      Self::VitesseDark => "vitesse-dark",
      Self::GithubLight => "github-light",
      Self::AcademicPrint => "academic-print",
      Self::CatppuccinLatte => "catppuccin-latte",
      Self::RosePineDawn => "rose-pine-dawn",
      Self::SolarizedLight => "solarized-light",
      Self::GruvboxLight => "gruvbox-light",
      Self::VitesseLight => "vitesse-light",
    }
  }

  /// Human-readable display label for CLI listings and Studio pickers.
  #[must_use]
  pub const fn label(self) -> &'static str {
    match self {
      Self::TokyoNight => "Tokyo Night",
      Self::CatppuccinMocha => "Catppuccin Mocha",
      Self::GithubDark => "GitHub Dark",
      Self::Dracula => "Dracula",
      Self::Nord => "Nord",
      Self::OneDarkPro => "One Dark Pro",
      Self::MonokaiPro => "Monokai Pro",
      Self::GruvboxDark => "Gruvbox Dark",
      Self::SolarizedDark => "Solarized Dark",
      Self::RosePine => "Rosé Pine",
      Self::Kanagawa => "Kanagawa",
      Self::NightOwl => "Night Owl",
      Self::VitesseDark => "Vitesse Dark",
      Self::GithubLight => "GitHub Light",
      Self::AcademicPrint => "Academic Print",
      Self::CatppuccinLatte => "Catppuccin Latte",
      Self::RosePineDawn => "Rosé Pine Dawn",
      Self::SolarizedLight => "Solarized Light",
      Self::GruvboxLight => "Gruvbox Light",
      Self::VitesseLight => "Vitesse Light",
    }
  }

  /// Parses a theme preset ID (case-insensitive, trimmed).
  #[must_use]
  pub fn parse(raw: &str) -> Option<Self> {
    let key = raw.trim().to_ascii_lowercase();
    Self::ALL.iter().copied().find(|preset| preset.id() == key)
  }

  /// Returns `true` for light/print themes that require higher dimmed-line opacity floors.
  #[must_use]
  pub const fn is_light(self) -> bool {
    matches!(
      self,
      Self::GithubLight
        | Self::AcademicPrint
        | Self::CatppuccinLatte
        | Self::RosePineDawn
        | Self::SolarizedLight
        | Self::GruvboxLight
        | Self::VitesseLight
    )
  }

  /// Default dimmed-line opacity when `focus.dim_opacity` is omitted.
  #[must_use]
  pub const fn default_dim_opacity(self) -> f32 {
    match self {
      Self::TokyoNight | Self::NightOwl | Self::VitesseDark | Self::RosePine => 0.38,
      Self::CatppuccinMocha | Self::GithubDark | Self::Dracula | Self::Kanagawa => 0.40,
      Self::OneDarkPro | Self::MonokaiPro | Self::GruvboxDark | Self::SolarizedDark => 0.42,
      Self::Nord => 0.45,
      Self::GithubLight | Self::VitesseLight => 0.58,
      Self::AcademicPrint | Self::GruvboxLight => 0.60,
      Self::CatppuccinLatte | Self::RosePineDawn | Self::SolarizedLight => 0.62,
    }
  }
}

impl std::fmt::Display for ThemePreset {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(self.id())
  }
}

impl std::str::FromStr for ThemePreset {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    Self::parse(s).ok_or_else(|| format!("unknown theme preset '{s}'"))
  }
}

/// Window header chrome style around the code card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum ChromeStyle {
  #[default]
  Macos,
  Tabs,
  Minimal,
  Terminal,
  None,
}

/// Card elevation shadow strategy (`layered` is pure-vector PDF-safe default).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum ShadowStyle {
  #[default]
  Layered,
  Blur,
  None,
}

/// Theme configuration and whitelisted color token overrides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ThemeConfig {
  #[serde(default)]
  pub preset: ThemePreset,
  #[serde(default)]
  pub chrome: ChromeStyle,
  #[serde(default)]
  pub shadow: ShadowStyle,
  #[serde(default = "default_true")]
  pub line_numbers: bool,
  #[serde(default = "default_true")]
  pub ligatures: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub font_family: Option<String>,
  #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
  pub tokens: BTreeMap<String, String>,
}

impl Default for ThemeConfig {
  fn default() -> Self {
    Self {
      preset: ThemePreset::TokyoNight,
      chrome: ChromeStyle::Macos,
      shadow: ShadowStyle::Layered,
      line_numbers: true,
      ligatures: true,
      font_family: None,
      tokens: BTreeMap::new(),
    }
  }
}

/// Semantic accent tone shared across focus bands, badges, split headers, and annotations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Tone {
  #[default]
  Accent,
  Info,
  Warning,
  Danger,
  Success,
}

/// Semantic content range anchor (`start_match` to `end_match`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AnchorRange {
  pub start_match: String,
  pub end_match: String,
  /// Optional explicit 1-based occurrence for `start_match` (`None` requires unique match in `--strict`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub start_occurrence: Option<usize>,
  /// Optional explicit 1-based occurrence for `end_match` (`None` requires unique match after start in `--strict`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub end_occurrence: Option<usize>,
}

/// Line-number or content-substring anchor that eliminates AI line-counting drift.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(untagged, deny_unknown_fields)]
pub enum Anchor {
  /// Single 1-based display line number (offset by `line_start`).
  Line { line: u32 },
  /// Inclusive `[start, end]` 1-based display line interval.
  Lines { lines: [u32; 2] },
  /// Content substring match (`occurrence` is optional 1-based; omit for unique matches, set explicitly to disambiguate).
  Match {
    #[serde(rename = "match")]
    pattern: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    occurrence: Option<usize>,
  },
  /// Content range spanning from `start_match` line to `end_match` line.
  Range { range: AnchorRange },
}

/// Visual emphasis mode for highlighted single/multi/disjoint code lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum FocusMode {
  #[default]
  Spotlight,
  Band,
  Box,
  Popout,
}

/// One emphasized line or line-group inside a [`FocusSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FocusItem {
  pub target: Anchor,
  #[serde(default)]
  pub tone: Tone,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub badge: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
}

/// Line-level emphasis specification supporting single, contiguous, and disjoint groups.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FocusSpec {
  #[serde(default)]
  pub mode: FocusMode,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub dim_opacity: Option<f32>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub context_lines: Option<u16>,
  pub items: Vec<FocusItem>,
}

/// Manual line-level diff marker kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum DiffMarkKind {
  Added,
  Removed,
  Modified,
}

/// Explicit line-level diff marker attached to a `single`, `split`, or `sequence` step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DiffMark {
  pub target: Anchor,
  pub kind: DiffMarkKind,
}

/// Explicit collapsed line block with optional custom summary label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FoldRange {
  pub target: Anchor,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
}

/// Placement policy for inline token annotations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AnnotationPlacement {
  #[default]
  Auto,
  Below,
  Right,
}

/// Inline token-level annotation callout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Annotation {
  pub id: String,
  pub target: Anchor,
  #[serde(default)]
  pub tone: Tone,
  pub label: String,
  #[serde(default)]
  pub placement: AnnotationPlacement,
}

/// Declarative execution-trace value bubble (`Live Value Lens`) anchored to a code line,
/// rendered as a high-contrast pill at line end (or folded neatly below long lines).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ValueLens {
  pub target: Anchor,
  pub text: String,
  #[serde(default = "default_value_tone")]
  pub tone: Tone,
  /// Highlights freshly mutated runtime state with an indicator dot and animation pulse ring.
  #[serde(default, skip_serializing_if = "is_false")]
  pub changed: bool,
}

/// Dock placement policy for the declarative data-structure visual panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum VisualPlacement {
  /// Automatically dock `right` on wide landscape canvases when room permits,
  /// otherwise fall back to `bottom` so code stays >= `min_font_size`.
  #[default]
  Auto,
  Bottom,
  Right,
}

/// Side of an array or linked-list row where a pointer badge attaches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum PointerPosition {
  #[default]
  Top,
  Bottom,
}

/// Named pointer (e.g., `L`, `R`, `mid`, `curr`) targeting an element index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VisualPointer {
  pub name: String,
  pub index: usize,
  #[serde(default)]
  pub tone: Tone,
  #[serde(default)]
  pub position: PointerPosition,
}

/// Contiguous highlighted index window `[start, end]` on an array widget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VisualRange {
  pub start: usize,
  pub end: usize,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
  #[serde(default)]
  pub tone: Tone,
}

/// Per-cell visual emphasis on an array or linked-list element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VisualCellHighlight {
  pub index: usize,
  #[serde(default)]
  pub tone: Tone,
  /// Renders an active mutation pulse ring / highlight indicator.
  #[serde(default, skip_serializing_if = "is_false")]
  pub changed: bool,
  /// Mutes eliminated / out-of-window elements (e.g., discarded binary search half).
  #[serde(default, skip_serializing_if = "is_false")]
  pub dimmed: bool,
}

/// 0-based `(row, col)` coordinate in a 2D DP / grid matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MatrixCoord {
  pub row: usize,
  pub col: usize,
}

/// Per-cell visual emphasis inside a 2D matrix widget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MatrixCellHighlight {
  pub row: usize,
  pub col: usize,
  #[serde(default)]
  pub tone: Tone,
  #[serde(default, skip_serializing_if = "is_false")]
  pub changed: bool,
  #[serde(default, skip_serializing_if = "is_false")]
  pub dimmed: bool,
}

/// Single key-value entry in a hash map / frequency table visual widget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MapEntry {
  pub key: String,
  pub value: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tone: Option<Tone>,
  #[serde(default, skip_serializing_if = "is_false")]
  pub changed: bool,
  #[serde(default, skip_serializing_if = "is_false")]
  pub dimmed: bool,
}

/// 1D indexed array widget with optional indices, stacked pointers, ranges, and highlights.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VisualArray {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
  pub values: Vec<String>,
  #[serde(default = "default_true")]
  pub show_indices: bool,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub pointers: Vec<VisualPointer>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub ranges: Vec<VisualRange>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub highlights: Vec<VisualCellHighlight>,
}

/// 2D DP / grid matrix widget with optional headers, active cell, and source dependency arrows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VisualMatrix {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
  pub rows: Vec<Vec<String>>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub row_headers: Vec<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub col_headers: Vec<String>,
  /// Currently computed target cell (drawn with active border + pulse ring).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub active: Option<MatrixCoord>,
  /// Dependency source cells feeding into `active` (drawn with subtle highlight + vector arrows).
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub sources: Vec<MatrixCoord>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub highlights: Vec<MatrixCellHighlight>,
  #[serde(default)]
  pub tone: Tone,
}

/// LIFO stack strip with explicit `TOP` marker (last item is top of stack).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VisualStack {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
  pub items: Vec<String>,
  #[serde(default)]
  pub tone: Tone,
  /// Marks the top element as freshly pushed / mutated.
  #[serde(default, skip_serializing_if = "is_false")]
  pub changed_top: bool,
}

/// FIFO queue / deque strip with explicit `FRONT` and `BACK` markers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VisualQueue {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
  pub items: Vec<String>,
  #[serde(default)]
  pub tone: Tone,
  #[serde(default, skip_serializing_if = "is_false")]
  pub changed_front: bool,
  #[serde(default, skip_serializing_if = "is_false")]
  pub changed_back: bool,
}

/// Key-value hash map / frequency table capsule grid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VisualMap {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
  pub entries: Vec<MapEntry>,
}

/// Singly linked list nodes connected by `->` arrows with optional pointers and trailing `null`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VisualList {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
  pub nodes: Vec<String>,
  #[serde(default = "default_true")]
  pub show_null: bool,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub pointers: Vec<VisualPointer>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub highlights: Vec<VisualCellHighlight>,
}

/// Deterministic level-order binary tree / binary heap widget (`nodes.len() <= 15`, max depth 4).
///
/// Uses heap-indexed level-order slots: parent of slot `i > 0` is `(i - 1) / 2`.
/// `None` (`null` in YAML/JSON) omits absent children cleanly so sparse BSTs and complete
/// binary heaps share one deterministic O(1) coordinate model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VisualTree {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
  pub nodes: Vec<Option<String>>,
  /// Render 0-based level-order heap indices beneath each node.
  #[serde(default, skip_serializing_if = "is_false")]
  pub show_indices: bool,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub pointers: Vec<VisualPointer>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub highlights: Vec<VisualCellHighlight>,
  /// Child slot indices `c` (`c > 0`) whose parent-child edge `(c - 1) / 2 -> c` is highlighted.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub active_edges: Vec<usize>,
  #[serde(default)]
  pub tone: Tone,
}

/// Deterministic node placement mode for [`VisualGraph`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum GraphLayoutMode {
  #[default]
  Circle,
  Grid,
  Coords,
}

/// One node in a small teaching [`VisualGraph`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GraphNode {
  pub id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
  /// Optional compact distance / state badge (e.g., `d=4`, `d=∞`, `in=0`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub badge: Option<String>,
  /// Normalized horizontal coordinate in `0.0..=1.0` (required when `layout == "coords"`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub x: Option<f32>,
  /// Normalized vertical coordinate in `0.0..=1.0` (required when `layout == "coords"`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub y: Option<f32>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tone: Option<Tone>,
  #[serde(default, skip_serializing_if = "is_false")]
  pub changed: bool,
  #[serde(default, skip_serializing_if = "is_false")]
  pub dimmed: bool,
}

/// One directed or undirected edge in [`VisualGraph`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GraphEdge {
  pub from: String,
  pub to: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub weight: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tone: Option<Tone>,
  #[serde(default, skip_serializing_if = "is_false")]
  pub active: bool,
  #[serde(default, skip_serializing_if = "is_false")]
  pub dimmed: bool,
}

/// Named pointer pill targeting a node `id` inside [`VisualGraph`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GraphPointer {
  pub name: String,
  pub node: String,
  #[serde(default)]
  pub tone: Tone,
}

/// Deterministic small teaching graph widget (`<= 10` nodes, `<= 20` edges).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VisualGraph {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
  #[serde(default)]
  pub layout: GraphLayoutMode,
  #[serde(default = "default_true")]
  pub directed: bool,
  pub nodes: Vec<GraphNode>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub edges: Vec<GraphEdge>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub pointers: Vec<GraphPointer>,
}

/// One deterministic pure-vector data-structure widget inside [`VisualPanel`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VisualWidget {
  Array(VisualArray),
  Matrix(VisualMatrix),
  Stack(VisualStack),
  Queue(VisualQueue),
  Map(VisualMap),
  List(VisualList),
  Tree(VisualTree),
  Graph(VisualGraph),
}

impl VisualWidget {
  /// Returns the canonical snake_case widget kind name.
  #[must_use]
  pub const fn kind_str(&self) -> &'static str {
    match self {
      Self::Array(_) => "array",
      Self::Matrix(_) => "matrix",
      Self::Stack(_) => "stack",
      Self::Queue(_) => "queue",
      Self::Map(_) => "map",
      Self::List(_) => "list",
      Self::Tree(_) => "tree",
      Self::Graph(_) => "graph",
    }
  }
}

/// Declarative pure-vector algorithm state panel rendered alongside code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VisualPanel {
  #[serde(default)]
  pub placement: VisualPlacement,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub title: Option<String>,
  /// Optional invariant / step explanation banner inside the visual dock.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub note: Option<String>,
  pub items: Vec<VisualWidget>,
}

/// Optional bottom terminal output dock attached to a card or sequence step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TerminalDock {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub command: Option<String>,
  pub output: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub exit_code: Option<i32>,
  #[serde(default = "default_true")]
  pub ansi: bool,
}

/// Semantic card payload discriminated by `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Card {
  Single(SingleCard),
  Split(Box<SplitCard>),
  Diff(DiffCard),
  Sequence(SequenceCard),
}

impl Card {
  /// Returns the canonical snake_case card kind name.
  #[must_use]
  pub const fn kind_str(&self) -> &'static str {
    match self {
      Self::Single(_) => "single",
      Self::Split(_) => "split",
      Self::Diff(_) => "diff",
      Self::Sequence(_) => "sequence",
    }
  }

  /// Collects all valid annotation IDs across this card.
  #[must_use]
  pub fn annotation_ids(&self) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    match self {
      Self::Single(c) => {
        for ann in &c.annotations {
          ids.insert(ann.id.clone());
        }
      }
      Self::Split(c) => {
        for ann in &c.left.annotations {
          ids.insert(ann.id.clone());
        }
        for ann in &c.right.annotations {
          ids.insert(ann.id.clone());
        }
      }
      Self::Diff(c) => {
        for ann in &c.annotations {
          ids.insert(ann.id.clone());
        }
      }
      Self::Sequence(c) => {
        for step in &c.steps {
          for ann in &step.annotations {
            ids.insert(ann.id.clone());
          }
        }
      }
    }
    ids
  }

  /// Collects all valid `overrides.focus_labels` keys across this card.
  ///
  /// Accepts each focus item's `badge` (if present), `"item:<index>"`, and scoped
  /// keys (`"left:<key>"` / `"right:<key>"` for split; `"<step_id>:<key>"` for sequence).
  #[must_use]
  pub fn focus_label_keys(&self) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    match self {
      Self::Single(c) => collect_focus_keys(c.focus.as_ref(), None, &mut keys),
      Self::Split(c) => {
        collect_focus_keys(c.left.focus.as_ref(), Some("left"), &mut keys);
        collect_focus_keys(c.right.focus.as_ref(), Some("right"), &mut keys);
      }
      Self::Diff(c) => collect_focus_keys(c.focus.as_ref(), None, &mut keys),
      Self::Sequence(c) => {
        for step in &c.steps {
          collect_focus_keys(step.focus.as_ref(), Some(&step.id), &mut keys);
        }
      }
    }
    keys
  }
}

fn collect_focus_keys(focus: Option<&FocusSpec>, scope: Option<&str>, out: &mut BTreeSet<String>) {
  let Some(spec) = focus else {
    return;
  };
  for (idx, item) in spec.items.iter().enumerate() {
    let index_key = format!("item:{idx}");
    out.insert(index_key.clone());
    if let Some(prefix) = scope {
      out.insert(format!("{prefix}:{index_key}"));
    }
    if let Some(badge) = item.badge.as_deref().filter(|b| !b.is_empty()) {
      out.insert(badge.to_string());
      if let Some(prefix) = scope {
        out.insert(format!("{prefix}:{badge}"));
      }
    }
  }
}

/// Single code card (`kind: "single"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SingleCard {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub filename: Option<String>,
  pub language: String,
  #[serde(default = "default_line_start")]
  pub line_start: u32,
  pub code: String,
  /// Optional debugger-style execution pointer (`▶`) anchored to the active line.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cursor: Option<Anchor>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub focus: Option<FocusSpec>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub diff: Vec<DiffMark>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub fold: Vec<FoldRange>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub annotations: Vec<Annotation>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub values: Vec<ValueLens>,
  /// Optional declarative algorithm data-structure visual dock.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub visual: Option<VisualPanel>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub terminal: Option<TerminalDock>,
}

/// Direction of a two-pane `split` card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum SplitLayout {
  #[default]
  Horizontal,
  Vertical,
}

/// One pane inside a [`SplitCard`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CodePane {
  pub label: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tone: Option<Tone>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub filename: Option<String>,
  pub language: String,
  #[serde(default = "default_line_start")]
  pub line_start: u32,
  pub code: String,
  /// Optional debugger-style execution pointer (`▶`) anchored to the active line.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cursor: Option<Anchor>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub focus: Option<FocusSpec>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub diff: Vec<DiffMark>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub fold: Vec<FoldRange>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub annotations: Vec<Annotation>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub values: Vec<ValueLens>,
}

/// Two-pane comparison card (`kind: "split"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SplitCard {
  #[serde(default)]
  pub layout: SplitLayout,
  #[serde(default = "default_split_ratio")]
  pub ratio: f32,
  pub left: CodePane,
  pub right: CodePane,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub terminal: Option<TerminalDock>,
}

/// Visual presentation of a semantic diff card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum DiffView {
  Unified,
  #[default]
  WordInline,
}

/// Semantic Myers line + intraline word diff card (`kind: "diff"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DiffCard {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub filename: Option<String>,
  pub language: String,
  #[serde(default = "default_line_start")]
  pub line_start: u32,
  #[serde(default)]
  pub view: DiffView,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub before: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub after: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub patch: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub focus: Option<FocusSpec>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub annotations: Vec<Annotation>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub terminal: Option<TerminalDock>,
}

/// Transition animation kind between two sequence steps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum TransitionKind {
  #[default]
  MagicMove,
  Fade,
  Typewriter,
  Cut,
}

/// Camera framing behavior during a sequence step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum CameraMode {
  #[default]
  Fit,
  FocusZoom,
}

/// Optional camera directive for a sequence step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CameraSpec {
  #[serde(default)]
  pub mode: CameraMode,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub zoom: Option<f32>,
}

/// Optional typographic cover slide for a [`SequenceStep`] (e.g., social carousel slide 1
/// or video chapter title card), sharing the deck's canvas, gradient backdrop, theme, and
/// creator watermark.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CoverSpec {
  /// Optional short series kicker / category pill above the hero headline.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub eyebrow: Option<String>,
  /// Hero headline rendered in bold wrapped display typography.
  pub title: String,
  /// Optional supporting deck / summary below the hero headline.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub subtitle: Option<String>,
  /// Optional topic pills rendered below the subtitle (auto-wrapped into rows).
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub tags: Vec<String>,
  /// Accent tone applied to the cover's top bar, eyebrow pill, and divider rule.
  #[serde(default)]
  pub tone: Tone,
}

/// One narrative step in a multi-step [`SequenceCard`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SequenceStep {
  pub id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub title: Option<String>,
  /// Optional spoken narration script for this step (drives auto-pacing, `.srt` export,
  /// `--burn-subtitles`, and optional external `--tts-cmd` voiceover synthesis).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub narration: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub at: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub duration_ms: Option<u32>,
  #[serde(default)]
  pub transition: TransitionKind,
  #[serde(default = "default_transition_ms")]
  pub transition_ms: u32,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub camera: Option<CameraSpec>,
  /// Optional typographic cover slide specification (replaces the code pane on this step).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cover: Option<CoverSpec>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub code: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub filename: Option<String>,
  /// Optional per-step syntax language override (inherited by subsequent steps).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub language: Option<String>,
  /// Optional debugger-style execution pointer (`▶`) anchored to the active line.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cursor: Option<Anchor>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub focus: Option<FocusSpec>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub diff: Vec<DiffMark>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub fold: Vec<FoldRange>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub annotations: Vec<Annotation>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub values: Vec<ValueLens>,
  /// Optional declarative algorithm data-structure visual dock.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub visual: Option<VisualPanel>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub terminal: Option<TerminalDock>,
}

/// Multi-step storyboard card powering progressive PPTX slides, social carousels, and
/// transparent videos.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SequenceCard {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub filename: Option<String>,
  pub language: String,
  #[serde(default = "default_line_start")]
  pub line_start: u32,
  #[serde(default = "default_fps")]
  pub fps: u16,
  /// Render a collision-free slide/step progress capsule (e.g., `02 / 06`) on every step.
  #[serde(default, skip_serializing_if = "is_false")]
  pub progress_badge: bool,
  pub steps: Vec<SequenceStep>,
}

impl SequenceCard {
  /// Resolves the effective code string for `step_index`, inheriting from the nearest
  /// preceding step when `step.code` is `None`.
  #[must_use]
  pub fn resolved_code(&self, step_index: usize) -> Option<&str> {
    if step_index >= self.steps.len() {
      return None;
    }
    for idx in (0..=step_index).rev() {
      if let Some(code) = self.steps[idx].code.as_deref() {
        return Some(code);
      }
    }
    None
  }

  /// Resolves the effective filename for `step_index`, falling back to `self.filename`.
  #[must_use]
  pub fn resolved_filename(&self, step_index: usize) -> Option<&str> {
    if step_index >= self.steps.len() {
      return None;
    }
    for idx in (0..=step_index).rev() {
      if let Some(name) = self.steps[idx].filename.as_deref() {
        return Some(name);
      }
    }
    self.filename.as_deref()
  }

  /// Resolves the effective syntax language for `step_index`, inheriting from the nearest
  /// preceding step when `step.language` is `None` and falling back to `self.language`.
  #[must_use]
  pub fn resolved_language(&self, step_index: usize) -> &str {
    if step_index < self.steps.len() {
      for idx in (0..=step_index).rev() {
        if let Some(lang) = self.steps[idx]
          .language
          .as_deref()
          .map(str::trim)
          .filter(|s| !s.is_empty())
        {
          return lang;
        }
      }
    }
    self.language.as_str()
  }

  /// Collects all unique non-empty filenames across non-cover steps in first-seen order
  /// (used to render multi-file IDE tab bars automatically or under `chrome: "tabs"`).
  #[must_use]
  pub fn unique_filenames(&self) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for idx in 0..self.steps.len() {
      if self.steps[idx].cover.is_some() {
        continue;
      }
      if let Some(name) = self
        .resolved_filename(idx)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && seen.insert(name.to_string())
      {
        out.push(name.to_string());
      }
    }
    out
  }
}

/// Relative offset override for a focus label.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct OffsetOverride {
  #[serde(default)]
  pub dx: f32,
  #[serde(default)]
  pub dy: f32,
}

/// Relative offset and optional placement override for an inline annotation callout.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AnnotationOverride {
  #[serde(default)]
  pub dx: f32,
  #[serde(default)]
  pub dy: f32,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub placement: Option<AnnotationPlacement>,
}

/// Desktop Studio viewport state (ignored during CLI/MCP export).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ViewportOverride {
  #[serde(default = "default_zoom")]
  pub zoom: f32,
  #[serde(default)]
  pub pan_x: f32,
  #[serde(default)]
  pub pan_y: f32,
}

impl Default for ViewportOverride {
  fn default() -> Self {
    Self {
      zoom: default_zoom(),
      pan_x: 0.0,
      pan_y: 0.0,
    }
  }
}

/// Optional manual adjustment layer decoupled from semantic card declarations.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Overrides {
  #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
  pub annotations: BTreeMap<String, AnnotationOverride>,
  #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
  pub focus_labels: BTreeMap<String, OffsetOverride>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub viewport: Option<ViewportOverride>,
}

impl Overrides {
  /// Returns `true` when no annotation, focus-label, or viewport overrides are present.
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.annotations.is_empty() && self.focus_labels.is_empty() && self.viewport.is_none()
  }
}

/// Active overrides resolved against the current `card`, plus `ORPHAN_OVERRIDE` warnings.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedOverrides {
  pub annotations: BTreeMap<String, AnnotationOverride>,
  pub focus_labels: BTreeMap<String, OffsetOverride>,
  pub viewport: Option<ViewportOverride>,
  pub warnings: Vec<Diagnostic>,
}

fn default_slug() -> String {
  "code-card".to_string()
}

const fn default_padding() -> u32 {
  32
}

const fn default_true() -> bool {
  true
}

const fn is_false(value: &bool) -> bool {
  !*value
}

const fn default_value_tone() -> Tone {
  Tone::Info
}

const fn default_tab_size() -> u8 {
  2
}

const fn default_line_start() -> u32 {
  1
}

const fn default_split_ratio() -> f32 {
  0.5
}

const fn default_transition_ms() -> u32 {
  650
}

const fn default_fps() -> u16 {
  30
}

const fn default_zoom() -> f32 {
  1.0
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::diagnostics::DiagnosticSeverity;

  const FIXTURE_PPT: &str = include_str!("../../../../fixtures/ppt-tokio-mutex.codecard.yaml");
  const FIXTURE_PDF: &str = include_str!("../../../../fixtures/pdf-lock-comparison.codecard.yaml");
  const FIXTURE_DIFF: &str =
    include_str!("../../../../fixtures/diff-auth-constant-time.codecard.yaml");
  const FIXTURE_VIDEO: &str =
    include_str!("../../../../fixtures/video-auth-refactor.codecard.json");

  #[test]
  fn all_four_golden_fixtures_round_trip_losslessly_across_yaml_and_json() {
    let cases = [
      ("ppt", FIXTURE_PPT, "single"),
      ("pdf", FIXTURE_PDF, "split"),
      ("diff", FIXTURE_DIFF, "diff"),
      ("video", FIXTURE_VIDEO, "sequence"),
    ];

    for (name, raw, expected_kind) in cases {
      let doc = Document::parse(raw).unwrap_or_else(|e| panic!("failed to parse {name}: {e}"));
      assert_eq!(doc.version, crate::IR_VERSION);
      assert_eq!(doc.card.kind_str(), expected_kind);

      let json = doc
        .to_json_pretty()
        .unwrap_or_else(|e| panic!("json serialize failed for {name}: {e}"));
      let from_json = Document::from_json(&json)
        .unwrap_or_else(|e| panic!("json reparse failed for {name}: {e}"));
      assert_eq!(from_json, doc, "{name} JSON round-trip mismatch");

      let yaml = doc
        .to_yaml()
        .unwrap_or_else(|e| panic!("yaml serialize failed for {name}: {e}"));
      let from_yaml = Document::from_yaml(&yaml)
        .unwrap_or_else(|e| panic!("yaml reparse failed for {name}: {e}"));
      assert_eq!(from_yaml, doc, "{name} YAML round-trip mismatch");
    }
  }

  #[test]
  fn sequence_fixture_inherits_code_when_step_omits_code() {
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse video fixture");
    let Card::Sequence(seq) = &doc.card else {
      panic!("expected sequence card");
    };
    assert_eq!(seq.steps.len(), 3);
    assert!(seq.steps[2].code.is_none());
    let step2_code = seq.resolved_code(2).expect("step 2 inherits step 1 code");
    assert!(step2_code.contains("ConstantTimeEq"));
    assert_eq!(seq.resolved_filename(2), Some("src/auth.rs"));
  }

  #[test]
  fn unknown_field_in_yaml_reports_line_column_and_did_you_mean() {
    let bad_yaml = r#"version: "0.1"
meta:
  title: "Test"
card:
  kind: "single"
  lang: "rust"
  code: "fn main() {}"
"#;
    let report = Document::parse_with_diagnostics(bad_yaml).expect_err("must reject unknown field");
    assert!(!report.ok);
    assert_eq!(report.error_count, 1);
    let diag = &report.diagnostics[0];
    assert_eq!(diag.code, DiagnosticCode::IrSchemaError);
    assert_eq!(diag.severity, DiagnosticSeverity::Error);
    assert!(
      diag.line.is_some(),
      "expected 1-based line number: {diag:?}"
    );
    let suggestion = diag.suggestion.as_deref().unwrap_or("");
    assert!(
      suggestion.contains("Did you mean \"language\""),
      "expected Did you mean 'language', got: {suggestion}"
    );
  }

  #[test]
  fn unknown_field_in_json_reports_line_column_and_typo_suggestion() {
    let bad_json = r#"{
  "version": "0.1",
  "meta": { "title": "Typo" },
  "theme": { "presst": "tokyo-night" },
  "card": { "kind": "single", "language": "rust", "code": "fn a() {}" }
}"#;
    let report = Document::parse_with_diagnostics(bad_json).expect_err("must reject typo");
    let diag = &report.diagnostics[0];
    assert_eq!(diag.code, DiagnosticCode::IrSchemaError);
    assert_eq!(diag.line, Some(4));
    assert!(diag.column.is_some());
    assert!(
      diag
        .suggestion
        .as_deref()
        .unwrap_or("")
        .contains("Did you mean \"preset\""),
      "got {:?}",
      diag.suggestion
    );
  }

  #[test]
  fn invalid_anchor_reports_helpful_four_form_suggestion() {
    let bad = r#"version: "0.1"
meta:
  title: "Bad Anchor"
card:
  kind: "single"
  language: "rust"
  code: "fn main() {}"
  focus:
    items:
      - target:
          line_num: 1
"#;
    let report = Document::parse_with_diagnostics(bad).expect_err("must reject bad anchor");
    let suggestion = report.diagnostics[0].suggestion.as_deref().unwrap_or("");
    assert!(
      suggestion.contains("start_match"),
      "expected Anchor guidance, got: {suggestion}"
    );
  }

  #[test]
  fn unsupported_version_returns_ir_schema_error() {
    let bad = r#"version: "9.9"
meta:
  title: "Future"
card:
  kind: "single"
  language: "rust"
  code: "fn main() {}"
"#;
    let report = Document::parse_with_diagnostics(bad).expect_err("must reject version 9.9");
    assert_eq!(report.diagnostics[0].code, DiagnosticCode::IrSchemaError);
    assert_eq!(report.diagnostics[0].path.as_deref(), Some("version"));
  }

  #[test]
  fn overrides_merge_detect_orphans_and_prune_safely() {
    let mut doc = Document::parse(FIXTURE_PPT).expect("parse ppt fixture");
    let mut incoming = Overrides::default();
    incoming.annotations.insert(
      "snapshot_copy".to_string(),
      AnnotationOverride {
        dx: 10.0,
        dy: -4.0,
        placement: Some(AnnotationPlacement::Right),
      },
    );
    incoming.annotations.insert(
      "deleted_ann".to_string(),
      AnnotationOverride {
        dx: 2.0,
        dy: 3.0,
        placement: None,
      },
    );
    incoming
      .focus_labels
      .insert("1".to_string(), OffsetOverride { dx: 0.0, dy: 6.0 });
    incoming.focus_labels.insert(
      "ghost_badge".to_string(),
      OffsetOverride { dx: 1.0, dy: 1.0 },
    );

    let warnings = doc.merge_overrides(incoming);
    assert_eq!(warnings.len(), 2);
    assert!(
      warnings
        .iter()
        .all(|w| w.code == DiagnosticCode::OrphanOverride && w.fixable)
    );

    // Merging a second delta accumulates offsets on valid keys without clobbering.
    let mut delta = Overrides::default();
    delta.annotations.insert(
      "snapshot_copy".to_string(),
      AnnotationOverride {
        dx: 5.0,
        dy: 1.0,
        placement: None,
      },
    );
    let _ = doc.merge_overrides(delta);
    let active = doc.resolve_overrides();
    let ann = active
      .annotations
      .get("snapshot_copy")
      .expect("active annotation");
    assert_eq!(ann.dx, 15.0);
    assert_eq!(ann.dy, -3.0);
    assert_eq!(ann.placement, Some(AnnotationPlacement::Right));
    assert!(active.focus_labels.contains_key("1"));

    // Pruning deletes only stale entries and preserves valid ones.
    let removed = doc.prune_orphan_overrides();
    assert_eq!(
      removed,
      vec![
        "overrides.annotations.deleted_ann".to_string(),
        "overrides.focus_labels.ghost_badge".to_string()
      ]
    );
    assert!(doc.resolve_overrides().warnings.is_empty());
    assert!(doc.overrides.annotations.contains_key("snapshot_copy"));
    assert!(doc.overrides.focus_labels.contains_key("1"));
  }

  #[test]
  fn invalid_enum_variant_suggests_closest_option() {
    let bad = r#"version: "0.1"
meta:
  title: "Mode typo"
card:
  kind: "single"
  language: "rust"
  code: "fn main() {}"
  focus:
    mode: "spotligh"
    items:
      - target: { line: 1 }
"#;
    let report = Document::parse_with_diagnostics(bad).expect_err("must reject bad focus mode");
    let diag = &report.diagnostics[0];
    assert_eq!(diag.code, DiagnosticCode::IrSchemaError);
    assert!(
      diag
        .suggestion
        .as_deref()
        .unwrap_or("")
        .contains("Did you mean \"spotlight\""),
      "got: {:?}",
      diag.suggestion
    );
  }

  #[cfg(feature = "schema")]
  #[test]
  fn document_json_schema_exports_cleanly() {
    let schema_json = Document::json_schema_pretty().expect("generate IR schema");
    let parsed: serde_json::Value = serde_json::from_str(&schema_json).expect("valid JSON schema");
    assert!(parsed["properties"]["version"].is_object());
    assert!(parsed["properties"]["meta"].is_object());
    assert!(parsed["properties"]["canvas"].is_object());
    assert!(parsed["properties"]["theme"].is_object());
    assert!(parsed["properties"]["card"].is_object());
    assert!(schema_json.contains("ppt-16x9"));
    assert!(schema_json.contains("video-16x9"));
    assert!(schema_json.contains("social-3x4"));
    assert!(schema_json.contains("progress_badge"));
    assert!(schema_json.contains("CoverSpec"));
    assert!(schema_json.contains("ValueLens"));
    assert!(schema_json.contains("MetaBadge"));
    assert!(schema_json.contains("VisualPanel"));
    assert!(schema_json.contains("VisualWidget"));
    assert!(schema_json.contains("\"show_indices\""));
    assert!(schema_json.contains("\"row_headers\""));
    assert!(schema_json.contains("\"changed_top\""));
    assert!(schema_json.contains("\"changed_front\""));
    assert!(schema_json.contains("\"entries\""));
    assert!(schema_json.contains("\"show_null\""));
    assert!(schema_json.contains("\"cursor\""));
    assert!(schema_json.contains("\"tabs\""));
    assert!(schema_json.contains("a4-print"));
    for &preset in ThemePreset::ALL {
      assert!(
        schema_json.contains(&format!("\"{}\"", preset.id())),
        "JSON Schema missing theme preset '{}'",
        preset.id()
      );
    }
    for &backdrop in BackdropPreset::ALL {
      assert!(
        schema_json.contains(&format!("\"{}\"", backdrop.id())),
        "JSON Schema missing backdrop preset '{}'",
        backdrop.id()
      );
    }
  }

  #[test]
  fn backdrop_preset_and_custom_linear_gradient_roundtrip_yaml_and_json() {
    let yaml_preset = r#"version: "0.1"
meta:
  title: "Preset Backdrop"
canvas:
  preset: "square"
  backdrop: "sunset"
card:
  kind: "single"
  language: "rust"
  code: "fn main() {}"
"#;
    let doc = Document::from_yaml(yaml_preset).expect("parse preset backdrop");
    assert_eq!(
      doc.canvas.backdrop,
      Some(Backdrop::Preset(BackdropPreset::Sunset))
    );
    let rt_json = Document::from_json(&doc.to_json_pretty().expect("json")).expect("parse json");
    let rt_yaml = Document::from_yaml(&rt_json.to_yaml().expect("yaml")).expect("parse yaml");
    assert_eq!(doc, rt_yaml);

    let yaml_custom = r##"version: "0.1"
meta:
  title: "Custom Gradient"
canvas:
  preset: "ppt-16x9"
  backdrop:
    angle: 120
    radius: 20
    stops:
      - color: "#0f172a"
        offset: 0
      - color: "#312e81"
        offset: 55
      - color: "#0ea5e9"
        offset: 100
card:
  kind: "single"
  language: "rust"
  code: "fn main() {}"
"##;
    let custom = Document::from_yaml(yaml_custom).expect("parse custom backdrop");
    assert!(matches!(custom.canvas.backdrop, Some(Backdrop::Linear(_))));
    let custom_rt =
      Document::from_yaml(&custom.to_yaml().expect("yaml")).expect("roundtrip custom");
    assert_eq!(custom, custom_rt);
  }

  #[test]
  fn social_3x4_cover_step_and_progress_badge_roundtrip_yaml_and_json() {
    let raw = r#"version: "0.1"
meta:
  slug: "rust-mutex-carousel"
  title: "Avoid Holding Mutex Across .await"
  watermark: "@hal · codecard.dev"
canvas:
  preset: "social-3x4"
  backdrop: "aurora"
  padding: 44
card:
  kind: "sequence"
  language: "rust"
  progress_badge: true
  steps:
    - id: "cover"
      duration_ms: 2500
      cover:
        eyebrow: "RUST ASYNC · 避坑指南"
        title: "为什么不要跨 .await 持有 Mutex？"
        subtitle: "3 分钟看懂 Send 约束与最小作用域解法"
        tags: ["Rust", "Tokio", "Async"]
        tone: "info"
    - id: "fix"
      title: "Step 1 · 局部作用域立即释放锁"
      filename: "src/worker.rs"
      code: |
        let value = {
          let guard = state.lock()?;
          guard.snapshot()
        };
        tx.send(value).await?;
"#;
    let doc = Document::from_yaml(raw).expect("parse social carousel yaml");
    assert_eq!(doc.canvas.preset, CanvasPreset::Social3x4);
    assert_eq!(
      doc.canvas.preset.default_dimensions(),
      (Some(1080), Some(1440))
    );
    assert!((doc.canvas.preset.recommended_min_font_size() - 20.0).abs() < 0.01);
    let Card::Sequence(ref seq) = doc.card else {
      panic!("expected sequence card");
    };
    assert!(seq.progress_badge);
    let cover = seq.steps[0].cover.as_ref().expect("step 0 cover");
    assert_eq!(cover.eyebrow.as_deref(), Some("RUST ASYNC · 避坑指南"));
    assert_eq!(cover.tags, vec!["Rust", "Tokio", "Async"]);
    assert_eq!(cover.tone, Tone::Info);

    let json = doc.to_json_pretty().expect("serialize json");
    let from_json = Document::from_json(&json).expect("reparse json");
    let from_yaml = Document::from_yaml(&from_json.to_yaml().expect("yaml")).expect("reparse yaml");
    assert_eq!(doc, from_yaml);
  }

  #[test]
  fn algorithm_badges_cursor_and_all_six_visual_widgets_roundtrip_yaml_and_json() {
    let raw = r#"version: "0.1"
meta:
  slug: "algo-walkthrough-all-widgets"
  title: "Algorithm Walkthrough · All Visual Primitives"
  subtitle: "Verifying badges, cursor, and 6 deterministic data structures"
  badges:
    - text: "Time O(n)"
      tone: "success"
    - text: "Space O(k)"
      tone: "info"
canvas:
  preset: "ppt-16x9"
card:
  kind: "single"
  filename: "src/algo.rs"
  language: "rust"
  code: |
    let mut left = 0;
    for right in 0..nums.len() {
      sum += nums[right];
    }
  cursor:
    match: "sum += nums[right];"
  visual:
    placement: "auto"
    title: "Algorithm State"
    note: "Invariant: window sum <= target after inner loop"
    items:
      - kind: "array"
        label: "nums"
        values: ["2", "3", "1", "2", "4", "3"]
        show_indices: true
        pointers:
          - name: "L"
            index: 1
            tone: "info"
            position: "top"
          - name: "R"
            index: 4
            tone: "accent"
            position: "bottom"
        ranges:
          - start: 1
            end: 4
            label: "window · sum=10"
            tone: "accent"
        highlights:
          - index: 4
            tone: "success"
            changed: true
          - index: 0
            dimmed: true
      - kind: "matrix"
        label: "dp"
        row_headers: ["i=0", "i=1"]
        col_headers: ["w=0", "w=1", "w=2"]
        rows:
          - ["0", "0", "0"]
          - ["0", "3", "4"]
        active: { row: 1, col: 2 }
        sources:
          - { row: 0, col: 2 }
          - { row: 0, col: 0 }
        highlights:
          - { row: 1, col: 1, tone: "info", changed: true }
        tone: "accent"
      - kind: "stack"
        label: "mono_stack"
        items: ["73", "74", "75"]
        tone: "warning"
        changed_top: true
      - kind: "queue"
        label: "bfs_queue"
        items: ["A", "B", "C"]
        tone: "info"
        changed_front: false
        changed_back: true
      - kind: "map"
        label: "freq"
        entries:
          - { key: "a", value: "2", tone: "success", changed: true }
          - { key: "b", value: "1", dimmed: true }
      - kind: "list"
        label: "linked"
        nodes: ["10", "20", "30"]
        show_null: true
        pointers:
          - { name: "prev", index: 0, tone: "info" }
          - { name: "curr", index: 1, tone: "accent" }
        highlights:
          - { index: 1, tone: "accent", changed: true }
      - kind: "tree"
        label: "min_heap"
        nodes: ["2", "5", "4", "9", "7", null, "8"]
        show_indices: true
        pointers:
          - { name: "i", index: 1, tone: "accent" }
        highlights:
          - { index: 0, tone: "success", changed: true }
        active_edges: [1]
        tone: "accent"
      - kind: "graph"
        label: "dijkstra"
        layout: "coords"
        directed: true
        nodes:
          - { id: "A", badge: "d=0", x: 0.15, y: 0.5, tone: "success" }
          - { id: "B", badge: "d=2", x: 0.85, y: 0.5, tone: "accent", changed: true }
        edges:
          - { from: "A", to: "B", weight: "2", active: true, tone: "accent" }
        pointers:
          - { name: "u", node: "B", tone: "accent" }
"#;
    let doc = Document::from_yaml(raw).expect("parse algorithm walkthrough IR");
    assert_eq!(doc.meta.badges.len(), 2);
    assert_eq!(doc.meta.badges[0].text, "Time O(n)");
    let Card::Single(ref single) = doc.card else {
      panic!("expected single card");
    };
    assert!(single.cursor.is_some());
    let visual = single.visual.as_ref().expect("visual panel");
    assert_eq!(visual.placement, VisualPlacement::Auto);
    assert_eq!(visual.items.len(), 8);
    assert_eq!(
      visual
        .items
        .iter()
        .map(VisualWidget::kind_str)
        .collect::<Vec<_>>(),
      vec![
        "array", "matrix", "stack", "queue", "map", "list", "tree", "graph"
      ]
    );

    let json = doc.to_json_pretty().expect("serialize json");
    let from_json = Document::from_json(&json).expect("reparse json");
    assert_eq!(from_json, doc, "JSON round-trip mismatch");
    let yaml = from_json.to_yaml().expect("serialize yaml");
    let from_yaml = Document::from_yaml(&yaml).expect("reparse yaml");
    assert_eq!(from_yaml, doc, "YAML round-trip mismatch");
  }

  #[test]
  fn ir_v0_1_backward_compatibility_across_all_card_kinds_and_outputs() {
    let mut engine = crate::text::TextEngine::with_default_fonts();
    let legacy_cards: &[(&str, &str)] = &[
      (
        "single-0.1",
        r#"version: "0.1"
meta:
  slug: "compat-single"
  title: "Legacy 0.1 Single Card"
canvas:
  preset: "ppt-16x9"
card:
  kind: "single"
  filename: "src/lib.rs"
  language: "rust"
  code: |
    pub fn add(a: i32, b: i32) -> i32 {
      a + b
    }
  focus:
    items:
      - target: { match: "a + b" }
        tone: "accent"
"#,
      ),
      (
        "split-0.1",
        r#"version: "0.1"
meta:
  slug: "compat-split"
  title: "Legacy 0.1 Split Card"
canvas:
  preset: "ppt-16x9"
card:
  kind: "split"
  left:
    label: "Before"
    language: "rust"
    code: "let x = 1;"
  right:
    label: "After"
    language: "rust"
    code: "let x = 2;"
"#,
      ),
      (
        "diff-0.1",
        r#"version: "0.1"
meta:
  slug: "compat-diff"
  title: "Legacy 0.1 Diff Card"
canvas:
  preset: "ppt-16x9"
card:
  kind: "diff"
  language: "rust"
  before: "let secret = a == b;"
  after: "let secret = ct_eq(a, b);"
"#,
      ),
      (
        "sequence-0.1",
        r#"version: "0.1"
meta:
  slug: "compat-seq"
  title: "Legacy 0.1 Sequence Card"
canvas:
  preset: "video-16x9"
card:
  kind: "sequence"
  language: "python"
  steps:
    - id: "s1"
      title: "Init"
      narration: "Initialize left and right pointers."
      code: |
        lo, hi = 0, len(nums) - 1
        mid = (lo + hi) // 2
      cursor: { match: "lo, hi = 0" }
      visual:
        items:
          - kind: "array"
            label: "nums"
            values: ["1", "3", "5", "7"]
            pointers: [{ name: "lo", index: 0, tone: "info" }]
    - id: "s2"
      title: "Compute mid"
      narration: "Inspect middle element."
      cursor: { match: "mid = (lo + hi)" }
      visual:
        items:
          - kind: "array"
            label: "nums"
            values: ["1", "3", "5", "7"]
            pointers: [{ name: "mid", index: 1, tone: "accent" }]
"#,
      ),
    ];

    for (name, raw) in legacy_cards {
      let doc = Document::from_yaml(raw).expect("parse 0.1 card");
      assert_eq!(doc.version, "0.1", "{name}: preserve 0.1 version");

      // 24-gate strict validation + SVG render invariant audit must pass with 0 warnings.
      let report = crate::lint::validate_source_with_options(raw, &mut engine, true);
      assert!(
        report.is_strict_ok(),
        "{name} must pass all 24 gates in IR 1.0 engine: {:?}",
        report.diagnostics
      );

      // Pure SVG rendering.
      let svg = crate::render::render_document_step_svg(
        &doc,
        0,
        &mut engine,
        crate::render::SvgTarget::Web,
      )
      .expect("render 0.1 svg");
      assert!(svg.contains("<svg") && !svg.contains("<foreignObject"));

      // Raster PNG, 0-raster vector PDF, and PPTX when features are enabled.
      #[cfg(feature = "export-raster")]
      {
        let png = crate::render::render_document_step_png(&doc, 0, &mut engine, 1.0)
          .expect("render 0.1 png");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
      }
      #[cfg(feature = "export-pdf")]
      {
        let pdf =
          crate::render::render_document_all_steps_pdf(&doc, &mut engine).expect("render 0.1 pdf");
        assert!(pdf.starts_with(b"%PDF-"));
      }
      #[cfg(feature = "export-pptx")]
      {
        let pptx = crate::export::pptx::export_document_pptx(&doc, &mut engine, 1.0)
          .expect("render 0.1 pptx");
        assert!(pptx.starts_with(b"PK\x03\x04"));
      }
      if matches!(doc.card, Card::Sequence(_)) {
        let sb = crate::animate::build_storyboard(
          &doc,
          &mut engine,
          crate::text::TextRenderMode::BrowserClean,
        )
        .expect("build 0.1 storyboard");
        assert_eq!(sb.steps.len(), 2);
      }
    }

    // Hygiene auto-fix quotes both bare `version: 0.1` and bare `version: 1.0`.
    let (fixed_01, acts_01) = fix_ir_source_hygiene("version: 0.1\nmeta:\n  title: \"T\"\n");
    assert!(fixed_01.starts_with("version: \"0.1\""));
    assert_eq!(acts_01.len(), 1);
    let (fixed_10, acts_10) = fix_ir_source_hygiene("version: 1.0\nmeta:\n  title: \"T\"\n");
    assert!(fixed_10.starts_with("version: \"1.0\""));
    assert_eq!(acts_10.len(), 1);
  }
}
