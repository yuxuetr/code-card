//! WCAG-AA color math, 20 built-in dark/light/print theme presets with shared
//! metadata/swatches, and whitelisted `theme.tokens` override resolution.

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::Serialize;
use thiserror::Error;

use crate::ir::{Backdrop, BackdropPreset, ThemeConfig, ThemePreset, Tone};

/// Polarity category for grouping built-in themes in CLI listings and Studio pickers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum ThemeCategory {
  Dark,
  Light,
}

/// Representative 5-color swatch derived directly from a [`ResolvedTheme`] for previews.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThemeSwatch {
  pub background: Color,
  pub foreground: Color,
  pub accent: Color,
  pub keyword: Color,
  pub string: Color,
}

/// Unified metadata for a built-in [`ThemePreset`], shared by CLI, MCP, and Studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThemeMeta {
  pub preset: ThemePreset,
  pub id: &'static str,
  pub label: &'static str,
  pub category: ThemeCategory,
  pub description: &'static str,
  pub swatch: ThemeSwatch,
}

/// Returns single-source metadata and representative color swatches for `preset`.
#[must_use]
pub fn theme_meta(preset: ThemePreset) -> ThemeMeta {
  let resolved = ResolvedTheme::from_preset(preset);
  ThemeMeta {
    preset,
    id: preset.id(),
    label: preset.label(),
    category: if preset.is_light() {
      ThemeCategory::Light
    } else {
      ThemeCategory::Dark
    },
    description: theme_description(preset),
    swatch: ThemeSwatch {
      background: resolved.card_bg,
      foreground: resolved.text_fg,
      accent: resolved.tone(Tone::Accent).stroke,
      keyword: resolved.syntax.keyword,
      string: resolved.syntax.string,
    },
  }
}

/// Returns metadata for all 20 built-in WCAG-AA themes in canonical order (13 dark + 7 light).
#[must_use]
pub fn builtin_themes() -> Vec<ThemeMeta> {
  ThemePreset::ALL.iter().copied().map(theme_meta).collect()
}

const fn theme_description(preset: ThemePreset) -> &'static str {
  match preset {
    ThemePreset::TokyoNight => "Deep indigo night tuned for slides and dark video",
    ThemePreset::CatppuccinMocha => "Soothing pastel dark for smooth code animations",
    ThemePreset::GithubDark => "Crisp GitHub dark ideal for diffs and PR reviews",
    ThemePreset::Dracula => "Iconic high-energy violet, pink, and cyan dark",
    ThemePreset::Nord => "Calm arctic slate blue with cool frost syntax",
    ThemePreset::OneDarkPro => "Classic Atom/VS Code balanced slate dark",
    ThemePreset::MonokaiPro => "Warm charcoal with vivid magenta, green, and gold",
    ThemePreset::GruvboxDark => "Retro warm groove with earthy cream and amber",
    ThemePreset::SolarizedDark => "Precision deep teal with balanced warm highlights",
    ThemePreset::RosePine => "Atmospheric muted rose, pine, and gold twilight",
    ThemePreset::Kanagawa => "Ink-wash indigo inspired by The Great Wave",
    ThemePreset::NightOwl => "Deep ocean navy engineered for high night legibility",
    ThemePreset::VitesseDark => "Minimalist near-black with restrained botanical tones",
    ThemePreset::GithubLight => "Clean daylight white for docs, blogs, and decks",
    ThemePreset::AcademicPrint => "Ultra-high-contrast ink tuned for vector PDF print",
    ThemePreset::CatppuccinLatte => "Soft airy pastel light with crisp contrast",
    ThemePreset::RosePineDawn => "Warm parchment paper with rose, pine, and plum",
    ThemePreset::SolarizedLight => "Classic warm cream canvas with precision accents",
    ThemePreset::GruvboxLight => "Retro warm ivory with rich earthy contrast",
    ThemePreset::VitesseLight => "Minimalist crisp paper with calm teal and olive",
  }
}

/// sRGB 24-bit color with exact WCAG 2.1 luminance and contrast ratio helpers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
  pub r: u8,
  pub g: u8,
  pub b: u8,
}

impl Color {
  /// Constructs a color from RGB bytes.
  #[must_use]
  pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
    Self { r, g, b }
  }

  /// Parses `#RRGGBB` (case-insensitive) into a [`Color`].
  #[must_use]
  pub fn from_hex(hex: &str) -> Option<Self> {
    let raw = hex.trim().strip_prefix('#')?;
    if raw.len() != 6 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
      return None;
    }
    let r = u8::from_str_radix(&raw[0..2], 16).ok()?;
    let g = u8::from_str_radix(&raw[2..4], 16).ok()?;
    let b = u8::from_str_radix(&raw[4..6], 16).ok()?;
    Some(Self { r, g, b })
  }

  /// Formats this color as lowercase `#rrggbb`.
  #[must_use]
  pub fn to_hex(self) -> String {
    format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
  }

  /// Formats this color with alpha as CSS/SVG `rgba(r,g,b,a)`.
  #[must_use]
  pub fn to_rgba(self, alpha: f32) -> String {
    let a = alpha.clamp(0.0, 1.0);
    format!("rgba({},{},{},{a:.3})", self.r, self.g, self.b)
  }

  /// Composites `self` over opaque `background` with opacity `alpha` in `[0.0, 1.0]`.
  #[must_use]
  pub fn blend_over(self, background: Self, alpha: f32) -> Self {
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let mix = |fg: u8, bg: u8| -> u8 {
      (f32::from(fg) * a + f32::from(bg) * inv)
        .round()
        .clamp(0.0, 255.0) as u8
    };
    Self {
      r: mix(self.r, background.r),
      g: mix(self.g, background.g),
      b: mix(self.b, background.b),
    }
  }

  /// WCAG 2.1 relative luminance in `[0.0, 1.0]`.
  #[must_use]
  pub fn relative_luminance(self) -> f64 {
    let lin = |channel: u8| -> f64 {
      let s = f64::from(channel) / 255.0;
      if s <= 0.04045 {
        s / 12.92
      } else {
        ((s + 0.055) / 1.055).powf(2.4)
      }
    };
    0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
  }

  /// WCAG 2.1 contrast ratio in `[1.0, 21.0]`.
  #[must_use]
  pub fn contrast_ratio(self, other: Self) -> f64 {
    let l1 = self.relative_luminance();
    let l2 = other.relative_luminance();
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
  }

  /// Linearly interpolates between `self` and `other` at `t` in `[0.0, 1.0]`.
  #[must_use]
  pub fn lerp(self, other: Self, t: f32) -> Self {
    other.blend_over(self, t)
  }
}

/// Errors produced when validating or resolving a `canvas.backdrop` linear gradient.
#[derive(Debug, Error, PartialEq)]
pub enum BackdropError {
  #[error("gradient backdrop angle must be a finite number")]
  InvalidAngle,
  #[error("gradient backdrop requires between 2 and 8 color stops (found {count})")]
  InvalidStopCount { count: usize },
  #[error("invalid hex color '{value}' in backdrop stop #{index}; expected '#RRGGBB'")]
  InvalidStopColor { index: usize, value: String },
  #[error("backdrop stop #{index} offset ({offset}) must be within 0.0..=100.0")]
  InvalidStopOffset { index: usize, offset: f32 },
  #[error("backdrop stop #{index} offset ({offset}) must be >= previous stop offset ({prev})")]
  NonMonotonicOffset {
    index: usize,
    offset: f32,
    prev: f32,
  },
  #[error("backdrop corner radius ({radius}) must be finite and within 0.0..=96.0")]
  InvalidRadius { radius: f32 },
}

/// One resolved linear-gradient stop ready for SVG `<linearGradient>` / CSS emission.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedGradientStop {
  pub color: Color,
  pub offset_pct: f32,
}

/// Resolved pure-vector linear gradient wallpaper (`canvas.backdrop`).
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedBackdrop {
  pub preset: Option<BackdropPreset>,
  pub angle_deg: f32,
  pub stops: Vec<ResolvedGradientStop>,
  pub radius: f32,
}

impl ResolvedBackdrop {
  /// Returns the curated multi-stop linear gradient for a built-in [`BackdropPreset`].
  #[must_use]
  pub fn from_preset(preset: BackdropPreset) -> Self {
    let (angle_deg, stops): (f32, &[(Color, f32)]) = match preset {
      BackdropPreset::Sunset => (
        135.0,
        &[
          (Color::rgb(0xf9, 0x73, 0x16), 0.0),
          (Color::rgb(0xec, 0x48, 0x99), 52.0),
          (Color::rgb(0x7c, 0x3a, 0xed), 100.0),
        ],
      ),
      BackdropPreset::Ocean => (
        135.0,
        &[
          (Color::rgb(0x0e, 0xa5, 0xe9), 0.0),
          (Color::rgb(0x25, 0x63, 0xeb), 52.0),
          (Color::rgb(0x1e, 0x1b, 0x4b), 100.0),
        ],
      ),
      BackdropPreset::Aurora => (
        135.0,
        &[
          (Color::rgb(0x10, 0xb9, 0x81), 0.0),
          (Color::rgb(0x06, 0xb6, 0xd4), 48.0),
          (Color::rgb(0x63, 0x66, 0xf1), 100.0),
        ],
      ),
      BackdropPreset::Midnight => (
        135.0,
        &[
          (Color::rgb(0x0f, 0x17, 0x2a), 0.0),
          (Color::rgb(0x1e, 0x1b, 0x4b), 55.0),
          (Color::rgb(0x31, 0x2e, 0x81), 100.0),
        ],
      ),
      BackdropPreset::Peach => (
        135.0,
        &[
          (Color::rgb(0xfb, 0x92, 0x3c), 0.0),
          (Color::rgb(0xf4, 0x72, 0xb6), 55.0),
          (Color::rgb(0xfd, 0xa4, 0xaf), 100.0),
        ],
      ),
      BackdropPreset::Slate => (
        135.0,
        &[
          (Color::rgb(0x33, 0x41, 0x55), 0.0),
          (Color::rgb(0x1e, 0x29, 0x3b), 55.0),
          (Color::rgb(0x0f, 0x17, 0x2a), 100.0),
        ],
      ),
      BackdropPreset::Mint => (
        135.0,
        &[
          (Color::rgb(0x34, 0xd3, 0x99), 0.0),
          (Color::rgb(0x2d, 0xd4, 0xbf), 50.0),
          (Color::rgb(0x38, 0xbd, 0xf8), 100.0),
        ],
      ),
      BackdropPreset::Lavender => (
        135.0,
        &[
          (Color::rgb(0xa7, 0x8b, 0xfa), 0.0),
          (Color::rgb(0x81, 0x8c, 0xf8), 50.0),
          (Color::rgb(0xc0, 0x84, 0xfc), 100.0),
        ],
      ),
      BackdropPreset::Hyper => (
        135.0,
        &[
          (Color::rgb(0xec, 0x48, 0x99), 0.0),
          (Color::rgb(0xef, 0x44, 0x44), 50.0),
          (Color::rgb(0xf5, 0x9e, 0x0b), 100.0),
        ],
      ),
      BackdropPreset::Ember => (
        135.0,
        &[
          (Color::rgb(0x45, 0x1a, 0x03), 0.0),
          (Color::rgb(0x9a, 0x34, 0x12), 52.0),
          (Color::rgb(0xea, 0x58, 0x0c), 100.0),
        ],
      ),
    };
    Self {
      preset: Some(preset),
      angle_deg,
      stops: stops
        .iter()
        .map(|&(color, offset_pct)| ResolvedGradientStop { color, offset_pct })
        .collect(),
      radius: 0.0,
    }
  }

