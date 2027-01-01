//! Deterministic text shaping, bundled SIL OFL 1.1 font management, dual-mode
//! (`BrowserClean` / `UsvgExact`) SVG text run generation, and `.notdef` / emoji
//! glyph auditing powered by `cosmic-text`.

#[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
use std::collections::{BTreeMap, BTreeSet};
#[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(feature = "export-raster")]
use std::sync::Mutex;

#[cfg(feature = "text-shaping")]
use cosmic_text::{
  Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, Weight, Wrap, fontdb,
};
use serde::{Deserialize, Serialize};

use crate::highlight::{FontStyle, StyledSpan};
use crate::theme::Color;

/// Default code monospace family bundled in `codecard-core`.
pub const DEFAULT_CODE_FONT_FAMILY: &str = "JetBrains Mono";
/// Default UI sans-serif family bundled in `codecard-core`.
pub const DEFAULT_UI_FONT_FAMILY: &str = "Inter";
/// Default Simplified Chinese fallback family bundled in `codecard-core`.
pub const DEFAULT_CJK_FONT_FAMILY: &str = "Noto Sans SC";

/// Output SVG text strategy balancing browser copyability vs `resvg`/`svg2pdf` precision.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum TextRenderMode {
  /// Clean grouped `<tspan>` spans with CSS `font-family` stack for browsers & `WKWebView`.
  #[default]
  BrowserClean,
  /// Explicit per-font-change & per-style `<tspan x>` runs matching `cosmic-text` layout
  /// (`0.00 px` deviation in `resvg` / `svg2pdf`, zero `usvg 0.45.1` emoji panic, and
  /// operator-split `ligatures: false` support).
  UsvgExact,
}

/// Logical font role differentiating monospace code vs proportional UI labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontRole {
  Code,
  Ui,
}

/// Static metadata + raw bytes for one bundled SIL OFL 1.1 font face.
#[cfg(feature = "bundled-fonts")]
#[derive(Debug, Clone, Copy)]
pub struct BundledFontAsset {
  pub family: &'static str,
  pub weight: u16,
  pub style: &'static str,
  pub mime: &'static str,
  pub format: &'static str,
  pub bytes: &'static [u8],
}

/// Policy controlling how `TextEngine` resolves the primary monospace code font family.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CodeFontPolicy {
  /// Use `doc.theme.font_family` when present, otherwise bundled `JetBrains Mono`.
  #[default]
  DocumentOrBundled,
  /// Use `doc.theme.font_family` when present, otherwise fall back to this user default
  /// (e.g., from `CODECARD_FONT` or `~/.config/codecard/config.yaml`).
  FallbackDefault(String),
  /// Force this code font family even when `doc.theme.font_family` is specified
  /// (e.g., explicit CLI `--font <FAMILY>` override).
  ForceOverride(String),
}

/// Summary metadata for a loaded or system-discovered font family.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredFont {
  pub family: String,
  pub monospaced: bool,
  pub bundled: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub path: Option<String>,
}

/// Dynamically loaded custom `.ttf`/`.otf` face asset suitable for `@font-face` CSS injection.
#[derive(Debug, Clone)]
pub struct CustomFontAsset {
  pub family: String,
  pub weight: u16,
  pub style: &'static str,
  pub mime: &'static str,
  pub format: &'static str,
  pub bytes: Arc<Vec<u8>>,
}

/// Collection of raw TrueType/OpenType font bytes shared by `cosmic-text` and `usvg`.
#[derive(Debug, Clone, Default)]
pub struct FontBundle {
  faces: Vec<Arc<Vec<u8>>>,
  #[cfg(feature = "text-shaping")]
  bundled_count: usize,
}

impl FontBundle {
  /// Creates an empty bundle (useful on `wasm32` where fonts are injected from JS).
  #[must_use]
  pub fn empty() -> Self {
    Self {
      faces: Vec::new(),
      #[cfg(feature = "text-shaping")]
      bundled_count: 0,
    }
  }

