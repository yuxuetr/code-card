//! Optional user-level default preferences (`~/.config/codecard/config.yaml`).
//!
//! Read explicitly by CLI and Desktop Studio entrypoints (never implicitly inside pure
//! `codecard-core` layout/lint/render functions) so library calls and unit tests remain
//! 100% deterministic.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ir::{Document, ThemePreset};
use crate::parse_raw_value;

/// Default code editor font size (CSS px) in Desktop Studio.
pub const DEFAULT_EDITOR_FONT_SIZE: u16 = 12;
/// Minimum allowed code editor font size (CSS px) in Desktop Studio.
pub const MIN_EDITOR_FONT_SIZE: u16 = 10;
/// Maximum allowed code editor font size (CSS px) in Desktop Studio.
pub const MAX_EDITOR_FONT_SIZE: u16 = 24;

/// Clamps an arbitrary editor font size into `[MIN_EDITOR_FONT_SIZE, MAX_EDITOR_FONT_SIZE]`.
#[must_use]
pub const fn clamp_editor_font_size(size: u16) -> u16 {
  if size < MIN_EDITOR_FONT_SIZE {
    MIN_EDITOR_FONT_SIZE
  } else if size > MAX_EDITOR_FONT_SIZE {
    MAX_EDITOR_FONT_SIZE
  } else {
    size
  }
}

/// Persistent user defaults loaded from `~/.config/codecard/config.yaml`
/// (overrideable via `CODECARD_CONFIG`; disabled when `CODECARD_NO_CONFIG` is set).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserConfig {
  /// Default WCAG-AA color theme preset used when an IR document omits `theme.preset`
  /// (for example `"tokyo-night"`, `"dracula"`, `"nord"`, `"catppuccin-latte"`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub theme: Option<ThemePreset>,
  /// Default monospace code font family used when a document omits `theme.font_family`
  /// (for example `"Monaco"`, `"Monaco Nerd Font"`, `"Fira Code"`, or `"Maple Mono CN"`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub font_family: Option<String>,
  /// Extra directories containing `.ttf`/`.otf`/`.ttc` font files loaded automatically.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub font_dirs: Vec<PathBuf>,
  /// Extra individual `.ttf`/`.otf`/`.ttc` font files loaded automatically.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub font_files: Vec<PathBuf>,
  /// Whether on-demand local system font discovery is enabled (defaults to `true`).
  #[serde(default = "default_true")]
  pub system_fonts: bool,
  /// Recently opened or saved `.codecard` IR files in desktop Studio (most recent first).
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub recent_files: Vec<PathBuf>,
  /// Preferred Studio UI locale (`"zh"` or `"en"`). When omitted, Studio auto-detects system locale.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub locale: Option<String>,
  /// Optional code font family override for Studio's Visual & IR Source code editors.
  /// When `None`, Studio code editors automatically follow the active card code font.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub editor_font_family: Option<String>,
  /// Optional code font size (CSS px, `10..=24`, default `12`) for Studio's Visual & IR Source editors.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub editor_font_size: Option<u16>,
}

impl Default for UserConfig {
  fn default() -> Self {
    Self {
      theme: None,
      font_family: None,
      font_dirs: Vec::new(),
      font_files: Vec::new(),
      system_fonts: true,
      recent_files: Vec::new(),
      locale: None,
      editor_font_family: None,
      editor_font_size: None,
    }
  }
}

impl UserConfig {
  /// Resolves the canonical user config file path (`$CODECARD_CONFIG`,
  /// `$XDG_CONFIG_HOME/codecard/config.yaml`, or `~/.config/codecard/config.yaml`).
  #[must_use]
  pub fn default_path() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("CODECARD_CONFIG")
      && !explicit.is_empty()
    {
      return Some(PathBuf::from(explicit));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
      && !xdg.is_empty()
    {
      return Some(PathBuf::from(xdg).join("codecard").join("config.yaml"));
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    if home.is_empty() {
      return None;
    }
    Some(
      PathBuf::from(home)
        .join(".config")
        .join("codecard")
        .join("config.yaml"),
    )
  }

  /// Reads and parses a [`UserConfig`] YAML file from `path`.
  pub fn load_from_path(path: &Path) -> Result<Self, String> {
    let raw = fs::read_to_string(path)
      .map_err(|e| format!("failed to read config '{}': {e}", path.display()))?;
    if raw.trim().is_empty() {
      return Ok(Self::default());
    }
    serde_saphyr::from_str(&raw)
      .map_err(|e| format!("invalid config YAML '{}': {e}", path.display()))
  }

  /// Loads the user config from [`Self::default_path()`], falling back to defaults if
  /// `CODECARD_NO_CONFIG` is set or the file does not exist.
  pub fn load_default() -> Result<Self, String> {
    if std::env::var_os("CODECARD_NO_CONFIG").is_some() {
      return Ok(Self::default());
    }
    let Some(path) = Self::default_path() else {
      return Ok(Self::default());
    };
    if !path.exists() {
      return Ok(Self::default());
    }
    Self::load_from_path(&path)
  }

  /// Serializes this [`UserConfig`] to canonical YAML and writes it to `path`.
  pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
      && !parent.as_os_str().is_empty()
    {
      fs::create_dir_all(parent)
        .map_err(|e| format!("failed to create config dir '{}': {e}", parent.display()))?;
    }
    let yaml =
      serde_saphyr::to_string(self).map_err(|e| format!("failed to serialize user config: {e}"))?;
    fs::write(path, yaml).map_err(|e| format!("failed to write '{}': {e}", path.display()))
  }