  /// Validates and resolves either a built-in preset or custom linear gradient [`Backdrop`].
  pub fn resolve(backdrop: &Backdrop) -> Result<Self, BackdropError> {
    match backdrop {
      Backdrop::Preset(preset) => Ok(Self::from_preset(*preset)),
      Backdrop::Linear(custom) => {
        if !custom.angle.is_finite() {
          return Err(BackdropError::InvalidAngle);
        }
        let count = custom.stops.len();
        if !(2..=8).contains(&count) {
          return Err(BackdropError::InvalidStopCount { count });
        }
        let radius = custom.radius.unwrap_or(0.0);
        if !radius.is_finite() || !(0.0..=96.0).contains(&radius) {
          return Err(BackdropError::InvalidRadius { radius });
        }

        let mut stops = Vec::with_capacity(count);
        let mut prev_offset: Option<f32> = None;
        let denom = (count - 1) as f32;
        for (idx, stop) in custom.stops.iter().enumerate() {
          let color =
            Color::from_hex(&stop.color).ok_or_else(|| BackdropError::InvalidStopColor {
              index: idx + 1,
              value: stop.color.clone(),
            })?;
          let offset_pct = match stop.offset {
            Some(off) => {
              if !off.is_finite() || !(0.0..=100.0).contains(&off) {
                return Err(BackdropError::InvalidStopOffset {
                  index: idx + 1,
                  offset: off,
                });
              }
              off
            }
            None => (idx as f32 / denom) * 100.0,
          };
          if let Some(prev) = prev_offset
            && offset_pct < prev
          {
            return Err(BackdropError::NonMonotonicOffset {
              index: idx + 1,
              offset: offset_pct,
              prev,
            });
          }
          prev_offset = Some(offset_pct);
          stops.push(ResolvedGradientStop { color, offset_pct });
        }

        Ok(Self {
          preset: None,
          angle_deg: custom.angle.rem_euclid(360.0),
          stops,
          radius,
        })
      }
    }
  }

  /// Converts CSS gradient angle (degrees) into SVG `<linearGradient>` `(x1, y1, x2, y2)`
  /// percentages in `0.0..=100.0`.
  #[must_use]
  pub fn svg_endpoints(&self) -> (f32, f32, f32, f32) {
    let rad = self.angle_deg.to_radians();
    let dx = rad.sin();
    let dy = -rad.cos();
    let max_comp = dx.abs().max(dy.abs()).max(1e-6);
    let half = 0.5 / max_comp;
    let x1 = ((0.5 - dx * half) * 100.0).clamp(0.0, 100.0);
    let y1 = ((0.5 - dy * half) * 100.0).clamp(0.0, 100.0);
    let x2 = ((0.5 + dx * half) * 100.0).clamp(0.0, 100.0);
    let y2 = ((0.5 + dy * half) * 100.0).clamp(0.0, 100.0);
    (x1, y1, x2, y2)
  }

  /// Formats this backdrop as a standard CSS `linear-gradient(...)` string for UI swatch previews.
  #[must_use]
  pub fn css_gradient(&self) -> String {
    let stop_list: Vec<String> = self
      .stops
      .iter()
      .map(|s| format!("{} {:.0}%", s.color.to_hex(), s.offset_pct))
      .collect();
    format!(
      "linear-gradient({:.0}deg, {})",
      self.angle_deg,
      stop_list.join(", ")
    )
  }

  /// Picks crisp dark or light foreground ink maximizing minimum contrast across all gradient stops.
  #[must_use]
  pub fn contrasting_ink(&self) -> Color {
    let dark = Color::rgb(15, 23, 42);
    let light = Color::rgb(248, 250, 252);
    let min_dark = self
      .stops
      .iter()
      .map(|s| s.color.contrast_ratio(dark))
      .fold(f64::INFINITY, f64::min);
    let min_light = self
      .stops
      .iter()
      .map(|s| s.color.contrast_ratio(light))
      .fold(f64::INFINITY, f64::min);
    if min_dark >= min_light { dark } else { light }
  }
}

/// Unified metadata for a built-in [`BackdropPreset`], shared by CLI, MCP, and Studio.
#[derive(Debug, Clone, PartialEq)]
pub struct BackdropMeta {
  pub preset: BackdropPreset,
  pub id: &'static str,
  pub label: &'static str,
  pub css_gradient: String,
  pub start_color: Color,
  pub end_color: Color,
}

/// Returns single-source metadata and CSS preview string for `preset`.
#[must_use]
pub fn backdrop_meta(preset: BackdropPreset) -> BackdropMeta {
  let resolved = ResolvedBackdrop::from_preset(preset);
  let start_color = resolved
    .stops
    .first()
    .map_or(Color::rgb(0, 0, 0), |s| s.color);
  let end_color = resolved.stops.last().map_or(start_color, |s| s.color);
  BackdropMeta {
    preset,
    id: preset.id(),
    label: preset.label(),
    css_gradient: resolved.css_gradient(),
    start_color,
    end_color,
  }
}

/// Returns metadata for all 10 built-in gradient wallpaper presets.
#[must_use]
pub fn builtin_backdrops() -> Vec<BackdropMeta> {
  BackdropPreset::ALL
    .iter()
    .copied()
    .map(backdrop_meta)
    .collect()
}

/// Errors produced when applying `theme.tokens` color overrides.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ThemeError {
  #[error("unknown theme token '{key}'; valid tokens: {}", WHITELISTED_TOKENS.join(", "))]
  UnknownToken { key: String },
  #[error("invalid hex color '{value}' for theme token '{key}'; expected '#RRGGBB'")]
  InvalidColor { key: String, value: String },
}

/// Whitelisted `theme.tokens` override keys supported by IR v0.1.
pub const WHITELISTED_TOKENS: &[&str] = &[
  "canvas_bg",
  "card_bg",
  "chrome_bg",
  "terminal_bg",
  "border",
  "text_fg",
  "gutter_fg",
  "title_fg",
  "subtitle_fg",
  "accent",
  "info",
  "warning",
  "danger",
  "success",
  "comment",
  "keyword",
  "string",
  "number",
  "function",
  "type_name",
  "constant",
  "operator",
  "variable",
  "attribute",
  "macro_name",
  "punctuation",
  "tag",
];

/// Palette for a semantic [`Tone`] (`accent`/`info`/`warning`/`danger`/`success`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TonePalette {
  pub stroke: Color,
  pub fill: Color,
  pub fill_opacity: f32,
  pub badge_bg: Color,
  pub badge_fg: Color,
  pub label_fg: Color,
}

/// Semantic syntax-highlighting token palette tuned per theme for WCAG-AA contrast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntaxPalette {
  pub plain: Color,
  pub comment: Color,
  pub keyword: Color,
  pub string: Color,
  pub number: Color,
  pub function: Color,
  pub type_name: Color,
  pub constant: Color,
  pub operator: Color,
  pub variable: Color,
  pub attribute: Color,
  pub macro_name: Color,
  pub punctuation: Color,
  pub tag: Color,
}

/// Complete resolved palette consumed by highlighter, layout, lint, and SVG renderer.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTheme {
  pub preset: ThemePreset,
  pub is_light: bool,
  pub canvas_bg: Color,
  pub card_bg: Color,
  pub chrome_bg: Color,
  pub terminal_bg: Color,
  pub border: Color,
  pub gutter_fg: Color,
  pub title_fg: Color,
  pub subtitle_fg: Color,
  pub text_fg: Color,
  pub fold_bg: Color,
  pub fold_fg: Color,
  pub diff_added_bg: Color,
  pub diff_added_word_bg: Color,
  pub diff_added_fg: Color,
  pub diff_removed_bg: Color,
  pub diff_removed_word_bg: Color,
  pub diff_removed_fg: Color,
  pub diff_modified_bg: Color,
  pub diff_modified_fg: Color,
  pub tones: [TonePalette; 5],
  pub syntax: SyntaxPalette,
  pub ansi: [Color; 16],
  pub shadow_color: Color,
  pub default_dim_opacity: f32,
}

impl ResolvedTheme {
  /// Returns the base resolved palette for a built-in [`ThemePreset`].
  #[must_use]
  pub fn from_preset(preset: ThemePreset) -> Self {
    match preset {
      ThemePreset::TokyoNight => tokyo_night(),
      ThemePreset::CatppuccinMocha => catppuccin_mocha(),
      ThemePreset::GithubDark => github_dark(),
      ThemePreset::Dracula => dracula(),
      ThemePreset::Nord => nord(),
      ThemePreset::OneDarkPro => one_dark_pro(),
      ThemePreset::MonokaiPro => monokai_pro(),
      ThemePreset::GruvboxDark => gruvbox_dark(),
      ThemePreset::SolarizedDark => solarized_dark(),
      ThemePreset::RosePine => rose_pine(),
      ThemePreset::Kanagawa => kanagawa(),
      ThemePreset::NightOwl => night_owl(),
      ThemePreset::VitesseDark => vitesse_dark(),
      ThemePreset::GithubLight => github_light(),
      ThemePreset::AcademicPrint => academic_print(),
      ThemePreset::CatppuccinLatte => catppuccin_latte(),
      ThemePreset::RosePineDawn => rose_pine_dawn(),
      ThemePreset::SolarizedLight => solarized_light(),
      ThemePreset::GruvboxLight => gruvbox_light(),
      ThemePreset::VitesseLight => vitesse_light(),
    }
  }

  /// Resolves a [`ThemeConfig`] including whitelisted `theme.tokens` overrides.
  pub fn resolve(config: &ThemeConfig) -> Result<Self, ThemeError> {
    let mut theme = Self::from_preset(config.preset);
    for (key, value) in &config.tokens {
      let color = Color::from_hex(value).ok_or_else(|| ThemeError::InvalidColor {
        key: key.clone(),
        value: value.clone(),
      })?;
      theme.apply_token(key, color)?;
    }
    Ok(theme)
  }

  /// Looks up the [`TonePalette`] for a semantic [`Tone`].
  #[must_use]
  pub const fn tone(&self, tone: Tone) -> TonePalette {
    self.tones[tone_index(tone)]
  }

  /// Computes the tinted callout pill background behind inline/side annotation text,
  /// calibrated to preserve WCAG-AA (`>= 4.5:1`) contrast across all 20 built-in themes.
  #[must_use]
  pub fn callout_pill_bg(&self, tone: Tone) -> Color {
    let pal = self.tone(tone);
    pal
      .fill
      .blend_over(self.card_bg, if self.is_light { 0.11 } else { 0.21 })
  }