  /// Returns static metadata and raw bytes for all 7 bundled SIL OFL 1.1 `jb_noto` faces.
  ///
  /// Used by both [`FontBundle::bundled`] and Desktop Studio's `@font-face` CSS injector so
  /// `WKWebView` previews share the exact same font binaries as `cosmic-text` and `resvg`.
  #[cfg(feature = "bundled-fonts")]
  #[must_use]
  pub const fn bundled_assets() -> &'static [BundledFontAsset] {
    &[
      BundledFontAsset {
        family: DEFAULT_CODE_FONT_FAMILY,
        weight: 400,
        style: "normal",
        mime: "font/ttf",
        format: "truetype",
        bytes: include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
      },
      BundledFontAsset {
        family: DEFAULT_CODE_FONT_FAMILY,
        weight: 700,
        style: "normal",
        mime: "font/ttf",
        format: "truetype",
        bytes: include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
      },
      BundledFontAsset {
        family: DEFAULT_CODE_FONT_FAMILY,
        weight: 400,
        style: "italic",
        mime: "font/ttf",
        format: "truetype",
        bytes: include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf"),
      },
      BundledFontAsset {
        family: DEFAULT_UI_FONT_FAMILY,
        weight: 400,
        style: "normal",
        mime: "font/ttf",
        format: "truetype",
        bytes: include_bytes!("../assets/fonts/Inter-Regular.ttf"),
      },
      BundledFontAsset {
        family: DEFAULT_UI_FONT_FAMILY,
        weight: 700,
        style: "normal",
        mime: "font/ttf",
        format: "truetype",
        bytes: include_bytes!("../assets/fonts/Inter-Bold.ttf"),
      },
      BundledFontAsset {
        family: DEFAULT_CJK_FONT_FAMILY,
        weight: 400,
        style: "normal",
        mime: "font/otf",
        format: "opentype",
        bytes: include_bytes!("../assets/fonts/NotoSansSC-Regular.otf"),
      },
      BundledFontAsset {
        family: DEFAULT_CJK_FONT_FAMILY,
        weight: 700,
        style: "normal",
        mime: "font/otf",
        format: "opentype",
        bytes: include_bytes!("../assets/fonts/NotoSansSC-Bold.otf"),
      },
    ]
  }

  /// Creates a bundle preloaded with the 7 bundled SIL OFL 1.1 `jb_noto` fonts (`5.33 MiB`).
  #[cfg(feature = "bundled-fonts")]
  #[must_use]
  pub fn bundled() -> Self {
    let faces: Vec<Arc<Vec<u8>>> = Self::bundled_assets()
      .iter()
      .map(|asset| Arc::new(asset.bytes.to_vec()))
      .collect();
    let bundled_count = faces.len();
    Self {
      faces,
      bundled_count,
    }
  }

  /// Returns `bundled()` when `bundled-fonts` is enabled, or `empty()` otherwise.
  #[must_use]
  pub fn default_bundle() -> Self {
    #[cfg(feature = "bundled-fonts")]
    {
      Self::bundled()
    }
    #[cfg(not(feature = "bundled-fonts"))]
    {
      Self::empty()
    }
  }

  /// Appends raw `.ttf` / `.otf` / `.ttc` font bytes to this bundle.
  pub fn push_font_bytes(&mut self, bytes: Vec<u8>) {
    self.faces.push(Arc::new(bytes));
  }

  /// Loads a single `.ttf`, `.otf`, `.ttc`, or `.otc` font file and returns the sorted unique
  /// font family names discovered inside that file.
  #[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
  pub fn load_file(&mut self, path: &Path) -> std::io::Result<Vec<String>> {
    let bytes = std::fs::read(path)?;
    let families = inspect_font_families(&bytes);
    if families.is_empty() {
      return Err(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("no valid font faces found in '{}'", path.display()),
      ));
    }
    self.push_font_bytes(bytes);
    Ok(families)
  }

  /// Loads all `.ttf`, `.otf`, `.ttc`, and `.otc` files directly inside `dir`
  /// (sorted deterministically).
  #[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
  pub fn load_dir(&mut self, dir: &Path) -> std::io::Result<usize> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)?
      .filter_map(Result::ok)
      .map(|entry| entry.path())
      .filter(|path| is_supported_font_path(path))
      .collect();
    paths.sort();

    let mut loaded = 0usize;
    for path in paths {
      let bytes = std::fs::read(&path)?;
      self.push_font_bytes(bytes);
      loaded += 1;
    }
    Ok(loaded)
  }

  /// Returns metadata + shared raw bytes for all non-bundled `.ttf` / `.otf` faces in this bundle,
  /// enabling Desktop Studio / WebView previews to emit matching `@font-face` rules.
  #[must_use]
  #[cfg(feature = "text-shaping")]
  pub fn custom_face_assets(&self) -> Vec<CustomFontAsset> {
    let mut assets = Vec::new();
    let mut seen: std::collections::BTreeSet<(String, u16, &'static str)> =
      std::collections::BTreeSet::new();

    for buf in self.faces.iter().skip(self.bundled_count) {
      let Some((mime, format)) = detect_single_face_web_format(buf) else {
        continue;
      };
      let mut probe = fontdb::Database::new();
      let cloned = Arc::clone(buf);
      let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = cloned;
      probe.load_font_source(fontdb::Source::Binary(shared));

      for face in probe.faces() {
        let Some((family, _)) = face.families.first() else {
          continue;
        };
        let weight = face.weight.0;
        let style = match face.style {
          fontdb::Style::Normal => "normal",
          fontdb::Style::Italic => "italic",
          fontdb::Style::Oblique => "oblique",
        };
        let key = (family.to_ascii_lowercase(), weight, style);
        if seen.insert(key) {
          assets.push(CustomFontAsset {
            family: family.clone(),
            weight,
            style,
            mime,
            format,
            bytes: Arc::clone(buf),
          });
        }
      }
    }

    assets
  }

  #[cfg(not(feature = "text-shaping"))]
  #[must_use]
  pub fn custom_face_assets(&self) -> Vec<CustomFontAsset> {
    Vec::new()
  }

  /// Returns the shared font byte buffers (zero-copy feed into `cosmic-text` and `usvg`).
  #[must_use]
  pub fn faces(&self) -> &[Arc<Vec<u8>>] {
    &self.faces
  }

  /// Builds a deterministic `fontdb::Database` containing ONLY fonts from this bundle
  /// (never scanning host system fonts).
  #[cfg(feature = "text-shaping")]
  #[must_use]
  pub fn to_fontdb(&self) -> fontdb::Database {
    let mut db = fontdb::Database::new();
    for face in &self.faces {
      let cloned = Arc::clone(face);
      let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = cloned;
      db.load_font_source(fontdb::Source::Binary(shared));
    }
    db.set_monospace_family(DEFAULT_CODE_FONT_FAMILY);
    db.set_sans_serif_family(DEFAULT_UI_FONT_FAMILY);
    db
  }
}

/// One missing glyph or unsupported color-emoji hit recorded during text shaping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingGlyphHit {
  pub ch: char,
  pub codepoint: u32,
  pub is_emoji_or_vs: bool,
}

/// One positioned, styled SVG text run computed by [`TextEngine`].
#[derive(Debug, Clone, PartialEq)]
pub struct ShapedRun {
  pub text: String,
  pub x: f32,
  pub width: f32,
  pub font_family: String,
  pub font_size: f32,
  pub color: Color,
  pub bg: Option<Color>,
  pub style: FontStyle,
  pub byte_start: usize,
  pub byte_end: usize,
}

/// Result of shaping one logical line of styled spans.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapedLine {
  pub runs: Vec<ShapedRun>,
  pub width: f32,
  pub missing_glyphs: Vec<MissingGlyphHit>,
}

/// Deterministic shaping engine wrapping a sandboxed `cosmic-text` [`FontSystem`]
/// (or pure-Rust monospace/CJK fallback metrics when `text-shaping` is disabled).
pub struct TextEngine {
  #[cfg(feature = "text-shaping")]
  font_system: FontSystem,
  bundle: FontBundle,
  code_font_policy: CodeFontPolicy,
  allow_system_fonts: bool,
  #[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
  missing_system_families: BTreeSet<String>,
  #[cfg(feature = "export-raster")]
  usvg_fontdb: Mutex<Option<Arc<resvg::usvg::fontdb::Database>>>,
}

impl TextEngine {
  /// Builds a deterministic [`TextEngine`] strictly from `bundle` (no OS font probing).
  #[must_use]
  pub fn new(bundle: FontBundle) -> Self {
    #[cfg(feature = "text-shaping")]
    let font_system = {
      let db = bundle.to_fontdb();
      FontSystem::new_with_locale_and_db("en-US".to_string(), db)
    };
    Self {
      #[cfg(feature = "text-shaping")]
      font_system,
      bundle,
      code_font_policy: CodeFontPolicy::DocumentOrBundled,
      allow_system_fonts: false,
      #[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
      missing_system_families: BTreeSet::new(),
      #[cfg(feature = "export-raster")]
      usvg_fontdb: Mutex::new(None),
    }
  }