  /// Saves this config to [`Self::default_path()`] and returns the written path.
  pub fn save_default(&self) -> Result<PathBuf, String> {
    let path = Self::default_path().ok_or_else(|| {
      "could not determine user config path ($HOME / $CODECARD_CONFIG)".to_owned()
    })?;
    self.save_to_path(&path)?;
    Ok(path)
  }

  /// Reads optional `CODECARD_THEME` environment variable default.
  ///
  /// Returns `Err` when set to an unrecognized theme preset ID so typos fail fast.
  pub fn env_theme() -> Result<Option<ThemePreset>, String> {
    let Ok(raw) = std::env::var("CODECARD_THEME") else {
      return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
      return Ok(None);
    }
    ThemePreset::parse(trimmed).map(Some).ok_or_else(|| {
      format!(
        "unknown CODECARD_THEME preset '{trimmed}'; run `codecard themes list` to see all {} built-in themes",
        ThemePreset::ALL.len()
      )
    })
  }

  /// Reads optional `CODECARD_FONT` environment variable override.
  #[must_use]
  pub fn env_font_family() -> Option<String> {
    std::env::var("CODECARD_FONT")
      .ok()
      .map(|s| s.trim().to_owned())
      .filter(|s| !s.is_empty())
  }

  /// Reads optional `CODECARD_FONT_DIR` path list (OS-native path separator).
  #[must_use]
  pub fn env_font_dirs() -> Vec<PathBuf> {
    std::env::var_os("CODECARD_FONT_DIR")
      .map(|raw| {
        std::env::split_paths(&raw)
          .filter(|p| !p.as_os_str().is_empty())
          .collect()
      })
      .unwrap_or_default()
  }

  /// Inserts `path` at the front of `recent_files`, deduplicating and capping at `limit`.
  pub fn record_recent_file(&mut self, path: PathBuf, limit: usize) {
    if path.as_os_str().is_empty() || limit == 0 {
      return;
    }
    let normalized = fs::canonicalize(&path).unwrap_or(path);
    self.recent_files.retain(|existing| existing != &normalized);
    self.recent_files.insert(0, normalized);
    self.recent_files.truncate(limit);
  }

  /// Returns the clamped Studio code editor font size in CSS px (`10..=24`, default `12`).
  #[must_use]
  pub fn effective_editor_font_size(&self) -> u16 {
    self
      .editor_font_size
      .map_or(DEFAULT_EDITOR_FONT_SIZE, clamp_editor_font_size)
  }
}

/// Returns `true` when raw YAML/JSON IR text explicitly specifies a non-null `theme.preset`.
#[must_use]
pub fn raw_ir_specifies_theme_preset(raw_source: &str) -> bool {
  parse_raw_value(raw_source)
    .ok()
    .and_then(|v| v.get("theme").and_then(|t| t.get("preset")).cloned())
    .is_some_and(|v| !v.is_null())
}

/// Applies the canonical 5-level theme precedence to a parsed [`Document`]:
///
/// 1. Explicit CLI/API `--theme` override
/// 2. Explicit IR `theme.preset` in `raw_source`
/// 3. `CODECARD_THEME` environment variable
/// 4. Persistent user config `theme` (`~/.config/codecard/config.yaml`)
/// 5. Built-in default (`tokyo-night`)
pub fn apply_theme_policy(
  doc: &mut Document,
  raw_source: &str,
  cli_theme: Option<ThemePreset>,
  env_theme: Option<ThemePreset>,
  config_theme: Option<ThemePreset>,
) {
  if let Some(forced) = cli_theme {
    doc.theme.preset = forced;
  } else if !raw_ir_specifies_theme_preset(raw_source) {
    if let Some(env_t) = env_theme {
      doc.theme.preset = env_t;
    } else if let Some(cfg_t) = config_theme {
      doc.theme.preset = cfg_t;
    }
  }
}