  /// Returns the callout text ink for `tone`, automatically nudging toward `title_fg`
  /// when needed so callout captions always stay crisp (`>= 5.2:1` WCAG-AA) on `callout_pill_bg`.
  #[must_use]
  pub fn callout_label_fg(&self, tone: Tone) -> Color {
    let pal = self.tone(tone);
    let pill_bg = self.callout_pill_bg(tone);
    if pal.label_fg.contrast_ratio(pill_bg) >= 5.2 {
      return pal.label_fg;
    }
    let anchor = self.title_fg;
    for step in 1..=8 {
      let candidate = pal.label_fg.lerp(anchor, (step as f32) / 8.0);
      if candidate.contrast_ratio(pill_bg) >= 5.2 {
        return candidate;
      }
    }
    anchor
  }

  fn apply_token(&mut self, key: &str, color: Color) -> Result<(), ThemeError> {
    match key {
      "canvas_bg" => self.canvas_bg = color,
      "card_bg" => self.card_bg = color,
      "chrome_bg" => self.chrome_bg = color,
      "terminal_bg" => self.terminal_bg = color,
      "border" => self.border = color,
      "text_fg" => {
        self.text_fg = color;
        self.syntax.plain = color;
      }
      "gutter_fg" => self.gutter_fg = color,
      "title_fg" => self.title_fg = color,
      "subtitle_fg" => self.subtitle_fg = color,
      "accent" => self.override_tone(Tone::Accent, color),
      "info" => self.override_tone(Tone::Info, color),
      "warning" => self.override_tone(Tone::Warning, color),
      "danger" => self.override_tone(Tone::Danger, color),
      "success" => self.override_tone(Tone::Success, color),
      "comment" => self.syntax.comment = color,
      "keyword" => self.syntax.keyword = color,
      "string" => self.syntax.string = color,
      "number" => self.syntax.number = color,
      "function" => self.syntax.function = color,
      "type_name" => self.syntax.type_name = color,
      "constant" => self.syntax.constant = color,
      "operator" => self.syntax.operator = color,
      "variable" => self.syntax.variable = color,
      "attribute" => self.syntax.attribute = color,
      "macro_name" => self.syntax.macro_name = color,
      "punctuation" => self.syntax.punctuation = color,
      "tag" => self.syntax.tag = color,
      _ => {
        return Err(ThemeError::UnknownToken {
          key: key.to_string(),
        });
      }
    }
    Ok(())
  }

  fn override_tone(&mut self, tone: Tone, color: Color) {
    let slot = &mut self.tones[tone_index(tone)];
    slot.stroke = color;
    slot.fill = color;
    slot.badge_bg = color;
    slot.label_fg = color;
    // Choose whichever of dark/white gives higher contrast on the new badge color.
    let dark = Color::rgb(15, 23, 42);
    let light = Color::rgb(255, 255, 255);
    slot.badge_fg = if color.contrast_ratio(dark) >= color.contrast_ratio(light) {
      dark
    } else {
      light
    };
  }
}

const fn tone_index(tone: Tone) -> usize {
  match tone {
    Tone::Accent => 0,
    Tone::Info => 1,
    Tone::Warning => 2,
    Tone::Danger => 3,
    Tone::Success => 4,
  }
}

fn make_tone(stroke: Color, fill_opacity: f32, is_light: bool) -> TonePalette {
  let dark_ink = Color::rgb(15, 23, 42);
  let white_ink = Color::rgb(255, 255, 255);
  let badge_fg = if stroke.contrast_ratio(dark_ink) >= stroke.contrast_ratio(white_ink) {
    dark_ink
  } else {
    white_ink
  };
  let label_fg = if is_light {
    stroke
  } else {
    // Lift dark-mode label hue slightly for crisp legibility on dark surfaces.
    stroke.blend_over(white_ink, 0.88)
  };
  TonePalette {
    stroke,
    fill: stroke,
    fill_opacity,
    badge_bg: stroke,
    badge_fg,
    label_fg,
  }
}

fn dark_ansi_palette() -> [Color; 16] {
  [
    Color::rgb(65, 72, 104),   // 0 black (lifted for dark terminal)
    Color::rgb(247, 118, 142), // 1 red
    Color::rgb(158, 206, 106), // 2 green
    Color::rgb(224, 175, 104), // 3 yellow
    Color::rgb(122, 162, 247), // 4 blue
    Color::rgb(187, 154, 247), // 5 magenta
    Color::rgb(125, 207, 255), // 6 cyan
    Color::rgb(192, 202, 245), // 7 white
    Color::rgb(138, 149, 194), // 8 bright black
    Color::rgb(255, 148, 168), // 9 bright red
    Color::rgb(185, 232, 134), // 10 bright green
    Color::rgb(245, 205, 135), // 11 bright yellow
    Color::rgb(154, 188, 255), // 12 bright blue
    Color::rgb(210, 182, 255), // 13 bright magenta
    Color::rgb(164, 226, 255), // 14 bright cyan
    Color::rgb(236, 242, 255), // 15 bright white
  ]
}

fn light_ansi_palette() -> [Color; 16] {
  [
    Color::rgb(31, 35, 40),   // 0 black
    Color::rgb(180, 35, 24),  // 1 red
    Color::rgb(17, 99, 41),   // 2 green
    Color::rgb(154, 83, 0),   // 3 yellow
    Color::rgb(9, 105, 218),  // 4 blue
    Color::rgb(130, 80, 223), // 5 magenta
    Color::rgb(14, 116, 144), // 6 cyan
    Color::rgb(87, 96, 106),  // 7 white (muted ink on light bg)
    Color::rgb(72, 79, 88),   // 8 bright black
    Color::rgb(207, 34, 46),  // 9 bright red
    Color::rgb(26, 127, 55),  // 10 bright green
    Color::rgb(130, 71, 0),   // 11 bright yellow
    Color::rgb(5, 80, 174),   // 12 bright blue
    Color::rgb(102, 57, 186), // 13 bright magenta
    Color::rgb(12, 95, 120),  // 14 bright cyan
    Color::rgb(36, 41, 47),   // 15 bright white
  ]
}

fn tokyo_night() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::TokyoNight,
    is_light: false,
    canvas_bg: Color::rgb(18, 20, 31),
    card_bg: Color::rgb(26, 27, 38),
    chrome_bg: Color::rgb(22, 23, 33),
    terminal_bg: Color::rgb(19, 20, 30),
    border: Color::rgb(54, 60, 88),
    gutter_fg: Color::rgb(120, 130, 170),
    title_fg: Color::rgb(226, 232, 255),
    subtitle_fg: Color::rgb(154, 165, 206),
    text_fg: Color::rgb(205, 214, 244),
    fold_bg: Color::rgb(36, 40, 59),
    fold_fg: Color::rgb(154, 165, 206),
    diff_added_bg: Color::rgb(32, 54, 44),
    diff_added_word_bg: Color::rgb(46, 94, 66),
    diff_added_fg: Color::rgb(158, 206, 106),
    diff_removed_bg: Color::rgb(62, 33, 44),
    diff_removed_word_bg: Color::rgb(112, 46, 62),
    diff_removed_fg: Color::rgb(247, 118, 142),
    diff_modified_bg: Color::rgb(54, 48, 34),
    diff_modified_fg: Color::rgb(224, 175, 104),
    tones: [
      make_tone(Color::rgb(122, 162, 247), 0.14, false), // Accent
      make_tone(Color::rgb(125, 207, 255), 0.14, false), // Info
      make_tone(Color::rgb(224, 175, 104), 0.15, false), // Warning
      make_tone(Color::rgb(247, 118, 142), 0.16, false), // Danger
      make_tone(Color::rgb(158, 206, 106), 0.14, false), // Success
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(205, 214, 244),
      comment: Color::rgb(138, 149, 194),
      keyword: Color::rgb(187, 154, 247),
      string: Color::rgb(158, 206, 106),
      number: Color::rgb(255, 158, 100),
      function: Color::rgb(122, 162, 247),
      type_name: Color::rgb(115, 218, 202),
      constant: Color::rgb(255, 158, 100),
      operator: Color::rgb(137, 221, 255),
      variable: Color::rgb(205, 214, 244),
      attribute: Color::rgb(224, 175, 104),
      macro_name: Color::rgb(125, 207, 255),
      punctuation: Color::rgb(169, 177, 214),
      tag: Color::rgb(247, 118, 142),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(6, 8, 15),
    default_dim_opacity: ThemePreset::TokyoNight.default_dim_opacity(),
  }
}

fn catppuccin_mocha() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::CatppuccinMocha,
    is_light: false,
    canvas_bg: Color::rgb(17, 17, 27),
    card_bg: Color::rgb(30, 30, 46),
    chrome_bg: Color::rgb(24, 24, 37),
    terminal_bg: Color::rgb(20, 20, 32),
    border: Color::rgb(69, 71, 90),
    gutter_fg: Color::rgb(137, 143, 174),
    title_fg: Color::rgb(230, 236, 255),
    subtitle_fg: Color::rgb(166, 173, 200),
    text_fg: Color::rgb(205, 214, 244),
    fold_bg: Color::rgb(42, 43, 62),
    fold_fg: Color::rgb(166, 173, 200),
    diff_added_bg: Color::rgb(36, 58, 48),
    diff_added_word_bg: Color::rgb(52, 98, 72),
    diff_added_fg: Color::rgb(166, 227, 161),
    diff_removed_bg: Color::rgb(66, 36, 48),
    diff_removed_word_bg: Color::rgb(118, 50, 70),
    diff_removed_fg: Color::rgb(243, 139, 168),
    diff_modified_bg: Color::rgb(62, 54, 38),
    diff_modified_fg: Color::rgb(249, 226, 175),
    tones: [
      make_tone(Color::rgb(203, 166, 247), 0.14, false), // Accent (mauve)
      make_tone(Color::rgb(137, 220, 235), 0.14, false), // Info (sky)
      make_tone(Color::rgb(249, 226, 175), 0.14, false), // Warning (yellow)
      make_tone(Color::rgb(243, 139, 168), 0.16, false), // Danger (red)
      make_tone(Color::rgb(166, 227, 161), 0.14, false), // Success (green)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(205, 214, 244),
      comment: Color::rgb(147, 153, 178),
      keyword: Color::rgb(203, 166, 247),
      string: Color::rgb(166, 227, 161),
      number: Color::rgb(250, 179, 135),
      function: Color::rgb(137, 180, 250),
      type_name: Color::rgb(249, 226, 175),
      constant: Color::rgb(250, 179, 135),
      operator: Color::rgb(137, 220, 235),
      variable: Color::rgb(205, 214, 244),
      attribute: Color::rgb(249, 226, 175),
      macro_name: Color::rgb(148, 226, 213),
      punctuation: Color::rgb(186, 194, 222),
      tag: Color::rgb(243, 139, 168),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(8, 8, 16),
    default_dim_opacity: ThemePreset::CatppuccinMocha.default_dim_opacity(),
  }
}