  /// Builds a [`TextEngine`] with the default font bundle (`bundled-fonts` on native).
  #[must_use]
  pub fn with_default_fonts() -> Self {
    Self::new(FontBundle::default_bundle())
  }

  /// Enables or disables on-demand loading of matching system fonts (e.g. macOS `Monaco`)
  /// when a custom code font family is requested. Disabled by default for strict CI sandboxing.
  #[must_use]
  pub fn with_system_font_lookup(mut self, enabled: bool) -> Self {
    self.allow_system_fonts = enabled;
    self
  }

  /// Updates whether on-demand local system font lookup is permitted.
  pub fn set_system_font_lookup(&mut self, enabled: bool) {
    self.allow_system_fonts = enabled;
    #[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
    self.missing_system_families.clear();
  }

  /// Configures the code font fallback/override policy applied across layout, lint, and render.
  #[must_use]
  pub fn with_code_font_policy(mut self, policy: CodeFontPolicy) -> Self {
    self.code_font_policy = policy;
    self
  }

  /// Replaces the active code font policy in-place.
  pub fn set_code_font_policy(&mut self, policy: CodeFontPolicy) {
    self.code_font_policy = policy;
  }

  /// Returns the active [`CodeFontPolicy`].
  #[must_use]
  pub fn code_font_policy(&self) -> &CodeFontPolicy {
    &self.code_font_policy
  }

  /// Returns a reference to the underlying [`FontBundle`] (for sharing with `resvg`/`usvg`).
  #[must_use]
  pub fn bundle(&self) -> &FontBundle {
    &self.bundle
  }

  /// Returns `true` when zero font faces are loaded (e.g. minimal fontless WASM builds).
  #[must_use]
  pub fn is_empty_fontdb(&self) -> bool {
    #[cfg(feature = "text-shaping")]
    {
      self.font_system.db().is_empty()
    }
    #[cfg(not(feature = "text-shaping"))]
    {
      true
    }
  }

  /// Loads raw `.ttf`/`.otf`/`.ttc` bytes into both `cosmic-text` and cached `usvg::fontdb`.
  pub fn push_font_bytes(&mut self, bytes: Vec<u8>) {
    let arc = Arc::new(bytes);
    #[cfg(feature = "text-shaping")]
    {
      let cloned = Arc::clone(&arc);
      let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = cloned;
      self
        .font_system
        .db_mut()
        .load_font_source(fontdb::Source::Binary(shared));
    }
    self.bundle.faces.push(arc);
    #[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
    self.missing_system_families.clear();
    self.invalidate_usvg_fontdb();
  }

