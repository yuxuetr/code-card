//! WCAG-AA color math, 5 built-in dark/light/print theme presets, and whitelisted
//! `theme.tokens` override resolution.

use thiserror::Error;

use crate::ir::{ThemeConfig, ThemePreset, Tone};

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
      ThemePreset::GithubLight => github_light(),
      ThemePreset::AcademicPrint => academic_print(),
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

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn all_five_presets_meet_wcag_aa_contrast_standards() {
    let presets = [
      ThemePreset::TokyoNight,
      ThemePreset::CatppuccinMocha,
      ThemePreset::GithubDark,
      ThemePreset::GithubLight,
      ThemePreset::AcademicPrint,
    ];

    for preset in presets {
      let t = ResolvedTheme::from_preset(preset);
      let bg = t.card_bg;
      assert!(
        t.text_fg.contrast_ratio(bg) >= 7.0,
        "{preset:?} text_fg contrast too low: {:.2}",
        t.text_fg.contrast_ratio(bg)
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
        ("attribute", t.syntax.attribute),
        ("macro_name", t.syntax.macro_name),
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
      }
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
}