fn github_dark() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::GithubDark,
    is_light: false,
    canvas_bg: Color::rgb(1, 4, 9),
    card_bg: Color::rgb(13, 17, 23),
    chrome_bg: Color::rgb(22, 27, 34),
    terminal_bg: Color::rgb(9, 12, 17),
    border: Color::rgb(48, 54, 61),
    gutter_fg: Color::rgb(125, 133, 144),
    title_fg: Color::rgb(240, 246, 252),
    subtitle_fg: Color::rgb(139, 148, 158),
    text_fg: Color::rgb(230, 237, 243),
    fold_bg: Color::rgb(28, 33, 40),
    fold_fg: Color::rgb(139, 148, 158),
    diff_added_bg: Color::rgb(20, 48, 32),
    diff_added_word_bg: Color::rgb(35, 92, 54),
    diff_added_fg: Color::rgb(86, 211, 100),
    diff_removed_bg: Color::rgb(62, 24, 28),
    diff_removed_word_bg: Color::rgb(122, 40, 46),
    diff_removed_fg: Color::rgb(255, 123, 114),
    diff_modified_bg: Color::rgb(54, 42, 18),
    diff_modified_fg: Color::rgb(227, 179, 65),
    tones: [
      make_tone(Color::rgb(88, 166, 255), 0.14, false), // Accent
      make_tone(Color::rgb(121, 192, 255), 0.14, false), // Info
      make_tone(Color::rgb(227, 179, 65), 0.15, false), // Warning
      make_tone(Color::rgb(255, 123, 114), 0.16, false), // Danger
      make_tone(Color::rgb(86, 211, 100), 0.14, false), // Success
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(230, 237, 243),
      comment: Color::rgb(139, 148, 158),
      keyword: Color::rgb(255, 123, 114),
      string: Color::rgb(165, 214, 255),
      number: Color::rgb(121, 192, 255),
      function: Color::rgb(210, 168, 255),
      type_name: Color::rgb(255, 166, 87),
      constant: Color::rgb(121, 192, 255),
      operator: Color::rgb(121, 192, 255),
      variable: Color::rgb(230, 237, 243),
      attribute: Color::rgb(255, 166, 87),
      macro_name: Color::rgb(126, 231, 135),
      punctuation: Color::rgb(177, 186, 196),
      tag: Color::rgb(126, 231, 135),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(1, 4, 9),
    default_dim_opacity: ThemePreset::GithubDark.default_dim_opacity(),
  }
}

fn github_light() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::GithubLight,
    is_light: true,
    canvas_bg: Color::rgb(246, 248, 250),
    card_bg: Color::rgb(255, 255, 255),
    chrome_bg: Color::rgb(243, 245, 248),
    terminal_bg: Color::rgb(246, 248, 250),
    border: Color::rgb(208, 215, 222),
    gutter_fg: Color::rgb(96, 106, 116),
    title_fg: Color::rgb(31, 35, 40),
    subtitle_fg: Color::rgb(87, 96, 106),
    text_fg: Color::rgb(31, 35, 40),
    fold_bg: Color::rgb(238, 242, 247),
    fold_fg: Color::rgb(72, 79, 88),
    diff_added_bg: Color::rgb(226, 247, 233),
    diff_added_word_bg: Color::rgb(172, 232, 188),
    diff_added_fg: Color::rgb(17, 99, 41),
    diff_removed_bg: Color::rgb(255, 232, 230),
    diff_removed_word_bg: Color::rgb(255, 194, 190),
    diff_removed_fg: Color::rgb(180, 35, 24),
    diff_modified_bg: Color::rgb(255, 244, 214),
    diff_modified_fg: Color::rgb(138, 75, 8),
    tones: [
      make_tone(Color::rgb(9, 105, 218), 0.10, true), // Accent
      make_tone(Color::rgb(12, 102, 130), 0.10, true), // Info
      make_tone(Color::rgb(138, 75, 8), 0.11, true),  // Warning
      make_tone(Color::rgb(180, 35, 24), 0.11, true), // Danger
      make_tone(Color::rgb(17, 99, 41), 0.10, true),  // Success
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(31, 35, 40),
      comment: Color::rgb(87, 96, 106),
      keyword: Color::rgb(190, 28, 42),
      string: Color::rgb(10, 48, 105),
      number: Color::rgb(5, 80, 174),
      function: Color::rgb(102, 57, 186),
      type_name: Color::rgb(149, 56, 0),
      constant: Color::rgb(5, 80, 174),
      operator: Color::rgb(5, 80, 174),
      variable: Color::rgb(31, 35, 40),
      attribute: Color::rgb(149, 56, 0),
      macro_name: Color::rgb(17, 99, 41),
      punctuation: Color::rgb(72, 79, 88),
      tag: Color::rgb(17, 99, 41),
    },
    ansi: light_ansi_palette(),
    shadow_color: Color::rgb(31, 35, 40),
    default_dim_opacity: ThemePreset::GithubLight.default_dim_opacity(),
  }
}

fn academic_print() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::AcademicPrint,
    is_light: true,
    canvas_bg: Color::rgb(255, 255, 255),
    card_bg: Color::rgb(252, 252, 253),
    chrome_bg: Color::rgb(241, 244, 248),
    terminal_bg: Color::rgb(245, 247, 250),
    border: Color::rgb(180, 190, 202),
    gutter_fg: Color::rgb(84, 94, 106),
    title_fg: Color::rgb(15, 23, 42),
    subtitle_fg: Color::rgb(71, 85, 105),
    text_fg: Color::rgb(15, 23, 42),
    fold_bg: Color::rgb(236, 240, 246),
    fold_fg: Color::rgb(64, 76, 92),
    diff_added_bg: Color::rgb(230, 246, 236),
    diff_added_word_bg: Color::rgb(182, 228, 198),
    diff_added_fg: Color::rgb(15, 92, 42),
    diff_removed_bg: Color::rgb(252, 234, 234),
    diff_removed_word_bg: Color::rgb(246, 196, 196),
    diff_removed_fg: Color::rgb(166, 28, 28),
    diff_modified_bg: Color::rgb(252, 244, 220),
    diff_modified_fg: Color::rgb(132, 72, 6),
    tones: [
      make_tone(Color::rgb(29, 78, 216), 0.08, true), // Accent
      make_tone(Color::rgb(14, 98, 128), 0.08, true), // Info
      make_tone(Color::rgb(132, 72, 6), 0.09, true),  // Warning
      make_tone(Color::rgb(166, 28, 28), 0.09, true), // Danger
      make_tone(Color::rgb(15, 92, 42), 0.08, true),  // Success
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(15, 23, 42),
      comment: Color::rgb(78, 90, 104),
      keyword: Color::rgb(153, 27, 46),
      string: Color::rgb(15, 86, 62),
      number: Color::rgb(29, 78, 216),
      function: Color::rgb(88, 28, 135),
      type_name: Color::rgb(124, 45, 18),
      constant: Color::rgb(29, 78, 216),
      operator: Color::rgb(30, 58, 138),
      variable: Color::rgb(15, 23, 42),
      attribute: Color::rgb(124, 45, 18),
      macro_name: Color::rgb(15, 92, 42),
      punctuation: Color::rgb(51, 65, 85),
      tag: Color::rgb(15, 92, 42),
    },
    ansi: light_ansi_palette(),
    shadow_color: Color::rgb(15, 23, 42),
    default_dim_opacity: ThemePreset::AcademicPrint.default_dim_opacity(),
  }
}

fn dracula() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::Dracula,
    is_light: false,
    canvas_bg: Color::rgb(24, 25, 34),
    card_bg: Color::rgb(40, 42, 54),
    chrome_bg: Color::rgb(33, 34, 44),
    terminal_bg: Color::rgb(29, 30, 39),
    border: Color::rgb(68, 71, 90),
    gutter_fg: Color::rgb(142, 152, 198),
    title_fg: Color::rgb(248, 248, 242),
    subtitle_fg: Color::rgb(180, 186, 214),
    text_fg: Color::rgb(248, 248, 242),
    fold_bg: Color::rgb(52, 55, 70),
    fold_fg: Color::rgb(189, 196, 224),
    diff_added_bg: Color::rgb(34, 62, 48),
    diff_added_word_bg: Color::rgb(48, 102, 72),
    diff_added_fg: Color::rgb(80, 250, 123),
    diff_removed_bg: Color::rgb(74, 36, 46),
    diff_removed_word_bg: Color::rgb(124, 50, 66),
    diff_removed_fg: Color::rgb(255, 122, 122),
    diff_modified_bg: Color::rgb(66, 62, 40),
    diff_modified_fg: Color::rgb(241, 250, 140),
    tones: [
      make_tone(Color::rgb(189, 147, 249), 0.15, false), // Accent (purple)
      make_tone(Color::rgb(139, 233, 253), 0.14, false), // Info (cyan)
      make_tone(Color::rgb(255, 184, 108), 0.15, false), // Warning (orange)
      make_tone(Color::rgb(255, 118, 118), 0.16, false), // Danger (red)
      make_tone(Color::rgb(80, 250, 123), 0.14, false),  // Success (green)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(248, 248, 242),
      comment: Color::rgb(154, 166, 214),
      keyword: Color::rgb(255, 121, 198),
      string: Color::rgb(241, 250, 140),
      number: Color::rgb(189, 147, 249),
      function: Color::rgb(80, 250, 123),
      type_name: Color::rgb(139, 233, 253),
      constant: Color::rgb(189, 147, 249),
      operator: Color::rgb(255, 121, 198),
      variable: Color::rgb(248, 248, 242),
      attribute: Color::rgb(255, 184, 108),
      macro_name: Color::rgb(139, 233, 253),
      punctuation: Color::rgb(206, 212, 230),
      tag: Color::rgb(255, 121, 198),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(10, 11, 16),
    default_dim_opacity: ThemePreset::Dracula.default_dim_opacity(),
  }
}