  /// Loads a single `.ttf`/`.otf`/`.ttc`/`.otc` font file directly into this engine and
  /// returns the sorted unique font family names found inside it.
  #[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
  pub fn load_font_file(&mut self, path: &Path) -> std::io::Result<Vec<String>> {
    let bytes = std::fs::read(path)?;
    let families = inspect_font_families(&bytes);
    if families.is_empty() {
      return Err(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("no valid font faces found in '{}'", path.display()),
      ));
    }
    self.push_font_bytes(bytes);
    Ok(families)
  }

  /// Loads all `.ttf`/`.otf`/`.ttc`/`.otc` files directly inside `dir` into this engine.
  #[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
  pub fn load_font_dir(&mut self, dir: &Path) -> std::io::Result<usize> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)?
      .filter_map(Result::ok)
      .map(|entry| entry.path())
      .filter(|path| is_supported_font_path(path))
      .collect();
    paths.sort();

    let mut loaded = 0usize;
    for path in paths {
      let bytes = std::fs::read(&path)?;
      self.push_font_bytes(bytes);
      loaded += 1;
    }
    Ok(loaded)
  }

  fn invalidate_usvg_fontdb(&self) {
    #[cfg(feature = "export-raster")]
    {
      let mut guard = self
        .usvg_fontdb
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
      *guard = None;
    }
  }

  /// Returns a lazily initialized, cached `usvg::fontdb::Database` built strictly from `bundle`.
  #[cfg(feature = "export-raster")]
  #[must_use]
  pub fn usvg_fontdb(&self) -> Arc<resvg::usvg::fontdb::Database> {
    let mut guard = self
      .usvg_fontdb
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(ref db) = *guard {
      return Arc::clone(db);
    }
    let db = crate::render::export::build_usvg_fontdb(&self.bundle);
    *guard = Some(Arc::clone(&db));
    db
  }

  /// Returns the effective requested code font family name after applying [`CodeFontPolicy`].
  #[must_use]
  pub fn requested_code_family<'a>(&'a self, doc_font: Option<&'a str>) -> Option<&'a str> {
    if let CodeFontPolicy::ForceOverride(ref forced) = self.code_font_policy {
      let trimmed = forced.trim();
      if !trimmed.is_empty() {
        return Some(trimmed);
      }
    }
    if let Some(doc_val) = doc_font.map(str::trim).filter(|s| !s.is_empty()) {
      return Some(doc_val);
    }
    if let CodeFontPolicy::FallbackDefault(ref default_font) = self.code_font_policy {
      let trimmed = default_font.trim();
      if !trimmed.is_empty() {
        return Some(trimmed);
      }
    }
    None
  }

  /// Returns the canonical family name stored in `fontdb` matching `family_name`
  /// (case-insensitive), or `None` if not currently loaded.
  #[must_use]
  pub fn canonical_family_name(&self, family_name: &str) -> Option<String> {
    #[cfg(feature = "text-shaping")]
    {
      let trimmed = family_name.trim();
      if trimmed.is_empty() {
        return None;
      }
      self.font_system.db().faces().find_map(|face| {
        face
          .families
          .iter()
          .find(|(name, _)| name.eq_ignore_ascii_case(trimmed))
          .map(|(name, _)| name.clone())
      })
    }
    #[cfg(not(feature = "text-shaping"))]
    {
      let _ = family_name;
      None
    }
  }

  /// Returns `true` if `family_name` is present in the loaded font database.
  #[must_use]
  pub fn has_family(&self, family_name: &str) -> bool {
    self.canonical_family_name(family_name).is_some()
  }

  /// Ensures `family_name` is loaded in `fontdb`, loading matching local system font file(s)
  /// on-demand when system font lookup is enabled (native targets only).
  pub fn ensure_family_loaded(&mut self, family_name: &str) -> bool {
    let trimmed = family_name.trim();
    if trimmed.is_empty() {
      return false;
    }
    if self.has_family(trimmed) {
      return true;
    }
    #[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
    {
      if !self.allow_system_fonts {
        return false;
      }
      let key = trimmed.to_ascii_lowercase();
      if self.missing_system_families.contains(&key) {
        return false;
      }
      let matched_paths = find_system_font_files_for_family(trimmed);
      if matched_paths.is_empty() {
        self.missing_system_families.insert(key);
        return false;
      }
      let mut any_loaded = false;
      for path in matched_paths {
        if let Ok(bytes) = std::fs::read(&path) {
          self.push_font_bytes(bytes);
          any_loaded = true;
        }
      }
      if any_loaded && self.has_family(trimmed) {
        return true;
      }
      self.missing_system_families.insert(key);
    }
    false
  }

  /// Lists unique font families currently loaded in this engine (bundled + custom).
  #[must_use]
  pub fn loaded_families(&self) -> Vec<DiscoveredFont> {
    #[cfg(feature = "text-shaping")]
    {
      let mut by_key: std::collections::BTreeMap<String, DiscoveredFont> =
        std::collections::BTreeMap::new();
      for face in self.font_system.db().faces() {
        let Some((family, _)) = face.families.first() else {
          continue;
        };
        let key = family.to_ascii_lowercase();
        let is_bundled = family.eq_ignore_ascii_case(DEFAULT_CODE_FONT_FAMILY)
          || family.eq_ignore_ascii_case(DEFAULT_UI_FONT_FAMILY)
          || family.eq_ignore_ascii_case(DEFAULT_CJK_FONT_FAMILY);
        by_key
          .entry(key)
          .and_modify(|item| {
            item.monospaced |= face.monospaced;
          })
          .or_insert_with(|| DiscoveredFont {
            family: family.clone(),
            monospaced: face.monospaced,
            bundled: is_bundled,
            path: None,
          });
      }
      by_key.into_values().collect()
    }
    #[cfg(not(feature = "text-shaping"))]
    {
      Vec::new()
    }
  }

  /// Returns the effective primary font family name for `role` and optional document override.
  #[must_use]
  pub fn primary_family(&self, role: FontRole, custom_code_family: Option<&str>) -> String {
    match role {
      FontRole::Code => {
        if let Some(requested) = self.requested_code_family(custom_code_family) {
          if let Some(canonical) = self.canonical_family_name(requested) {
            return canonical;
          }
          // On fontless WASM builds, still honor the requested family name in BrowserClean CSS.
          if self.is_empty_fontdb() {
            return requested.to_string();
          }
        }
        DEFAULT_CODE_FONT_FAMILY.to_string()
      }
      FontRole::Ui => DEFAULT_UI_FONT_FAMILY.to_string(),
    }
  }

  /// Returns the CSS `font-family` fallback stack string for `BrowserClean` SVG output.
  #[must_use]
  pub fn css_font_stack(&self, role: FontRole, custom_code_family: Option<&str>) -> String {
    match role {
      FontRole::Code => {
        let primary = self.primary_family(FontRole::Code, custom_code_family);
        if primary.eq_ignore_ascii_case(DEFAULT_CODE_FONT_FAMILY) {
          format!("'{DEFAULT_CODE_FONT_FAMILY}', '{DEFAULT_CJK_FONT_FAMILY}', monospace")
        } else {
          format!(
            "'{primary}', '{DEFAULT_CODE_FONT_FAMILY}', '{DEFAULT_CJK_FONT_FAMILY}', monospace"
          )
        }
      }
      FontRole::Ui => {
        format!("'{DEFAULT_UI_FONT_FAMILY}', '{DEFAULT_CJK_FONT_FAMILY}', sans-serif")
      }
    }
  }

  /// Measures the rendered pixel width of a plain string without wrapping.
  pub fn measure_text(
    &mut self,
    text: &str,
    role: FontRole,
    font_size: f32,
    style: FontStyle,
    custom_code_family: Option<&str>,
  ) -> f32 {
    if text.is_empty() {
      return 0.0;
    }
    let span = StyledSpan {
      text: text.to_string(),
      color: Color::rgb(255, 255, 255),
      bg: None,
      style,
      byte_start: 0,
      byte_end: text.len(),
    };
    self
      .shape_spans(
        &[span],
        role,
        font_size,
        custom_code_family,
        true,
        TextRenderMode::BrowserClean,
      )
      .width
  }

  /// Measures the exact x offset and width of byte slice `[byte_start..byte_end]` within `line_text`.
  pub fn measure_byte_range(
    &mut self,
    line_text: &str,
    byte_start: usize,
    byte_end: usize,
    role: FontRole,
    font_size: f32,
    custom_code_family: Option<&str>,
  ) -> (f32, f32) {
    let clamped_start = clamp_char_boundary(line_text, byte_start);
    let clamped_end = clamp_char_boundary(line_text, byte_end.max(clamped_start));
    let prefix = &line_text[..clamped_start];
    let target = &line_text[clamped_start..clamped_end];
    let x = self.measure_text(
      prefix,
      role,
      font_size,
      FontStyle::default(),
      custom_code_family,
    );
    let w = self.measure_text(
      target,
      role,
      font_size,
      FontStyle::default(),
      custom_code_family,
    );
    (x, w)
  }

  /// Shapes one line of syntax-highlighted spans into positioned SVG runs and collects
  /// any missing glyph / unsupported color-emoji hits.
  pub fn shape_spans(
    &mut self,
    spans: &[StyledSpan],
    role: FontRole,
    font_size: f32,
    custom_code_family: Option<&str>,
    ligatures: bool,
    mode: TextRenderMode,
  ) -> ShapedLine {
    if spans.is_empty() {
      return ShapedLine {
        runs: Vec::new(),
        width: 0.0,
        missing_glyphs: Vec::new(),
      };
    }

    if role == FontRole::Code
      && let Some(requested) = self
        .requested_code_family(custom_code_family)
        .map(str::to_owned)
    {
      self.ensure_family_loaded(&requested);
    }

    #[cfg(feature = "text-shaping")]
    let primary_family = self.primary_family(role, custom_code_family);
    let css_stack = self.css_font_stack(role, custom_code_family);
    #[cfg(feature = "text-shaping")]
    let metrics = {
      let line_height = (font_size * 1.4).max(font_size + 2.0);
      Metrics::new(font_size, line_height)
    };
    #[cfg(not(feature = "text-shaping"))]
    let _ = (ligatures, mode);

    // Pre-scan for color emoji / variation selectors (U+FE0F / U+FE0E) and strip
    // variation selectors before feeding `usvg` (prevents `usvg 0.45.1` doubled glyphs & panic).
    let mut missing_glyphs = Vec::new();
    let mut sanitized: Vec<(String, &StyledSpan)> = Vec::with_capacity(spans.len());
    for span in spans {
      let mut clean = String::with_capacity(span.text.len());
      for ch in span.text.chars() {
        if is_variation_selector(ch) {
          record_missing(&mut missing_glyphs, ch, true);
          continue;
        }
        if is_likely_color_emoji(ch) {
          record_missing(&mut missing_glyphs, ch, true);
        }
        clean.push(ch);
      }
      if !clean.is_empty() {
        sanitized.push((clean, span));
      }
    }

    if sanitized.is_empty() {
      return ShapedLine {
        runs: Vec::new(),
        width: 0.0,
        missing_glyphs,
      };
    }

    // Minimal WASM / zero-font fallback: when no font binaries have been loaded into
    // `fontdb` (or `text-shaping` is disabled), estimate deterministic monospace/UI advances
    // so `BrowserClean` SVGs render cleanly using browser CSS font stacks.
    if self.is_empty_fontdb() {
      let mut runs = Vec::with_capacity(sanitized.len());
      let mut cursor_x = 0.0f32;
      for (clean, orig_span) in &sanitized {
        let w = estimate_text_width(clean, role, font_size);
        runs.push(ShapedRun {
          text: clean.clone(),
          x: cursor_x,
          width: w,
          font_family: css_stack.clone(),
          font_size,
          color: orig_span.color,
          bg: orig_span.bg,
          style: orig_span.style,
          byte_start: orig_span.byte_start,
          byte_end: orig_span.byte_end,
        });
        cursor_x += w;
      }
      return ShapedLine {
        runs,
        width: cursor_x,
        missing_glyphs,
      };
    }

    #[cfg(not(feature = "text-shaping"))]
    unreachable!("is_empty_fontdb() always returns true when text-shaping is disabled");

    #[cfg(feature = "text-shaping")]
    {
      let mut buffer = Buffer::new(&mut self.font_system, metrics);
      buffer.set_wrap(Wrap::None);
      buffer.set_size(None, None);

      let default_attrs = Attrs::new().family(Family::Name(&primary_family));
      let rich: Vec<(&str, Attrs<'_>)> = sanitized
        .iter()
        .enumerate()
        .map(|(idx, (text, span))| {
          let mut attrs = Attrs::new()
            .family(Family::Name(&primary_family))
            .metadata(idx);
          if span.style.bold {
            attrs = attrs.weight(Weight::BOLD);
          }
          if span.style.italic {
            attrs = attrs.style(Style::Italic);
          }
          (text.as_str(), attrs)
        })
        .collect();

      buffer.set_rich_text(rich, &default_attrs, Shaping::Advanced, None);
      buffer.shape_until_scroll(&mut self.font_system, false);

      // Reconstruct the full concatenated plain line to slice glyph cluster text accurately.
      let mut full_line = String::new();
      let mut span_offsets: Vec<(usize, usize)> = Vec::with_capacity(sanitized.len());
      for (text, _) in &sanitized {
        let start = full_line.len();
        full_line.push_str(text);
        span_offsets.push((start, full_line.len()));
      }

      let mut runs: Vec<ShapedRun> = Vec::new();
      let mut max_x = 0.0f32;

      for layout_run in buffer.layout_runs() {
        max_x = max_x.max(layout_run.line_w);
        let line_text = layout_run.text;

        for glyph in layout_run.glyphs {
          let span_idx = glyph.metadata.min(sanitized.len().saturating_sub(1));
          let (_, orig_span) = sanitized[span_idx];
          let g_start = clamp_char_boundary(line_text, glyph.start);
          let g_end = clamp_char_boundary(line_text, glyph.end);
          let cluster = if g_start < g_end {
            &line_text[g_start..g_end]
          } else {
            ""
          };

          if glyph.glyph_id == 0 {
            for ch in cluster.chars() {
              if !ch.is_whitespace() {
                record_missing(&mut missing_glyphs, ch, is_likely_color_emoji(ch));
              }
            }
          }

          if cluster.is_empty() {
            continue;
          }

          let resolved_family = match mode {
            TextRenderMode::BrowserClean => css_stack.clone(),
            TextRenderMode::UsvgExact => self
              .font_system
              .db()
              .face(glyph.font_id)
              .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
              .unwrap_or_else(|| primary_family.clone()),
          };

          let (span_base, _) = span_offsets[span_idx];
          let rel_start = g_start.saturating_sub(span_base);
          let rel_end = g_end.saturating_sub(span_base);
          let abs_start = orig_span.byte_start + rel_start;
          let abs_end = orig_span.byte_start + rel_end;

          // When `ligatures == false` in `UsvgExact` mode, split operator chars into
          // separate positioned `<tspan x>` runs so `usvg` never forms OpenType ligatures.
          let force_split = mode == TextRenderMode::UsvgExact
            && !ligatures
            && cluster.chars().any(is_ligature_operator_char);

          let can_merge = if force_split {
            false
          } else if let Some(prev) = runs.last() {
            let prev_had_lig_op = mode == TextRenderMode::UsvgExact
              && !ligatures
              && prev.text.chars().any(is_ligature_operator_char);
            !prev_had_lig_op
              && prev.font_family == resolved_family
              && prev.color == orig_span.color
              && prev.bg == orig_span.bg
              && prev.style == orig_span.style
              && (prev.x + prev.width - glyph.x).abs() < 0.75
          } else {
            false
          };

          if can_merge && let Some(prev) = runs.last_mut() {
            prev.text.push_str(cluster);
            prev.width = (glyph.x + glyph.w) - prev.x;
            prev.byte_end = prev.byte_end.max(abs_end);
          } else {
            runs.push(ShapedRun {
              text: cluster.to_string(),
              x: glyph.x,
              width: glyph.w,
              font_family: resolved_family,
              font_size,
              color: orig_span.color,
              bg: orig_span.bg,
              style: orig_span.style,
              byte_start: abs_start,
              byte_end: abs_end,
            });
          }
        }
      }

      ShapedLine {
        runs,
        width: max_x,
        missing_glyphs,
      }
    }
  }

  /// Wraps a highlighted line to fit within `max_width` px using real shaped measurements.
  ///
  /// When `hard_break` is `false` (`wrap: "auto"`), prefers breaking at whitespace or
  /// punctuation boundaries before falling back to character boundaries.
  pub fn wrap_spans(
    &mut self,
    spans: &[StyledSpan],
    role: FontRole,
    font_size: f32,
    custom_code_family: Option<&str>,
    max_width: f32,
    hard_break: bool,
  ) -> Vec<Vec<StyledSpan>> {
    if spans.is_empty() || max_width <= 0.0 {
      return vec![spans.to_vec()];
    }

    let full_width = self
      .shape_spans(
        spans,
        role,
        font_size,
        custom_code_family,
        true,
        TextRenderMode::BrowserClean,
      )
      .width;
    if full_width <= max_width {
      return vec![spans.to_vec()];
    }

    let full_text: String = spans.iter().map(|s| s.text.as_str()).collect();
    let mut wrapped: Vec<Vec<StyledSpan>> = Vec::new();
    let mut cursor = 0usize;

    while cursor < full_text.len() {
      let remaining = &full_text[cursor..];
      if self.measure_text(
        remaining,
        role,
        font_size,
        FontStyle::default(),
        custom_code_family,
      ) <= max_width
      {
        wrapped.push(slice_styled_spans(spans, cursor, full_text.len()));
        break;
      }

      // Binary search the longest char-boundary prefix that fits `max_width`.
      let char_ends: Vec<usize> = remaining
        .char_indices()
        .map(|(i, c)| i + c.len_utf8())
        .collect();
      let mut lo = 1usize;
      let mut hi = char_ends.len();
      let mut best_idx = 1usize;
      while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let end_byte = char_ends[mid - 1];
        let w = self.measure_text(
          &remaining[..end_byte],
          role,
          font_size,
          FontStyle::default(),
          custom_code_family,
        );
        if w <= max_width {
          best_idx = mid;
          lo = mid + 1;
        } else if mid == 1 {
          break;
        } else {
          hi = mid - 1;
        }
      }

      let mut split_rel = char_ends[best_idx - 1];
      if !hard_break && split_rel < remaining.len() {
        let candidate = &remaining[..split_rel];
        if let Some(pos) = candidate
          .rfind(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '.' | '/'))
          && pos > 0
        {
          let after = pos + candidate[pos..].chars().next().map_or(0, char::len_utf8);
          if after > 0 && after <= split_rel {
            split_rel = after;
          }
        }
      }

      let split_abs = cursor + split_rel;
      wrapped.push(slice_styled_spans(spans, cursor, split_abs));
      cursor = split_abs;
    }

    if wrapped.is_empty() {
      wrapped.push(Vec::new());
    }
    wrapped
  }
}

