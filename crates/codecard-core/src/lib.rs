//! Pure-Rust AI-native declarative code card and code animation core (`codecard-core`).
//!
//! Built with zero GUI/Dioxus/C-toolchain dependencies so the exact same engine compiles
//! natively (CLI, MCP, Studio) and to `wasm32-unknown-unknown`.

pub mod anchor;
pub mod animate;
#[cfg(not(target_arch = "wasm32"))]
pub mod config;
pub mod diagnostics;
pub mod diff;
pub mod export;
pub mod highlight;
pub mod ir;
pub mod layout;
pub mod lint;
pub mod render;
pub mod source;
pub mod text;
pub mod theme;
pub mod trace;
pub mod visual;
#[cfg(feature = "wasm")]
pub mod wasm;

use std::sync::OnceLock;

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::Serialize;
use syntect::parsing::{SyntaxReference, SyntaxSet};
use thiserror::Error;

/// Canonical IR specification version emitted by this crate (`IR v1.0`).
pub const IR_VERSION: &str = "1.0";

/// All IR schema versions accepted by `codecard-core` (`1.0` canonical + permanent `0.1` compatibility).
pub const SUPPORTED_IR_VERSIONS: &[&str] = &["1.0", "0.1"];

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();

/// Detected serialization format of a CodeCard IR source string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum IrFormat {
  Yaml,
  Json,
}

/// Errors returned while sniffing or parsing raw IR syntax.
#[derive(Debug, Error)]
pub enum ParseError {
  #[error("invalid JSON IR: {0}")]
  Json(#[from] serde_json::Error),
  #[error("invalid YAML IR: {0}")]
  Yaml(#[from] serde_saphyr::Error),
}

/// Machine-readable summary of engine version and compiled capabilities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct EngineCapabilities {
  pub version: &'static str,
  pub ir_version: &'static str,
  pub syntax_count: usize,
  pub pure_rust_regex: bool,
}

/// Returns `true` when `version` is accepted by this crate.
#[must_use]
pub fn is_supported_ir_version(version: &str) -> bool {
  SUPPORTED_IR_VERSIONS.contains(&version)
}

/// Sniffs whether raw IR source text starts as JSON (`{`) or YAML.
#[must_use]
pub fn detect_ir_format(source: &str) -> IrFormat {
  if source.trim_start().starts_with('{') {
    IrFormat::Json
  } else {
    IrFormat::Yaml
  }
}

/// Parses a YAML or JSON IR string into a generic JSON value for syntax verification.
pub fn parse_raw_value(source: &str) -> Result<serde_json::Value, ParseError> {
  match detect_ir_format(source) {
    IrFormat::Json => Ok(serde_json::from_str(source)?),
    IrFormat::Yaml => Ok(serde_saphyr::from_str(source)?),
  }
}

/// Returns the cached pure-Rust `SyntaxSet` (`two-face` 199-language extended set when
/// `extended-syntaxes` is enabled, or the curated 38-language WASM core pack otherwise).
#[must_use]
pub fn syntax_set() -> &'static SyntaxSet {
  SYNTAX_SET.get_or_init(|| {
    #[cfg(feature = "extended-syntaxes")]
    {
      two_face::syntax::extra_newlines()
    }
    #[cfg(not(feature = "extended-syntaxes"))]
    {
      syntect::dumps::from_binary(include_bytes!("../assets/syntaxes-wasm.packdump"))
    }
  })
}

/// Returns the number of bundled syntax definitions available in the pure-Rust engine.
#[must_use]
pub fn supported_syntax_count() -> usize {
  syntax_set().syntaxes().len()
}