fn nord() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::Nord,
    is_light: false,
    canvas_bg: Color::rgb(35, 40, 50),
    card_bg: Color::rgb(46, 52, 64),
    chrome_bg: Color::rgb(39, 44, 55),
    terminal_bg: Color::rgb(36, 41, 51),
    border: Color::rgb(76, 86, 106),
    gutter_fg: Color::rgb(156, 169, 192),
    title_fg: Color::rgb(236, 239, 244),
    subtitle_fg: Color::rgb(184, 194, 212),
    text_fg: Color::rgb(236, 239, 244),
    fold_bg: Color::rgb(59, 66, 82),
    fold_fg: Color::rgb(204, 212, 226),
    diff_added_bg: Color::rgb(46, 66, 58),
    diff_added_word_bg: Color::rgb(66, 100, 82),
    diff_added_fg: Color::rgb(163, 190, 140),
    diff_removed_bg: Color::rgb(76, 48, 56),
    diff_removed_word_bg: Color::rgb(118, 66, 76),
    diff_removed_fg: Color::rgb(235, 142, 150),
    diff_modified_bg: Color::rgb(74, 68, 50),
    diff_modified_fg: Color::rgb(235, 203, 139),
    tones: [
      make_tone(Color::rgb(136, 192, 208), 0.15, false), // Accent (frost)
      make_tone(Color::rgb(143, 188, 187), 0.14, false), // Info (teal frost)
      make_tone(Color::rgb(235, 203, 139), 0.15, false), // Warning (aurora yellow)
      make_tone(Color::rgb(235, 142, 150), 0.16, false), // Danger (aurora red lifted)
      make_tone(Color::rgb(163, 190, 140), 0.14, false), // Success (aurora green)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(236, 239, 244),
      comment: Color::rgb(164, 177, 198),
      keyword: Color::rgb(145, 182, 222),
      string: Color::rgb(163, 190, 140),
      number: Color::rgb(206, 170, 200),
      function: Color::rgb(136, 192, 208),
      type_name: Color::rgb(143, 188, 187),
      constant: Color::rgb(206, 170, 200),
      operator: Color::rgb(145, 182, 222),
      variable: Color::rgb(229, 233, 240),
      attribute: Color::rgb(226, 160, 132),
      macro_name: Color::rgb(235, 203, 139),
      punctuation: Color::rgb(194, 204, 220),
      tag: Color::rgb(235, 142, 150),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(16, 20, 28),
    default_dim_opacity: ThemePreset::Nord.default_dim_opacity(),
  }
}

fn one_dark_pro() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::OneDarkPro,
    is_light: false,
    canvas_bg: Color::rgb(28, 31, 38),
    card_bg: Color::rgb(40, 44, 52),
    chrome_bg: Color::rgb(33, 37, 43),
    terminal_bg: Color::rgb(30, 34, 40),
    border: Color::rgb(62, 68, 81),
    gutter_fg: Color::rgb(146, 155, 172),
    title_fg: Color::rgb(234, 238, 246),
    subtitle_fg: Color::rgb(174, 182, 196),
    text_fg: Color::rgb(214, 220, 232),
    fold_bg: Color::rgb(52, 57, 68),
    fold_fg: Color::rgb(184, 192, 206),
    diff_added_bg: Color::rgb(38, 58, 44),
    diff_added_word_bg: Color::rgb(54, 94, 62),
    diff_added_fg: Color::rgb(152, 195, 121),
    diff_removed_bg: Color::rgb(68, 38, 44),
    diff_removed_word_bg: Color::rgb(116, 54, 62),
    diff_removed_fg: Color::rgb(235, 126, 134),
    diff_modified_bg: Color::rgb(66, 58, 38),
    diff_modified_fg: Color::rgb(229, 192, 123),
    tones: [
      make_tone(Color::rgb(97, 175, 239), 0.15, false), // Accent (blue)
      make_tone(Color::rgb(86, 182, 194), 0.14, false), // Info (cyan)
      make_tone(Color::rgb(229, 192, 123), 0.15, false), // Warning (yellow)
      make_tone(Color::rgb(235, 126, 134), 0.16, false), // Danger (coral)
      make_tone(Color::rgb(152, 195, 121), 0.14, false), // Success (green)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(214, 220, 232),
      comment: Color::rgb(154, 163, 180),
      keyword: Color::rgb(206, 136, 228),
      string: Color::rgb(152, 195, 121),
      number: Color::rgb(218, 164, 114),
      function: Color::rgb(110, 182, 244),
      type_name: Color::rgb(229, 192, 123),
      constant: Color::rgb(218, 164, 114),
      operator: Color::rgb(96, 192, 204),
      variable: Color::rgb(214, 220, 232),
      attribute: Color::rgb(218, 164, 114),
      macro_name: Color::rgb(96, 192, 204),
      punctuation: Color::rgb(184, 192, 206),
      tag: Color::rgb(235, 126, 134),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(12, 14, 18),
    default_dim_opacity: ThemePreset::OneDarkPro.default_dim_opacity(),
  }
}

fn monokai_pro() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::MonokaiPro,
    is_light: false,
    canvas_bg: Color::rgb(31, 28, 32),
    card_bg: Color::rgb(45, 42, 46),
    chrome_bg: Color::rgb(37, 34, 38),
    terminal_bg: Color::rgb(34, 31, 35),
    border: Color::rgb(74, 70, 76),
    gutter_fg: Color::rgb(156, 152, 160),
    title_fg: Color::rgb(252, 252, 250),
    subtitle_fg: Color::rgb(188, 184, 190),
    text_fg: Color::rgb(252, 252, 250),
    fold_bg: Color::rgb(58, 54, 60),
    fold_fg: Color::rgb(198, 194, 200),
    diff_added_bg: Color::rgb(46, 62, 44),
    diff_added_word_bg: Color::rgb(70, 102, 58),
    diff_added_fg: Color::rgb(169, 220, 118),
    diff_removed_bg: Color::rgb(74, 38, 48),
    diff_removed_word_bg: Color::rgb(124, 52, 70),
    diff_removed_fg: Color::rgb(255, 112, 146),
    diff_modified_bg: Color::rgb(72, 62, 38),
    diff_modified_fg: Color::rgb(255, 216, 102),
    tones: [
      make_tone(Color::rgb(255, 216, 102), 0.14, false), // Accent (gold)
      make_tone(Color::rgb(120, 220, 232), 0.14, false), // Info (cyan)
      make_tone(Color::rgb(252, 152, 103), 0.15, false), // Warning (orange)
      make_tone(Color::rgb(255, 112, 146), 0.16, false), // Danger (magenta-red)
      make_tone(Color::rgb(169, 220, 118), 0.14, false), // Success (green)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(252, 252, 250),
      comment: Color::rgb(164, 160, 168),
      keyword: Color::rgb(255, 112, 146),
      string: Color::rgb(255, 216, 102),
      number: Color::rgb(184, 170, 248),
      function: Color::rgb(169, 220, 118),
      type_name: Color::rgb(120, 220, 232),
      constant: Color::rgb(184, 170, 248),
      operator: Color::rgb(255, 112, 146),
      variable: Color::rgb(252, 252, 250),
      attribute: Color::rgb(252, 152, 103),
      macro_name: Color::rgb(120, 220, 232),
      punctuation: Color::rgb(200, 196, 202),
      tag: Color::rgb(255, 112, 146),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(12, 10, 14),
    default_dim_opacity: ThemePreset::MonokaiPro.default_dim_opacity(),
  }
}

fn gruvbox_dark() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::GruvboxDark,
    is_light: false,
    canvas_bg: Color::rgb(29, 32, 33),
    card_bg: Color::rgb(40, 40, 40),
    chrome_bg: Color::rgb(33, 33, 33),
    terminal_bg: Color::rgb(29, 32, 33),
    border: Color::rgb(80, 73, 69),
    gutter_fg: Color::rgb(168, 153, 132),
    title_fg: Color::rgb(249, 245, 215),
    subtitle_fg: Color::rgb(189, 174, 147),
    text_fg: Color::rgb(235, 219, 178),
    fold_bg: Color::rgb(56, 52, 50),
    fold_fg: Color::rgb(204, 190, 162),
    diff_added_bg: Color::rgb(48, 56, 36),
    diff_added_word_bg: Color::rgb(78, 92, 46),
    diff_added_fg: Color::rgb(184, 187, 38),
    diff_removed_bg: Color::rgb(74, 38, 34),
    diff_removed_word_bg: Color::rgb(122, 52, 44),
    diff_removed_fg: Color::rgb(251, 114, 96),
    diff_modified_bg: Color::rgb(70, 56, 32),
    diff_modified_fg: Color::rgb(250, 189, 47),
    tones: [
      make_tone(Color::rgb(250, 189, 47), 0.15, false), // Accent (yellow)
      make_tone(Color::rgb(131, 165, 152), 0.14, false), // Info (blue-aqua)
      make_tone(Color::rgb(254, 146, 58), 0.15, false), // Warning (orange)
      make_tone(Color::rgb(251, 114, 96), 0.16, false), // Danger (red)
      make_tone(Color::rgb(184, 187, 38), 0.14, false), // Success (green)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(235, 219, 178),
      comment: Color::rgb(168, 153, 132),
      keyword: Color::rgb(251, 114, 96),
      string: Color::rgb(184, 187, 38),
      number: Color::rgb(218, 146, 168),
      function: Color::rgb(142, 192, 124),
      type_name: Color::rgb(250, 189, 47),
      constant: Color::rgb(218, 146, 168),
      operator: Color::rgb(254, 146, 58),
      variable: Color::rgb(235, 219, 178),
      attribute: Color::rgb(131, 165, 152),
      macro_name: Color::rgb(142, 192, 124),
      punctuation: Color::rgb(202, 188, 158),
      tag: Color::rgb(251, 114, 96),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(14, 14, 14),
    default_dim_opacity: ThemePreset::GruvboxDark.default_dim_opacity(),
  }
}

fn solarized_dark() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::SolarizedDark,
    is_light: false,
    canvas_bg: Color::rgb(0, 32, 41),
    card_bg: Color::rgb(0, 43, 54),
    chrome_bg: Color::rgb(7, 54, 66),
    terminal_bg: Color::rgb(0, 35, 44),
    border: Color::rgb(30, 82, 96),
    gutter_fg: Color::rgb(142, 165, 168),
    title_fg: Color::rgb(253, 246, 227),
    subtitle_fg: Color::rgb(168, 188, 190),
    text_fg: Color::rgb(238, 232, 213),
    fold_bg: Color::rgb(7, 54, 66),
    fold_fg: Color::rgb(184, 200, 198),
    diff_added_bg: Color::rgb(16, 66, 52),
    diff_added_word_bg: Color::rgb(32, 104, 72),
    diff_added_fg: Color::rgb(164, 194, 58),
    diff_removed_bg: Color::rgb(70, 38, 46),
    diff_removed_word_bg: Color::rgb(116, 54, 62),
    diff_removed_fg: Color::rgb(244, 112, 108),
    diff_modified_bg: Color::rgb(58, 58, 30),
    diff_modified_fg: Color::rgb(218, 174, 48),
    tones: [
      make_tone(Color::rgb(82, 176, 240), 0.15, false), // Accent (blue)
      make_tone(Color::rgb(72, 196, 188), 0.14, false), // Info (cyan)
      make_tone(Color::rgb(218, 174, 48), 0.15, false), // Warning (yellow)
      make_tone(Color::rgb(244, 112, 108), 0.16, false), // Danger (red)
      make_tone(Color::rgb(164, 194, 58), 0.14, false), // Success (green)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(238, 232, 213),
      comment: Color::rgb(154, 176, 178),
      keyword: Color::rgb(164, 194, 58),
      string: Color::rgb(72, 196, 188),
      number: Color::rgb(240, 128, 176),
      function: Color::rgb(82, 176, 240),
      type_name: Color::rgb(218, 174, 48),
      constant: Color::rgb(164, 168, 244),
      operator: Color::rgb(242, 132, 82),
      variable: Color::rgb(238, 232, 213),
      attribute: Color::rgb(242, 132, 82),
      macro_name: Color::rgb(164, 168, 244),
      punctuation: Color::rgb(186, 200, 196),
      tag: Color::rgb(244, 112, 108),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(0, 18, 24),
    default_dim_opacity: ThemePreset::SolarizedDark.default_dim_opacity(),
  }
}