/// Slices a line's styled spans to byte interval `[start..end]` (relative to the line start).
#[must_use]
pub fn slice_styled_spans(spans: &[StyledSpan], start: usize, end: usize) -> Vec<StyledSpan> {
  let mut out = Vec::new();
  let mut offset = 0usize;
  for span in spans {
    let span_len = span.text.len();
    let s_start = offset;
    let s_end = offset + span_len;
    offset = s_end;

    if s_end <= start || s_start >= end {
      continue;
    }
    let local_start = clamp_char_boundary(&span.text, start.saturating_sub(s_start));
    let local_end = clamp_char_boundary(&span.text, end.saturating_sub(s_start).min(span_len));
    if local_start < local_end {
      out.push(StyledSpan {
        text: span.text[local_start..local_end].to_string(),
        color: span.color,
        bg: span.bg,
        style: span.style,
        byte_start: span.byte_start + local_start,
        byte_end: span.byte_start + local_end,
      });
    }
  }
  out
}

fn clamp_char_boundary(s: &str, mut byte_idx: usize) -> usize {
  byte_idx = byte_idx.min(s.len());
  while byte_idx > 0 && !s.is_char_boundary(byte_idx) {
    byte_idx -= 1;
  }
  byte_idx
}

fn is_variation_selector(ch: char) -> bool {
  matches!(ch, '\u{FE0E}' | '\u{FE0F}')
}