/// Resolves a language token, alias, or name to its `syntect` grammar definition.
#[must_use]
pub fn resolve_syntax(language: &str) -> Option<&'static SyntaxReference> {
  let ss = syntax_set();
  let key = language.trim().to_ascii_lowercase();
  let (token, name) = match key.as_str() {
    "rs" | "rust" => ("rs", "Rust"),
    "ts" | "typescript" => ("ts", "TypeScript"),
    "tsx" | "typescriptreact" => ("tsx", "TypeScriptReact"),
    "py" | "python" => ("py", "Python"),
    "go" | "golang" => ("go", "Go"),
    "sql" => ("sql", "SQL"),
    "sh" | "bash" | "shell" | "zsh" => ("sh", "Bourne Again Shell (bash)"),
    "diff" | "patch" => ("diff", "Diff"),
    "dockerfile" | "docker" => ("Dockerfile", "Dockerfile"),
    _ => (key.as_str(), language.trim()),
  };

  ss.find_syntax_by_token(token)
    .or_else(|| ss.find_syntax_by_name(name))
    .or_else(|| ss.find_syntax_by_extension(token))
    .or_else(|| ss.find_syntax_by_token(language.trim()))
}

/// Returns structured version and capability metadata for CLI/MCP `info`.
#[must_use]
pub fn engine_capabilities() -> EngineCapabilities {
  EngineCapabilities {
    version: env!("CARGO_PKG_VERSION"),
    ir_version: IR_VERSION,
    syntax_count: supported_syntax_count(),
    pure_rust_regex: true,
  }
}

/// Returns a brief human-readable engine capability summary string.
#[must_use]
pub fn engine_banner() -> String {
  format!(
    "codecard-core v{} (IR v{}, {} pure-Rust syntaxes)",
    env!("CARGO_PKG_VERSION"),
    IR_VERSION,
    supported_syntax_count()
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn ir_version_check_accepts_v1_0_and_v0_1() {
    assert_eq!(IR_VERSION, "1.0");
    assert!(is_supported_ir_version("1.0"));
    assert!(is_supported_ir_version("0.1"));
    assert!(!is_supported_ir_version("0.2"));
    assert!(!is_supported_ir_version("2.0"));
  }

  #[test]
  fn pure_rust_syntax_set_covers_all_core_languages() {
    #[cfg(feature = "extended-syntaxes")]
    assert!(supported_syntax_count() >= 150);
    #[cfg(not(feature = "extended-syntaxes"))]
    assert!(supported_syntax_count() >= 30);
    for lang in [
      "rust", "ts", "tsx", "js", "python", "go", "c", "cpp", "java", "sql", "bash", "yaml", "json",
      "toml", "html", "css", "diff", "markdown",
    ] {
      let resolved = resolve_syntax(lang);
      assert!(resolved.is_some(), "expected syntax for '{lang}'");
    }
    assert!(engine_banner().contains("IR v1.0"));
    let caps = engine_capabilities();
    assert!(caps.pure_rust_regex);
    assert_eq!(caps.ir_version, "1.0");
  }

  #[test]
  fn all_four_golden_fixtures_parse_cleanly() {
    let fixtures: [(&str, IrFormat, &str); 4] = [
      (
        include_str!("../tests/fixtures/ppt-tokio-mutex.codecard.yaml"),
        IrFormat::Yaml,
        "single",
      ),
      (
        include_str!("../tests/fixtures/pdf-lock-comparison.codecard.yaml"),
        IrFormat::Yaml,
        "split",
      ),
      (
        include_str!("../tests/fixtures/diff-auth-constant-time.codecard.yaml"),
        IrFormat::Yaml,
        "diff",
      ),
      (
        include_str!("../tests/fixtures/video-auth-refactor.codecard.json"),
        IrFormat::Json,
        "sequence",
      ),
    ];

    for (raw, expected_fmt, expected_kind) in fixtures {
      assert_eq!(detect_ir_format(raw), expected_fmt);
      let val = parse_raw_value(raw).expect("golden fixture must parse cleanly");
      assert_eq!(val["version"], "1.0");
      assert_eq!(val["card"]["kind"], expected_kind);
    }
  }

  #[cfg(feature = "schema")]
  #[test]
  fn engine_capabilities_schema_generates_cleanly() {
    let schema = schemars::schema_for!(EngineCapabilities);
    let json = serde_json::to_string(&schema).expect("serialize schema");
    assert!(json.contains("ir_version"));
    assert!(json.contains("syntax_count"));
  }
}