fn rose_pine() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::RosePine,
    is_light: false,
    canvas_bg: Color::rgb(18, 16, 26),
    card_bg: Color::rgb(25, 23, 36),
    chrome_bg: Color::rgb(31, 29, 46),
    terminal_bg: Color::rgb(20, 18, 30),
    border: Color::rgb(64, 61, 82),
    gutter_fg: Color::rgb(144, 140, 170),
    title_fg: Color::rgb(236, 234, 250),
    subtitle_fg: Color::rgb(168, 162, 194),
    text_fg: Color::rgb(224, 222, 244),
    fold_bg: Color::rgb(38, 35, 58),
    fold_fg: Color::rgb(176, 170, 202),
    diff_added_bg: Color::rgb(30, 52, 56),
    diff_added_word_bg: Color::rgb(46, 86, 92),
    diff_added_fg: Color::rgb(156, 207, 216),
    diff_removed_bg: Color::rgb(64, 30, 44),
    diff_removed_word_bg: Color::rgb(112, 44, 66),
    diff_removed_fg: Color::rgb(235, 111, 146),
    diff_modified_bg: Color::rgb(60, 48, 34),
    diff_modified_fg: Color::rgb(246, 193, 119),
    tones: [
      make_tone(Color::rgb(196, 167, 231), 0.15, false), // Accent (iris)
      make_tone(Color::rgb(156, 207, 216), 0.14, false), // Info (foam)
      make_tone(Color::rgb(246, 193, 119), 0.15, false), // Warning (gold)
      make_tone(Color::rgb(235, 111, 146), 0.16, false), // Danger (love)
      make_tone(Color::rgb(104, 178, 206), 0.14, false), // Success (pine lifted)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(224, 222, 244),
      comment: Color::rgb(150, 144, 176),
      keyword: Color::rgb(104, 178, 206),
      string: Color::rgb(246, 193, 119),
      number: Color::rgb(235, 188, 186),
      function: Color::rgb(235, 188, 186),
      type_name: Color::rgb(156, 207, 216),
      constant: Color::rgb(196, 167, 231),
      operator: Color::rgb(156, 207, 216),
      variable: Color::rgb(224, 222, 244),
      attribute: Color::rgb(196, 167, 231),
      macro_name: Color::rgb(235, 111, 146),
      punctuation: Color::rgb(176, 172, 200),
      tag: Color::rgb(235, 111, 146),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(9, 8, 15),
    default_dim_opacity: ThemePreset::RosePine.default_dim_opacity(),
  }
}

fn kanagawa() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::Kanagawa,
    is_light: false,
    canvas_bg: Color::rgb(22, 22, 29),
    card_bg: Color::rgb(31, 31, 40),
    chrome_bg: Color::rgb(26, 26, 34),
    terminal_bg: Color::rgb(22, 22, 29),
    border: Color::rgb(54, 54, 70),
    gutter_fg: Color::rgb(142, 142, 156),
    title_fg: Color::rgb(236, 231, 208),
    subtitle_fg: Color::rgb(176, 172, 156),
    text_fg: Color::rgb(220, 215, 186),
    fold_bg: Color::rgb(42, 42, 55),
    fold_fg: Color::rgb(184, 180, 164),
    diff_added_bg: Color::rgb(38, 56, 42),
    diff_added_word_bg: Color::rgb(58, 92, 62),
    diff_added_fg: Color::rgb(152, 187, 108),
    diff_removed_bg: Color::rgb(66, 34, 42),
    diff_removed_word_bg: Color::rgb(114, 48, 60),
    diff_removed_fg: Color::rgb(242, 116, 136),
    diff_modified_bg: Color::rgb(60, 52, 34),
    diff_modified_fg: Color::rgb(230, 195, 132),
    tones: [
      make_tone(Color::rgb(126, 156, 216), 0.15, false), // Accent (crystalBlue)
      make_tone(Color::rgb(122, 168, 159), 0.14, false), // Info (waveAqua2)
      make_tone(Color::rgb(230, 195, 132), 0.15, false), // Warning (carpYellow)
      make_tone(Color::rgb(242, 116, 136), 0.16, false), // Danger (waveRed)
      make_tone(Color::rgb(152, 187, 108), 0.14, false), // Success (springGreen)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(220, 215, 186),
      comment: Color::rgb(154, 152, 138),
      keyword: Color::rgb(174, 148, 218),
      string: Color::rgb(152, 187, 108),
      number: Color::rgb(218, 146, 184),
      function: Color::rgb(126, 156, 216),
      type_name: Color::rgb(122, 168, 159),
      constant: Color::rgb(255, 160, 102),
      operator: Color::rgb(230, 195, 132),
      variable: Color::rgb(220, 215, 186),
      attribute: Color::rgb(255, 160, 102),
      macro_name: Color::rgb(242, 116, 136),
      punctuation: Color::rgb(184, 180, 164),
      tag: Color::rgb(242, 116, 136),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(10, 10, 15),
    default_dim_opacity: ThemePreset::Kanagawa.default_dim_opacity(),
  }
}

fn night_owl() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::NightOwl,
    is_light: false,
    canvas_bg: Color::rgb(1, 14, 26),
    card_bg: Color::rgb(1, 22, 39),
    chrome_bg: Color::rgb(6, 30, 50),
    terminal_bg: Color::rgb(1, 16, 29),
    border: Color::rgb(29, 59, 83),
    gutter_fg: Color::rgb(124, 154, 174),
    title_fg: Color::rgb(232, 240, 252),
    subtitle_fg: Color::rgb(150, 176, 196),
    text_fg: Color::rgb(214, 222, 235),
    fold_bg: Color::rgb(14, 41, 64),
    fold_fg: Color::rgb(162, 186, 206),
    diff_added_bg: Color::rgb(18, 56, 46),
    diff_added_word_bg: Color::rgb(32, 94, 72),
    diff_added_fg: Color::rgb(173, 219, 103),
    diff_removed_bg: Color::rgb(66, 24, 42),
    diff_removed_word_bg: Color::rgb(118, 38, 62),
    diff_removed_fg: Color::rgb(255, 112, 136),
    diff_modified_bg: Color::rgb(58, 48, 28),
    diff_modified_fg: Color::rgb(236, 196, 141),
    tones: [
      make_tone(Color::rgb(130, 170, 255), 0.15, false), // Accent (blue)
      make_tone(Color::rgb(127, 219, 202), 0.14, false), // Info (cyan)
      make_tone(Color::rgb(236, 196, 141), 0.15, false), // Warning (sand)
      make_tone(Color::rgb(255, 112, 136), 0.16, false), // Danger (crimson)
      make_tone(Color::rgb(173, 219, 103), 0.14, false), // Success (lime)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(214, 222, 235),
      comment: Color::rgb(134, 163, 179),
      keyword: Color::rgb(199, 146, 234),
      string: Color::rgb(236, 196, 141),
      number: Color::rgb(247, 140, 108),
      function: Color::rgb(130, 170, 255),
      type_name: Color::rgb(127, 219, 202),
      constant: Color::rgb(247, 140, 108),
      operator: Color::rgb(127, 219, 202),
      variable: Color::rgb(214, 222, 235),
      attribute: Color::rgb(173, 219, 103),
      macro_name: Color::rgb(127, 219, 202),
      punctuation: Color::rgb(168, 188, 210),
      tag: Color::rgb(255, 112, 136),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(0, 8, 16),
    default_dim_opacity: ThemePreset::NightOwl.default_dim_opacity(),
  }
}

fn vitesse_dark() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::VitesseDark,
    is_light: false,
    canvas_bg: Color::rgb(12, 12, 12),
    card_bg: Color::rgb(18, 18, 18),
    chrome_bg: Color::rgb(24, 24, 24),
    terminal_bg: Color::rgb(15, 15, 15),
    border: Color::rgb(46, 46, 46),
    gutter_fg: Color::rgb(132, 138, 132),
    title_fg: Color::rgb(238, 236, 228),
    subtitle_fg: Color::rgb(162, 166, 158),
    text_fg: Color::rgb(219, 215, 202),
    fold_bg: Color::rgb(30, 30, 30),
    fold_fg: Color::rgb(170, 174, 166),
    diff_added_bg: Color::rgb(24, 48, 36),
    diff_added_word_bg: Color::rgb(38, 84, 58),
    diff_added_fg: Color::rgb(104, 181, 148),
    diff_removed_bg: Color::rgb(58, 28, 30),
    diff_removed_word_bg: Color::rgb(104, 42, 46),
    diff_removed_fg: Color::rgb(224, 138, 138),
    diff_modified_bg: Color::rgb(52, 46, 26),
    diff_modified_fg: Color::rgb(230, 204, 119),
    tones: [
      make_tone(Color::rgb(104, 181, 148), 0.14, false), // Accent (teal)
      make_tone(Color::rgb(125, 176, 219), 0.14, false), // Info (blue)
      make_tone(Color::rgb(230, 204, 119), 0.15, false), // Warning (ochre)
      make_tone(Color::rgb(224, 138, 138), 0.16, false), // Danger (coral)
      make_tone(Color::rgb(148, 190, 120), 0.14, false), // Success (olive)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(219, 215, 202),
      comment: Color::rgb(143, 155, 141),
      keyword: Color::rgb(104, 181, 148),
      string: Color::rgb(216, 158, 146),
      number: Color::rgb(104, 181, 148),
      function: Color::rgb(148, 190, 120),
      type_name: Color::rgb(125, 176, 219),
      constant: Color::rgb(216, 158, 146),
      operator: Color::rgb(224, 138, 138),
      variable: Color::rgb(219, 215, 202),
      attribute: Color::rgb(230, 204, 119),
      macro_name: Color::rgb(227, 136, 176),
      punctuation: Color::rgb(168, 170, 162),
      tag: Color::rgb(104, 181, 148),
    },
    ansi: dark_ansi_palette(),
    shadow_color: Color::rgb(4, 4, 4),
    default_dim_opacity: ThemePreset::VitesseDark.default_dim_opacity(),
  }
}