fn is_likely_color_emoji(ch: char) -> bool {
  let cp = u32::from(ch);
  matches!(
    cp,
    0x1F300..=0x1FAFF | 0x1F000..=0x1F2FF | 0x231A..=0x231B | 0x23E9..=0x23F3
  )
}

#[cfg(feature = "text-shaping")]
fn is_ligature_operator_char(ch: char) -> bool {
  matches!(
    ch,
    '-' | '>' | '<' | '=' | '!' | ':' | '.' | '&' | '|' | '/' | '*' | '+' | '~' | '?'
  )
}

fn record_missing(out: &mut Vec<MissingGlyphHit>, ch: char, is_emoji_or_vs: bool) {
  let cp = u32::from(ch);
  if !out.iter().any(|h| h.codepoint == cp) {
    out.push(MissingGlyphHit {
      ch,
      codepoint: cp,
      is_emoji_or_vs,
    });
  }
}

/// Deterministic fallback width estimation used when `fontdb` is empty
/// (e.g., minimal `--no-default-features --features wasm` builds before external fonts load).
fn estimate_text_width(text: &str, role: FontRole, font_size: f32) -> f32 {
  let (ascii_ratio, wide_ratio) = match role {
    FontRole::Code => (0.60_f32, 1.00_f32),
    FontRole::Ui => (0.54_f32, 0.98_f32),
  };
  text
    .chars()
    .map(|ch| {
      if is_cjk_or_wide_char(ch) {
        font_size * wide_ratio
      } else {
        font_size * ascii_ratio
      }
    })
    .sum()
}

fn is_cjk_or_wide_char(ch: char) -> bool {
  let cp = ch as u32;
  matches!(
    cp,
    0x1100..=0x11FF
      | 0x2E80..=0x9FFF
      | 0xAC00..=0xD7AF
      | 0xF900..=0xFAFF
      | 0xFE10..=0xFE6F
      | 0xFF00..=0xFF60
      | 0x20000..=0x2FA1F
  )
}

