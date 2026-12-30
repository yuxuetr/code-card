//! Optional user-level default preferences (`~/.config/codecard/config.yaml`).
//!
//! Read explicitly by CLI and Desktop Studio entrypoints (never implicitly inside pure
//! `codecard-core` layout/lint/render functions) so library calls and unit tests remain
//! 100% deterministic.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Persistent user defaults loaded from `~/.config/codecard/config.yaml`
/// (overrideable via `CODECARD_CONFIG`; disabled when `CODECARD_NO_CONFIG` is set).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserConfig {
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
}

impl Default for UserConfig {
  fn default() -> Self {
    Self {
      font_family: None,
      font_dirs: Vec::new(),
      font_files: Vec::new(),
      system_fonts: true,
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
    let cfg = UserConfig {
      font_family: Some("Monaco".to_owned()),
      font_dirs: vec![PathBuf::from("/Library/Fonts")],
      font_files: vec![PathBuf::from("/System/Library/Fonts/Monaco.ttf")],
      system_fonts: true,
    };
    cfg.save_to_path(&tmp).expect("save config");
    let loaded = UserConfig::load_from_path(&tmp).expect("load config");
    let _ = fs::remove_file(&tmp);
    assert_eq!(loaded, cfg);
  }
}