fn catppuccin_latte() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::CatppuccinLatte,
    is_light: true,
    canvas_bg: Color::rgb(220, 224, 232),
    card_bg: Color::rgb(239, 241, 245),
    chrome_bg: Color::rgb(230, 233, 239),
    terminal_bg: Color::rgb(232, 235, 241),
    border: Color::rgb(188, 192, 204),
    gutter_fg: Color::rgb(96, 102, 122),
    title_fg: Color::rgb(48, 52, 72),
    subtitle_fg: Color::rgb(82, 87, 108),
    text_fg: Color::rgb(52, 56, 78),
    fold_bg: Color::rgb(224, 228, 236),
    fold_fg: Color::rgb(72, 77, 98),
    diff_added_bg: Color::rgb(214, 238, 218),
    diff_added_word_bg: Color::rgb(166, 218, 176),
    diff_added_fg: Color::rgb(32, 106, 26),
    diff_removed_bg: Color::rgb(248, 218, 226),
    diff_removed_word_bg: Color::rgb(242, 176, 192),
    diff_removed_fg: Color::rgb(176, 18, 54),
    diff_modified_bg: Color::rgb(248, 236, 204),
    diff_modified_fg: Color::rgb(132, 82, 0),
    tones: [
      make_tone(Color::rgb(116, 42, 204), 0.10, true), // Accent (mauve)
      make_tone(Color::rgb(15, 106, 126), 0.10, true), // Info (sky/teal)
      make_tone(Color::rgb(132, 82, 0), 0.11, true),   // Warning (yellow)
      make_tone(Color::rgb(176, 18, 54), 0.11, true),  // Danger (red)
      make_tone(Color::rgb(32, 106, 26), 0.10, true),  // Success (green)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(52, 56, 78),
      comment: Color::rgb(84, 89, 110),
      keyword: Color::rgb(116, 42, 204),
      string: Color::rgb(32, 106, 26),
      number: Color::rgb(168, 62, 0),
      function: Color::rgb(24, 88, 208),
      type_name: Color::rgb(132, 82, 0),
      constant: Color::rgb(168, 62, 0),
      operator: Color::rgb(15, 106, 126),
      variable: Color::rgb(52, 56, 78),
      attribute: Color::rgb(132, 82, 0),
      macro_name: Color::rgb(166, 36, 126),
      punctuation: Color::rgb(78, 84, 106),
      tag: Color::rgb(176, 18, 54),
    },
    ansi: light_ansi_palette(),
    shadow_color: Color::rgb(48, 52, 72),
    default_dim_opacity: ThemePreset::CatppuccinLatte.default_dim_opacity(),
  }
}

fn rose_pine_dawn() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::RosePineDawn,
    is_light: true,
    canvas_bg: Color::rgb(237, 228, 220),
    card_bg: Color::rgb(250, 244, 237),
    chrome_bg: Color::rgb(242, 233, 225),
    terminal_bg: Color::rgb(244, 236, 228),
    border: Color::rgb(212, 200, 194),
    gutter_fg: Color::rgb(106, 100, 126),
    title_fg: Color::rgb(54, 49, 78),
    subtitle_fg: Color::rgb(92, 86, 114),
    text_fg: Color::rgb(58, 53, 82),
    fold_bg: Color::rgb(238, 228, 220),
    fold_fg: Color::rgb(82, 76, 104),
    diff_added_bg: Color::rgb(220, 238, 238),
    diff_added_word_bg: Color::rgb(176, 214, 216),
    diff_added_fg: Color::rgb(32, 96, 114),
    diff_removed_bg: Color::rgb(250, 224, 230),
    diff_removed_word_bg: Color::rgb(242, 184, 198),
    diff_removed_fg: Color::rgb(162, 42, 78),
    diff_modified_bg: Color::rgb(250, 238, 210),
    diff_modified_fg: Color::rgb(144, 82, 8),
    tones: [
      make_tone(Color::rgb(106, 72, 156), 0.10, true), // Accent (iris)
      make_tone(Color::rgb(32, 96, 114), 0.10, true),  // Info (pine)
      make_tone(Color::rgb(144, 82, 8), 0.11, true),   // Warning (gold)
      make_tone(Color::rgb(162, 42, 78), 0.11, true),  // Danger (love)
      make_tone(Color::rgb(42, 106, 114), 0.10, true), // Success (foam)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(58, 53, 82),
      comment: Color::rgb(98, 92, 120),
      keyword: Color::rgb(32, 96, 114),
      string: Color::rgb(144, 82, 8),
      number: Color::rgb(164, 66, 64),
      function: Color::rgb(164, 66, 64),
      type_name: Color::rgb(42, 106, 114),
      constant: Color::rgb(106, 72, 156),
      operator: Color::rgb(42, 106, 114),
      variable: Color::rgb(58, 53, 82),
      attribute: Color::rgb(106, 72, 156),
      macro_name: Color::rgb(162, 42, 78),
      punctuation: Color::rgb(90, 84, 112),
      tag: Color::rgb(162, 42, 78),
    },
    ansi: light_ansi_palette(),
    shadow_color: Color::rgb(54, 49, 78),
    default_dim_opacity: ThemePreset::RosePineDawn.default_dim_opacity(),
  }
}

fn solarized_light() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::SolarizedLight,
    is_light: true,
    canvas_bg: Color::rgb(235, 228, 207),
    card_bg: Color::rgb(253, 246, 227),
    chrome_bg: Color::rgb(238, 232, 213),
    terminal_bg: Color::rgb(245, 239, 220),
    border: Color::rgb(206, 198, 176),
    gutter_fg: Color::rgb(88, 106, 110),
    title_fg: Color::rgb(28, 48, 56),
    subtitle_fg: Color::rgb(78, 96, 102),
    text_fg: Color::rgb(36, 58, 66),
    fold_bg: Color::rgb(238, 232, 213),
    fold_fg: Color::rgb(70, 88, 94),
    diff_added_bg: Color::rgb(228, 240, 210),
    diff_added_word_bg: Color::rgb(192, 218, 154),
    diff_added_fg: Color::rgb(80, 102, 0),
    diff_removed_bg: Color::rgb(252, 226, 220),
    diff_removed_word_bg: Color::rgb(244, 184, 176),
    diff_removed_fg: Color::rgb(186, 32, 30),
    diff_modified_bg: Color::rgb(248, 236, 196),
    diff_modified_fg: Color::rgb(130, 94, 0),
    tones: [
      make_tone(Color::rgb(18, 102, 162), 0.10, true), // Accent (blue)
      make_tone(Color::rgb(14, 114, 106), 0.10, true), // Info (cyan)
      make_tone(Color::rgb(130, 94, 0), 0.11, true),   // Warning (yellow)
      make_tone(Color::rgb(186, 32, 30), 0.11, true),  // Danger (red)
      make_tone(Color::rgb(80, 102, 0), 0.10, true),   // Success (green)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(36, 58, 66),
      comment: Color::rgb(82, 100, 106),
      keyword: Color::rgb(80, 102, 0),
      string: Color::rgb(14, 114, 106),
      number: Color::rgb(174, 34, 102),
      function: Color::rgb(18, 102, 162),
      type_name: Color::rgb(130, 94, 0),
      constant: Color::rgb(74, 80, 166),
      operator: Color::rgb(172, 58, 14),
      variable: Color::rgb(36, 58, 66),
      attribute: Color::rgb(172, 58, 14),
      macro_name: Color::rgb(74, 80, 166),
      punctuation: Color::rgb(74, 92, 98),
      tag: Color::rgb(186, 32, 30),
    },
    ansi: light_ansi_palette(),
    shadow_color: Color::rgb(28, 48, 56),
    default_dim_opacity: ThemePreset::SolarizedLight.default_dim_opacity(),
  }
}

fn gruvbox_light() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::GruvboxLight,
    is_light: true,
    canvas_bg: Color::rgb(235, 219, 178),
    card_bg: Color::rgb(251, 241, 199),
    chrome_bg: Color::rgb(242, 229, 188),
    terminal_bg: Color::rgb(244, 232, 192),
    border: Color::rgb(206, 190, 148),
    gutter_fg: Color::rgb(104, 94, 84),
    title_fg: Color::rgb(40, 40, 40),
    subtitle_fg: Color::rgb(88, 80, 72),
    text_fg: Color::rgb(40, 40, 40),
    fold_bg: Color::rgb(238, 224, 182),
    fold_fg: Color::rgb(78, 70, 62),
    diff_added_bg: Color::rgb(228, 236, 188),
    diff_added_word_bg: Color::rgb(196, 210, 134),
    diff_added_fg: Color::rgb(86, 96, 6),
    diff_removed_bg: Color::rgb(248, 218, 206),
    diff_removed_word_bg: Color::rgb(240, 178, 160),
    diff_removed_fg: Color::rgb(174, 26, 16),
    diff_modified_bg: Color::rgb(248, 232, 182),
    diff_modified_fg: Color::rgb(138, 88, 4),
    tones: [
      make_tone(Color::rgb(7, 94, 114), 0.10, true), // Accent (blue)
      make_tone(Color::rgb(46, 108, 72), 0.10, true), // Info (aqua)
      make_tone(Color::rgb(138, 88, 4), 0.11, true), // Warning (yellow)
      make_tone(Color::rgb(174, 26, 16), 0.11, true), // Danger (red)
      make_tone(Color::rgb(86, 96, 6), 0.10, true),  // Success (green)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(40, 40, 40),
      comment: Color::rgb(94, 86, 78),
      keyword: Color::rgb(174, 26, 16),
      string: Color::rgb(86, 96, 6),
      number: Color::rgb(134, 48, 90),
      function: Color::rgb(46, 108, 72),
      type_name: Color::rgb(138, 88, 4),
      constant: Color::rgb(134, 48, 90),
      operator: Color::rgb(164, 56, 6),
      variable: Color::rgb(40, 40, 40),
      attribute: Color::rgb(7, 94, 114),
      macro_name: Color::rgb(46, 108, 72),
      punctuation: Color::rgb(82, 74, 66),
      tag: Color::rgb(174, 26, 16),
    },
    ansi: light_ansi_palette(),
    shadow_color: Color::rgb(40, 40, 40),
    default_dim_opacity: ThemePreset::GruvboxLight.default_dim_opacity(),
  }
}