#[cfg(feature = "text-shaping")]
fn detect_single_face_web_format(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
  if bytes.len() < 4 {
    return None;
  }
  match &bytes[0..4] {
    b"OTTO" => Some(("font/otf", "opentype")),
    [0x00, 0x01, 0x00, 0x00] | b"true" => Some(("font/ttf", "truetype")),
    _ => None,
  }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
fn is_supported_font_path(path: &Path) -> bool {
  path
    .extension()
    .and_then(|e| e.to_str())
    .is_some_and(|ext| {
      ext.eq_ignore_ascii_case("ttf")
        || ext.eq_ignore_ascii_case("otf")
        || ext.eq_ignore_ascii_case("ttc")
        || ext.eq_ignore_ascii_case("otc")
    })
}

#[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
fn inspect_font_families(bytes: &[u8]) -> Vec<String> {
  let mut probe = fontdb::Database::new();
  let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(bytes.to_vec());
  probe.load_font_source(fontdb::Source::Binary(shared));
  let mut unique: BTreeMap<String, String> = BTreeMap::new();
  for face in probe.faces() {
    if let Some((name, _)) = face.families.first() {
      unique
        .entry(name.to_ascii_lowercase())
        .or_insert_with(|| name.clone());
    }
  }
  unique.into_values().collect()
}

/// Standard OS font directories searched in user-first precedence order (zero C deps).
#[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
#[must_use]
pub fn system_font_directories() -> Vec<PathBuf> {
  let mut dirs = Vec::new();
  #[cfg(target_os = "macos")]
  {
    if let Some(home) = std::env::var_os("HOME") {
      dirs.push(PathBuf::from(home).join("Library/Fonts"));
    }
    dirs.push(PathBuf::from("/Library/Fonts"));
    dirs.push(PathBuf::from("/System/Library/Fonts"));
    dirs.push(PathBuf::from("/System/Library/Fonts/Supplemental"));
  }
  #[cfg(target_os = "windows")]
  {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
      dirs.push(PathBuf::from(local).join("Microsoft/Windows/Fonts"));
    }
    let windir = std::env::var_os("WINDIR")
      .map(PathBuf::from)
      .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    dirs.push(windir.join("Fonts"));
  }
  #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
  {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
      dirs.push(PathBuf::from(xdg).join("fonts"));
    }
    if let Some(home) = std::env::var_os("HOME") {
      let home_path = PathBuf::from(home);
      dirs.push(home_path.join(".local/share/fonts"));
      dirs.push(home_path.join(".fonts"));
    }
    dirs.push(PathBuf::from("/usr/local/share/fonts"));
    dirs.push(PathBuf::from("/usr/share/fonts"));
  }
  dirs.into_iter().filter(|d| d.is_dir()).collect()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
fn load_system_font_index() -> fontdb::Database {
  let mut db = fontdb::Database::new();
  for dir in system_font_directories() {
    db.load_fonts_dir(dir);
  }
  db
}

#[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
fn find_system_font_files_for_family(family_name: &str) -> Vec<PathBuf> {
  let db = load_system_font_index();
  let mut paths = Vec::new();
  let mut seen = BTreeSet::new();
  for face in db.faces() {
    let matches = face
      .families
      .iter()
      .any(|(name, _)| name.eq_ignore_ascii_case(family_name));
    if !matches {
      continue;
    }
    let path = match &face.source {
      fontdb::Source::File(p) | fontdb::Source::SharedFile(p, _) => Some(p.clone()),
      fontdb::Source::Binary(_) => None,
    };
    if let Some(p) = path
      && seen.insert(p.clone())
    {
      paths.push(p);
    }
  }
  paths
}

/// Discovers installed local monospace font families (e.g. `Monaco`, `Monaco Nerd Font`,
/// `Menlo`, `Fira Code`) across standard OS font directories without loading glyphs into RAM.
#[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
#[must_use]
pub fn discover_system_monospace_fonts() -> Vec<DiscoveredFont> {
  let db = load_system_font_index();
  let mut by_key: BTreeMap<String, DiscoveredFont> = BTreeMap::new();
  for face in db.faces() {
    let Some((family, _)) = face.families.first() else {
      continue;
    };
    if family.starts_with('.') || family.trim().is_empty() {
      continue;
    }
    if !face.monospaced && !is_known_monospace_family(family) {
      continue;
    }
    let path = match &face.source {
      fontdb::Source::File(p) | fontdb::Source::SharedFile(p, _) => Some(p.display().to_string()),
      fontdb::Source::Binary(_) => None,
    };
    by_key
      .entry(family.to_ascii_lowercase())
      .or_insert_with(|| DiscoveredFont {
        family: family.clone(),
        monospaced: true,
        bundled: false,
        path,
      });
  }
  by_key.into_values().collect()
}