const fn default_true() -> bool {
  true
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn user_config_roundtrips_yaml_cleanly() {
    let tmp = std::env::temp_dir().join(format!(
      "codecard-user-config-test-{}.yaml",
      std::process::id()
    ));
    let mut cfg = UserConfig {
      theme: Some(ThemePreset::Dracula),
      font_family: Some("Monaco".to_owned()),
      font_dirs: vec![PathBuf::from("/Library/Fonts")],
      font_files: vec![PathBuf::from("/System/Library/Fonts/Monaco.ttf")],
      system_fonts: true,
      recent_files: Vec::new(),
      locale: Some("zh".to_owned()),
      editor_font_family: Some("Monaco".to_owned()),
      editor_font_size: Some(14),
    };
    assert_eq!(cfg.effective_editor_font_size(), 14);
    assert_eq!(clamp_editor_font_size(6), MIN_EDITOR_FONT_SIZE);
    assert_eq!(clamp_editor_font_size(40), MAX_EDITOR_FONT_SIZE);
    cfg.record_recent_file(PathBuf::from("/tmp/first.codecard.yaml"), 2);
    cfg.record_recent_file(PathBuf::from("/tmp/second.codecard.yaml"), 2);
    cfg.record_recent_file(PathBuf::from("/tmp/first.codecard.yaml"), 2);
    assert_eq!(
      cfg.recent_files,
      vec![
        PathBuf::from("/tmp/first.codecard.yaml"),
        PathBuf::from("/tmp/second.codecard.yaml"),
      ]
    );
    cfg.record_recent_file(PathBuf::from("/tmp/third.codecard.yaml"), 2);
    assert_eq!(cfg.recent_files.len(), 2);
    assert_eq!(
      cfg.recent_files[0],
      PathBuf::from("/tmp/third.codecard.yaml")
    );
    cfg.save_to_path(&tmp).expect("save config");
    let loaded = UserConfig::load_from_path(&tmp).expect("load config");
    let _ = fs::remove_file(&tmp);
    assert_eq!(loaded, cfg);

    // Legacy config YAML without editor_font_* fields must deserialize cleanly with defaults.
    let legacy: UserConfig =
      serde_saphyr::from_str("font_family: Monaco\nlocale: zh\n").expect("parse legacy yaml");
    assert_eq!(legacy.font_family.as_deref(), Some("Monaco"));
    assert_eq!(legacy.editor_font_family, None);
    assert_eq!(legacy.editor_font_size, None);
    assert_eq!(
      legacy.effective_editor_font_size(),
      DEFAULT_EDITOR_FONT_SIZE
    );
  }

  #[test]
  fn theme_policy_enforces_five_level_precedence() {
    let ir_omits_theme = r#"version: "0.1"
meta:
  title: "Implicit Theme"
card:
  kind: "single"
  language: "rust"
  code: "fn main() {}"
"#;
    let ir_explicit_tokyo = r#"version: "0.1"
meta:
  title: "Explicit Tokyo Night"
theme:
  preset: "tokyo-night"
card:
  kind: "single"
  language: "rust"
  code: "fn main() {}"
"#;

    assert!(!raw_ir_specifies_theme_preset(ir_omits_theme));
    assert!(raw_ir_specifies_theme_preset(ir_explicit_tokyo));

    // Level 1: --theme overrides explicit IR, env, and user config.
    let mut doc = Document::parse(ir_explicit_tokyo).expect("parse");
    apply_theme_policy(
      &mut doc,
      ir_explicit_tokyo,
      Some(ThemePreset::Dracula),
      Some(ThemePreset::Nord),
      Some(ThemePreset::MonokaiPro),
    );
    assert_eq!(doc.theme.preset, ThemePreset::Dracula);

    // Level 2: explicit IR theme.preset (even `tokyo-night`) beats env and user config.
    let mut doc = Document::parse(ir_explicit_tokyo).expect("parse");
    apply_theme_policy(
      &mut doc,
      ir_explicit_tokyo,
      None,
      Some(ThemePreset::Nord),
      Some(ThemePreset::MonokaiPro),
    );
    assert_eq!(doc.theme.preset, ThemePreset::TokyoNight);

    // Level 3: CODECARD_THEME beats user config when IR omits theme.preset.
    let mut doc = Document::parse(ir_omits_theme).expect("parse");
    apply_theme_policy(
      &mut doc,
      ir_omits_theme,
      None,
      Some(ThemePreset::Nord),
      Some(ThemePreset::MonokaiPro),
    );
    assert_eq!(doc.theme.preset, ThemePreset::Nord);

    // Level 4: user config beats built-in default when IR & env omit theme.
    let mut doc = Document::parse(ir_omits_theme).expect("parse");
    apply_theme_policy(
      &mut doc,
      ir_omits_theme,
      None,
      None,
      Some(ThemePreset::MonokaiPro),
    );
    assert_eq!(doc.theme.preset, ThemePreset::MonokaiPro);

    // Level 5: built-in fallback is tokyo-night.
    let mut doc = Document::parse(ir_omits_theme).expect("parse");
    apply_theme_policy(&mut doc, ir_omits_theme, None, None, None);
    assert_eq!(doc.theme.preset, ThemePreset::TokyoNight);
  }
}