fn vitesse_light() -> ResolvedTheme {
  ResolvedTheme {
    preset: ThemePreset::VitesseLight,
    is_light: true,
    canvas_bg: Color::rgb(242, 242, 240),
    card_bg: Color::rgb(255, 255, 255),
    chrome_bg: Color::rgb(247, 247, 245),
    terminal_bg: Color::rgb(248, 248, 246),
    border: Color::rgb(218, 220, 216),
    gutter_fg: Color::rgb(98, 106, 98),
    title_fg: Color::rgb(34, 38, 36),
    subtitle_fg: Color::rgb(88, 96, 88),
    text_fg: Color::rgb(42, 46, 44),
    fold_bg: Color::rgb(240, 242, 238),
    fold_fg: Color::rgb(76, 84, 76),
    diff_added_bg: Color::rgb(224, 244, 236),
    diff_added_word_bg: Color::rgb(174, 224, 204),
    diff_added_fg: Color::rgb(20, 108, 86),
    diff_removed_bg: Color::rgb(252, 230, 232),
    diff_removed_word_bg: Color::rgb(244, 188, 194),
    diff_removed_fg: Color::rgb(168, 40, 56),
    diff_modified_bg: Color::rgb(252, 244, 214),
    diff_modified_fg: Color::rgb(138, 91, 8),
    tones: [
      make_tone(Color::rgb(20, 108, 86), 0.10, true), // Accent (teal)
      make_tone(Color::rgb(33, 93, 138), 0.10, true), // Info (blue)
      make_tone(Color::rgb(138, 91, 8), 0.11, true),  // Warning (amber)
      make_tone(Color::rgb(168, 40, 56), 0.11, true), // Danger (crimson)
      make_tone(Color::rgb(67, 107, 40), 0.10, true), // Success (olive)
    ],
    syntax: SyntaxPalette {
      plain: Color::rgb(42, 46, 44),
      comment: Color::rgb(92, 102, 92),
      keyword: Color::rgb(20, 108, 86),
      string: Color::rgb(153, 67, 45),
      number: Color::rgb(20, 108, 86),
      function: Color::rgb(67, 107, 40),
      type_name: Color::rgb(33, 93, 138),
      constant: Color::rgb(153, 67, 45),
      operator: Color::rgb(168, 40, 56),
      variable: Color::rgb(42, 46, 44),
      attribute: Color::rgb(138, 91, 8),
      macro_name: Color::rgb(138, 45, 102),
      punctuation: Color::rgb(82, 88, 84),
      tag: Color::rgb(20, 108, 86),
    },
    ansi: light_ansi_palette(),
    shadow_color: Color::rgb(34, 38, 36),
    default_dim_opacity: ThemePreset::VitesseLight.default_dim_opacity(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn all_twenty_presets_meet_wcag_aa_contrast_standards() {
    assert_eq!(ThemePreset::ALL.len(), 20);

    for &preset in ThemePreset::ALL {
      let t = ResolvedTheme::from_preset(preset);
      let bg = t.card_bg;
      assert!(
        t.text_fg.contrast_ratio(bg) >= 7.0,
        "{preset:?} text_fg contrast too low: {:.2}",
        t.text_fg.contrast_ratio(bg)
      );
      assert!(
        t.title_fg.contrast_ratio(bg) >= 7.0,
        "{preset:?} title_fg contrast too low: {:.2}",
        t.title_fg.contrast_ratio(bg)
      );
      assert!(
        t.subtitle_fg.contrast_ratio(bg) >= 4.5,
        "{preset:?} subtitle_fg contrast too low: {:.2}",
        t.subtitle_fg.contrast_ratio(bg)
      );
      assert!(
        t.fold_fg.contrast_ratio(t.fold_bg) >= 4.5,
        "{preset:?} fold_fg vs fold_bg contrast too low: {:.2}",
        t.fold_fg.contrast_ratio(t.fold_bg)
      );

      let tokens = [
        ("comment", t.syntax.comment),
        ("keyword", t.syntax.keyword),
        ("string", t.syntax.string),
        ("number", t.syntax.number),
        ("function", t.syntax.function),
        ("type_name", t.syntax.type_name),
        ("constant", t.syntax.constant),
        ("operator", t.syntax.operator),
        ("variable", t.syntax.variable),
        ("attribute", t.syntax.attribute),
        ("macro_name", t.syntax.macro_name),
        ("punctuation", t.syntax.punctuation),
        ("tag", t.syntax.tag),
      ];
      for (name, color) in tokens {
        let ratio = color.contrast_ratio(bg);
        assert!(
          ratio >= 4.5,
          "{preset:?} syntax.{name} contrast {ratio:.2} < 4.5 WCAG-AA"
        );
      }

      // Dimmed non-focus context must stay >= 2.5:1 legible.
      let dimmed = t.text_fg.blend_over(bg, t.default_dim_opacity);
      assert!(
        dimmed.contrast_ratio(bg) >= 2.5,
        "{preset:?} dimmed text contrast {:.2} < 2.5",
        dimmed.contrast_ratio(bg)
      );

      // Diff foregrounds must remain >= 4.5:1 on their tinted diff rows.
      assert!(
        t.diff_added_fg.contrast_ratio(t.diff_added_bg) >= 4.5,
        "{preset:?} diff_added_fg contrast {:.2} < 4.5",
        t.diff_added_fg.contrast_ratio(t.diff_added_bg)
      );
      assert!(
        t.diff_removed_fg.contrast_ratio(t.diff_removed_bg) >= 4.5,
        "{preset:?} diff_removed_fg contrast {:.2} < 4.5",
        t.diff_removed_fg.contrast_ratio(t.diff_removed_bg)
      );
      assert!(
        t.diff_modified_fg.contrast_ratio(t.diff_modified_bg) >= 4.5,
        "{preset:?} diff_modified_fg contrast {:.2} < 4.5",
        t.diff_modified_fg.contrast_ratio(t.diff_modified_bg)
      );

      // Every tone's badge text and label text must meet WCAG-AA >= 4.5:1.
      for tone in [
        Tone::Accent,
        Tone::Info,
        Tone::Warning,
        Tone::Danger,
        Tone::Success,
      ] {
        let pal = t.tone(tone);
        assert!(
          pal.badge_fg.contrast_ratio(pal.badge_bg) >= 4.5,
          "{preset:?} {tone:?} badge contrast {:.2} < 4.5",
          pal.badge_fg.contrast_ratio(pal.badge_bg)
        );
        assert!(
          pal.label_fg.contrast_ratio(bg) >= 4.5,
          "{preset:?} {tone:?} label contrast {:.2} < 4.5",
          pal.label_fg.contrast_ratio(bg)
        );
        let pill_bg = t.callout_pill_bg(tone);
        let pill_fg = t.callout_label_fg(tone);
        assert!(
          pill_fg.contrast_ratio(pill_bg) >= 4.5,
          "{preset:?} {tone:?} callout label contrast on pill_bg {:.2} < 4.5",
          pill_fg.contrast_ratio(pill_bg)
        );
      }
    }
  }

  #[test]
  fn theme_metadata_and_serde_ids_stay_synchronized() {
    let all = builtin_themes();
    assert_eq!(all.len(), 20);
    let dark_count = all
      .iter()
      .filter(|m| m.category == ThemeCategory::Dark)
      .count();
    let light_count = all
      .iter()
      .filter(|m| m.category == ThemeCategory::Light)
      .count();
    assert_eq!(dark_count, 13);
    assert_eq!(light_count, 7);

    let mut seen_ids = std::collections::BTreeSet::new();
    for meta in all {
      assert!(seen_ids.insert(meta.id), "duplicate theme id {}", meta.id);
      assert!(!meta.label.is_empty());
      assert!(!meta.description.is_empty());
      let json = serde_json::to_string(&meta.preset).expect("serialize preset");
      assert_eq!(json, format!("\"{}\"", meta.id));
      assert_eq!(ThemePreset::parse(meta.id), Some(meta.preset));
      assert_eq!(
        ThemePreset::parse(&meta.id.to_ascii_uppercase()),
        Some(meta.preset)
      );
      let resolved = ResolvedTheme::from_preset(meta.preset);
      assert_eq!(meta.swatch.background, resolved.card_bg);
      assert_eq!(meta.swatch.foreground, resolved.text_fg);
      assert_eq!(meta.swatch.accent, resolved.tone(Tone::Accent).stroke);
      assert_eq!(meta.swatch.keyword, resolved.syntax.keyword);
      assert_eq!(meta.swatch.string, resolved.syntax.string);
    }
  }

  #[test]
  fn theme_token_overrides_apply_valid_hex_and_reject_invalid() {
    let mut cfg = ThemeConfig::default();
    cfg
      .tokens
      .insert("card_bg".to_string(), "#10121a".to_string());
    cfg
      .tokens
      .insert("keyword".to_string(), "#ff79c6".to_string());
    let resolved = ResolvedTheme::resolve(&cfg).expect("resolve valid tokens");
    assert_eq!(resolved.card_bg, Color::rgb(0x10, 0x12, 0x1a));
    assert_eq!(resolved.syntax.keyword, Color::rgb(0xff, 0x79, 0xc6));

    cfg
      .tokens
      .insert("bad_key".to_string(), "#ffffff".to_string());
    assert!(matches!(
      ResolvedTheme::resolve(&cfg),
      Err(ThemeError::UnknownToken { .. })
    ));

    let mut bad_hex = ThemeConfig::default();
    bad_hex
      .tokens
      .insert("card_bg".to_string(), "not-a-color".to_string());
    assert!(matches!(
      ResolvedTheme::resolve(&bad_hex),
      Err(ThemeError::InvalidColor { .. })
    ));
  }

  #[test]
  fn backdrop_presets_and_custom_gradients_resolve_and_validate() {
    let all = builtin_backdrops();
    assert_eq!(all.len(), 10);
    for meta in all {
      assert_eq!(BackdropPreset::parse(meta.id), Some(meta.preset));
      assert!(meta.css_gradient.starts_with("linear-gradient("));
      let resolved = ResolvedBackdrop::from_preset(meta.preset);
      assert!(resolved.stops.len() >= 2);
      let (x1, y1, x2, y2) = resolved.svg_endpoints();
      assert!((x1 - 0.0).abs() < 0.01 && (y1 - 0.0).abs() < 0.01);
      assert!((x2 - 100.0).abs() < 0.01 && (y2 - 100.0).abs() < 0.01);
    }

    // Verify 0deg (bottom -> top) and 90deg (left -> right) endpoint math.
    let vertical =
      ResolvedBackdrop::resolve(&Backdrop::Linear(crate::ir::LinearGradientBackdrop {
        angle: 0.0,
        stops: vec![
          crate::ir::GradientStop {
            color: "#000000".to_string(),
            offset: None,
          },
          crate::ir::GradientStop {
            color: "#ffffff".to_string(),
            offset: None,
          },
        ],
        radius: Some(16.0),
      }))
      .expect("resolve vertical gradient");
    let (x1, y1, x2, y2) = vertical.svg_endpoints();
    assert!((x1 - 50.0).abs() < 0.01 && (y1 - 100.0).abs() < 0.01);
    assert!((x2 - 50.0).abs() < 0.01 && (y2 - 0.0).abs() < 0.01);
    assert_eq!(vertical.stops[0].offset_pct, 0.0);
    assert_eq!(vertical.stops[1].offset_pct, 100.0);

    // Reject < 2 stops and invalid hex.
    let too_few = Backdrop::Linear(crate::ir::LinearGradientBackdrop {
      angle: 90.0,
      stops: vec![crate::ir::GradientStop {
        color: "#112233".to_string(),
        offset: None,
      }],
      radius: None,
    });
    assert!(matches!(
      ResolvedBackdrop::resolve(&too_few),
      Err(BackdropError::InvalidStopCount { count: 1 })
    ));

    let bad_stop = Backdrop::Linear(crate::ir::LinearGradientBackdrop {
      angle: 90.0,
      stops: vec![
        crate::ir::GradientStop {
          color: "#112233".to_string(),
          offset: Some(60.0),
        },
        crate::ir::GradientStop {
          color: "#445566".to_string(),
          offset: Some(20.0),
        },
      ],
      radius: None,
    });
    assert!(matches!(
      ResolvedBackdrop::resolve(&bad_stop),
      Err(BackdropError::NonMonotonicOffset { .. })
    ));
  }
}