/// Fallback monospace family classification for fonts whose `post.isFixedPitch` header bit
/// is unset (notably Apple's `/System/Library/Fonts/Monaco.ttf` and patched Nerd Fonts).
#[cfg(all(not(target_arch = "wasm32"), feature = "text-shaping"))]
fn is_known_monospace_family(family: &str) -> bool {
  let lower = family.to_ascii_lowercase();
  const PATTERNS: &[&str] = &[
    "mono",
    "monaco",
    "menlo",
    "consolas",
    "courier",
    "inconsolata",
    "iosevka",
    "cascadia",
    "fira code",
    "source code",
    "jetbrains",
    "maple",
    "meslo",
    "fantasque",
    "anonymous pro",
    "terminus",
    "hack",
  ];
  PATTERNS.iter().any(|pat| lower.contains(pat))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::highlight::highlight_code;
  use crate::ir::ThemePreset;
  use crate::theme::ResolvedTheme;

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn bundled_fonts_load_all_three_families_and_shape_mixed_cjk_latin() {
    let mut engine = TextEngine::with_default_fonts();
    assert!(engine.has_family(DEFAULT_CODE_FONT_FAMILY));
    assert!(engine.has_family(DEFAULT_UI_FONT_FAMILY));
    assert!(engine.has_family(DEFAULT_CJK_FONT_FAMILY));

    let theme = ResolvedTheme::from_preset(ThemePreset::TokyoNight);
    let lines = highlight_code("let x = 1; // 中文注释", "rust", &theme, 2);
    let browser = engine.shape_spans(
      &lines[0].spans,
      FontRole::Code,
      16.0,
      None,
      true,
      TextRenderMode::BrowserClean,
    );
    let usvg = engine.shape_spans(
      &lines[0].spans,
      FontRole::Code,
      16.0,
      None,
      true,
      TextRenderMode::UsvgExact,
    );

    assert!(browser.width > 120.0);
    assert!((browser.width - usvg.width).abs() < 0.01);
    assert!(usvg.missing_glyphs.is_empty());
    assert!(
      usvg
        .runs
        .iter()
        .any(|r| r.font_family == DEFAULT_CODE_FONT_FAMILY)
    );
    assert!(
      usvg
        .runs
        .iter()
        .any(|r| r.font_family == DEFAULT_CJK_FONT_FAMILY)
    );
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn ligatures_false_splits_operator_runs_in_usvg_exact_mode() {
    let mut engine = TextEngine::with_default_fonts();
    let span = StyledSpan {
      text: "a -> b !== c".to_string(),
      color: Color::rgb(255, 255, 255),
      bg: None,
      style: FontStyle::default(),
      byte_start: 0,
      byte_end: 12,
    };
    let with_lig = engine.shape_spans(
      std::slice::from_ref(&span),
      FontRole::Code,
      16.0,
      None,
      true,
      TextRenderMode::UsvgExact,
    );
    let no_lig = engine.shape_spans(
      &[span],
      FontRole::Code,
      16.0,
      None,
      false,
      TextRenderMode::UsvgExact,
    );
    assert!(
      no_lig.runs.len() > with_lig.runs.len(),
      "expected ligatures=false to split operator clusters: {} vs {}",
      no_lig.runs.len(),
      with_lig.runs.len()
    );
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn detects_emoji_variation_selector_and_strips_vs16_from_output() {
    let mut engine = TextEngine::with_default_fonts();
    let span = StyledSpan {
      text: "warn: ⚠️ 🚀".to_string(),
      color: Color::rgb(255, 255, 255),
      bg: None,
      style: FontStyle::default(),
      byte_start: 0,
      byte_end: "warn: ⚠️ 🚀".len(),
    };
    let shaped = engine.shape_spans(
      &[span],
      FontRole::Code,
      16.0,
      None,
      true,
      TextRenderMode::UsvgExact,
    );
    assert!(
      shaped.missing_glyphs.iter().any(|h| h.codepoint == 0xFE0F),
      "expected U+FE0F flagged: {:?}",
      shaped.missing_glyphs
    );
    assert!(
      shaped.missing_glyphs.iter().any(|h| h.codepoint == 0x1F680),
      "expected rocket emoji flagged: {:?}",
      shaped.missing_glyphs
    );
    for run in &shaped.runs {
      assert!(
        !run.text.contains('\u{FE0F}'),
        "U+FE0F must be stripped before SVG emission"
      );
    }
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn wraps_long_line_within_max_width() {
    let mut engine = TextEngine::with_default_fonts();
    let theme = ResolvedTheme::from_preset(ThemePreset::TokyoNight);
    let long_code = "pub async fn process_request_with_long_name(state: &AppState, payload: Payload) -> Result<Response>";
    let lines = highlight_code(long_code, "rust", &theme, 2);
    let wrapped = engine.wrap_spans(&lines[0].spans, FontRole::Code, 16.0, None, 320.0, false);
    assert!(wrapped.len() >= 3);
    for chunk in &wrapped {
      let shaped = engine.shape_spans(
        chunk,
        FontRole::Code,
        16.0,
        None,
        true,
        TextRenderMode::BrowserClean,
      );
      assert!(
        shaped.width <= 325.0,
        "wrapped segment width {:.1} exceeded budget",
        shaped.width
      );
    }
  }

  #[test]
  fn empty_font_bundle_uses_deterministic_fallback_metrics_for_wasm() {
    let mut engine = TextEngine::new(FontBundle::empty());
    let span = StyledSpan {
      text: "let msg = \"你好\";".to_string(),
      color: Color::rgb(255, 255, 255),
      bg: None,
      style: FontStyle::default(),
      byte_start: 0,
      byte_end: "let msg = \"你好\";".len(),
    };
    let shaped = engine.shape_spans(
      &[span],
      FontRole::Code,
      16.0,
      None,
      true,
      TextRenderMode::BrowserClean,
    );
    assert_eq!(shaped.runs.len(), 1);
    assert!(
      shaped.width > 120.0 && shaped.width < 240.0,
      "unexpected fallback width: {:.1}",
      shaped.width
    );
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn code_font_policy_precedence_and_wasm_fallback_honor_custom_family() {
    let mut engine = TextEngine::with_default_fonts();
    assert_eq!(engine.requested_code_family(None), None);
    assert_eq!(engine.requested_code_family(Some("Monaco")), Some("Monaco"));

    engine.set_code_font_policy(CodeFontPolicy::FallbackDefault("Monaco".to_owned()));
    assert_eq!(engine.requested_code_family(None), Some("Monaco"));
    assert_eq!(
      engine.requested_code_family(Some("Fira Code")),
      Some("Fira Code")
    );

    engine.set_code_font_policy(CodeFontPolicy::ForceOverride("Menlo".to_owned()));
    assert_eq!(
      engine.requested_code_family(Some("Fira Code")),
      Some("Menlo")
    );

    // Fontless WASM engine still emits requested family in BrowserClean CSS stack.
    let wasm_engine = TextEngine::new(FontBundle::empty());
    let stack = wasm_engine.css_font_stack(FontRole::Code, Some("Monaco"));
    assert!(stack.starts_with("'Monaco', 'JetBrains Mono'"));
  }

  #[cfg(all(feature = "bundled-fonts", not(target_arch = "wasm32")))]
  #[test]
  fn system_font_lookup_resolves_monaco_when_installed_with_cjk_fallback() {
    let monaco_path = Path::new("/System/Library/Fonts/Monaco.ttf");
    if !monaco_path.exists() {
      return;
    }

    let mut engine = TextEngine::with_default_fonts()
      .with_system_font_lookup(true)
      .with_code_font_policy(CodeFontPolicy::FallbackDefault("monaco".to_owned()));

    assert!(engine.ensure_family_loaded("monaco"));
    assert_eq!(engine.primary_family(FontRole::Code, None), "Monaco");
    assert!(
      engine
        .bundle()
        .custom_face_assets()
        .iter()
        .any(|a| a.family == "Monaco" && a.format == "truetype")
    );

    let theme = ResolvedTheme::from_preset(ThemePreset::TokyoNight);
    let lines = highlight_code("pub fn guard() {} // 中文注释", "rust", &theme, 2);
    let shaped = engine.shape_spans(
      &lines[0].spans,
      FontRole::Code,
      16.0,
      None,
      true,
      TextRenderMode::UsvgExact,
    );
    assert!(shaped.missing_glyphs.is_empty());
    assert!(
      shaped.runs.iter().any(|r| r.font_family == "Monaco"),
      "expected Monaco runs, got: {:?}",
      shaped
        .runs
        .iter()
        .map(|r| &r.font_family)
        .collect::<Vec<_>>()
    );
    assert!(
      shaped
        .runs
        .iter()
        .any(|r| r.font_family == DEFAULT_CJK_FONT_FAMILY),
      "expected bundled Noto Sans SC CJK fallback alongside Monaco"
    );

    let discovered = discover_system_monospace_fonts();
    assert!(
      discovered.iter().any(|f| f.family == "Monaco"),
      "expected Monaco in discovered system monospace fonts"
    );
  }
}
