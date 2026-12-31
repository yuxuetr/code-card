//! Optional local `specdraw` CLI bridge for cross-tool PPTX injection & video compositing.
//!
//! Keeps `codecard-core` 100% free of subprocess calls while enabling one-command dual-engine
//! workflows when `specdraw` is installed on `PATH` (with clear fallback instructions if absent).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};

/// Probes whether the optional `specdraw` binary is installed on `PATH`.
#[must_use]
pub fn detect_specdraw() -> Option<String> {
  let out = ProcessCommand::new("specdraw")
    .arg("--version")
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .output()
    .ok()?;
  if !out.status.success() {
    return None;
  }
  let text = String::from_utf8_lossy(&out.stdout);
  text.lines().next().map(|l| l.trim().to_string())
}

/// Returns `true` when `path` looks like a SpecDraw IR source (`.specdraw.yaml`, `.specdraw.json`,
/// or `.specdraw`).
#[must_use]
pub fn is_specdraw_ir_path(path: &Path) -> bool {
  let lower = path
    .file_name()
    .and_then(|s| s.to_str())
    .map(str::to_ascii_lowercase)
    .unwrap_or_default();
  lower.ends_with(".specdraw.yaml")
    || lower.ends_with(".specdraw.yml")
    || lower.ends_with(".specdraw.json")
    || lower.ends_with(".specdraw")
}

/// Parses an optional `<slug>=<path>` mapping or plain `<path>` (falling back to `default_slug`).
pub fn parse_slug_path_spec(
  raw: &str,
  default_slug: impl FnOnce(&Path) -> String,
) -> (String, PathBuf) {
  if let Some((slug, path_str)) = raw.split_once('=') {
    let clean_slug = slug.trim();
    let clean_path = path_str.trim();
    if !clean_slug.is_empty() && !clean_path.is_empty() {
      return (clean_slug.to_string(), PathBuf::from(clean_path));
    }
  }
  let path = PathBuf::from(raw.trim());
  let slug = default_slug(&path);
  (slug, path)
}

/// Infers a diagram slug from a `.specdraw.yaml` / `.specdraw.json` file: prefers `meta.slug`
/// when present and non-empty, otherwise strips `.specdraw.*` from the filename stem.
#[must_use]
pub fn infer_specdraw_slug(path: &Path) -> String {
  if let Ok(raw) = fs::read_to_string(path)
    && let Some(slug) = extract_meta_slug_from_text(&raw)
  {
    return slug;
  }
  strip_specdraw_stem(path)
}

fn extract_meta_slug_from_text(raw: &str) -> Option<String> {
  let trimmed = raw.trim_start();
  if trimmed.starts_with('{') {
    let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let slug = val.get("meta")?.get("slug")?.as_str()?.trim();
    return (!slug.is_empty()).then(|| slug.to_string());
  }
  let mut in_meta = false;
  for line in raw.lines() {
    let without_comment = line.split('#').next().unwrap_or(line);
    let clean = without_comment.trim_end();
    if clean.trim().is_empty() {
      continue;
    }
    let indent = clean.len() - clean.trim_start().len();
    if indent == 0 {
      in_meta = clean.trim() == "meta:";
      continue;
    }
    if in_meta && let Some(rest) = clean.trim_start().strip_prefix("slug:") {
      let val = rest.trim().trim_matches('"').trim_matches('\'').trim();
      if !val.is_empty() {
        return Some(val.to_string());
      }
    }
  }
  None
}

/// Infers an asset slug from an image path stem (e.g. `arch.light.png` → `arch`).
#[must_use]
pub fn infer_asset_slug(path: &Path) -> String {
  let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("asset");
  for suffix in [".light", ".dark", ".blueprint", ".academic", ".sketch"] {
    if let Some(stripped) = stem.strip_suffix(suffix)
      && !stripped.is_empty()
    {
      return stripped.to_string();
    }
  }
  stem.to_string()
}

fn strip_specdraw_stem(path: &Path) -> String {
  let name = path
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or("diagram");
  for suffix in [
    ".specdraw.yaml",
    ".specdraw.yml",
    ".specdraw.json",
    ".specdraw",
    ".yaml",
    ".yml",
    ".json",
  ] {
    if let Some(stripped) = name.strip_suffix(suffix)
      && !stripped.is_empty()
    {
      return stripped.to_string();
    }
  }
  path
    .file_stem()
    .and_then(|s| s.to_str())
    .unwrap_or("diagram")
    .to_string()
}

/// Renders a SpecDraw IR file to PNG bytes at `scale` using the local optional `specdraw` CLI.
///
/// Returns `(png_bytes, specdraw_version)` on success, or an actionable error with install &
/// manual fallback commands if `specdraw` is not installed.
pub fn render_specdraw_to_png_bytes(
  input: &Path,
  theme: &str,
  scale: f32,
) -> Result<(Vec<u8>, String), String> {
  if !input.exists() {
    return Err(format!(
      "SpecDraw input file '{}' does not exist",
      input.display()
    ));
  }
  let slug = infer_specdraw_slug(input);
  let Some(version) = detect_specdraw() else {
    return Err(format!(
      "`specdraw` CLI was not found on PATH while rendering '{}'. Install it (`brew install specdraw/tap/specdraw` or `cargo install specdraw-cli`), or pre-render a PNG and pass `--asset {slug}=<rendered.png>` instead.",
      input.display()
    ));
  };

  let unique = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| d.as_nanos());
  let tmp_dir =
    std::env::temp_dir().join(format!("codecard-specdraw-{}-{unique}", std::process::id()));
  fs::create_dir_all(&tmp_dir).map_err(|e| format!("failed to create temp specdraw dir: {e}"))?;

  let clamped_scale = scale.clamp(0.25, 8.0);
  let scale_arg = format!("{clamped_scale:.2}");
  let out = ProcessCommand::new("specdraw")
    .args([
      "render",
      &input.display().to_string(),
      "--out-dir",
      &tmp_dir.display().to_string(),
      "--stem",
      "diagram",
      "--formats",
      "png",
      "--themes",
      theme,
      "--scale",
      &scale_arg,
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .output()
    .map_err(|e| format!("failed to spawn `specdraw`: {e}"))?;

  if !out.status.success() {
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let _ = fs::remove_dir_all(&tmp_dir);
    let detail = if !stderr.is_empty() { stderr } else { stdout };
    return Err(format!(
      "`specdraw render` failed for '{}' (status {}): {detail}",
      input.display(),
      out.status
    ));
  }

  let mut png_files: Vec<PathBuf> = fs::read_dir(&tmp_dir)
    .map_err(|e| format!("failed to scan temp specdraw dir: {e}"))?
    .filter_map(Result::ok)
    .map(|e| e.path())
    .filter(|p| {
      p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    })
    .collect();
  png_files.sort();

  let bytes_res = match png_files.first() {
    Some(png_path) => fs::read(png_path)
      .map_err(|e| format!("failed to read specdraw PNG '{}': {e}", png_path.display())),
    None => Err(format!(
      "`specdraw render` succeeded for '{}' but produced no PNG file in '{}'",
      input.display(),
      tmp_dir.display()
    )),
  };

  let _ = fs::remove_dir_all(&tmp_dir);
  bytes_res.map(|bytes| (bytes, version))
}

/// Renders a SpecDraw IR file directly to `out_png` on disk (used by video compositing).
pub fn render_specdraw_to_png_file(
  input: &Path,
  theme: &str,
  scale: f32,
  out_png: &Path,
) -> Result<String, String> {
  let (bytes, version) = render_specdraw_to_png_bytes(input, theme, scale)?;
  if let Some(parent) = out_png.parent().filter(|p| !p.as_os_str().is_empty()) {
    fs::create_dir_all(parent)
      .map_err(|e| format!("failed to create directory '{}': {e}", parent.display()))?;
  }
  fs::write(out_png, &bytes).map_err(|e| {
    format!(
      "failed to write rendered specdraw PNG '{}': {e}",
      out_png.display()
    )
  })?;
  Ok(version)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_slug_path_specs_and_detects_specdraw_paths() {
    assert!(is_specdraw_ir_path(Path::new(
      "diagrams/system.specdraw.yaml"
    )));
    assert!(is_specdraw_ir_path(Path::new("flow.specdraw.json")));
    assert!(is_specdraw_ir_path(Path::new("arch.specdraw")));
    assert!(!is_specdraw_ir_path(Path::new("card.codecard.yaml")));
    assert!(!is_specdraw_ir_path(Path::new("bg.png")));

    let (s1, p1) = parse_slug_path_spec("arch=docs/my-arch.specdraw.yaml", infer_specdraw_slug);
    assert_eq!(s1, "arch");
    assert_eq!(p1, PathBuf::from("docs/my-arch.specdraw.yaml"));

    let (s2, p2) = parse_slug_path_spec("docs/system-arch.specdraw.yaml", infer_specdraw_slug);
    assert_eq!(s2, "system-arch");
    assert_eq!(p2, PathBuf::from("docs/system-arch.specdraw.yaml"));

    assert_eq!(
      infer_asset_slug(Path::new("out/pipeline.light.png")),
      "pipeline"
    );
    assert_eq!(infer_asset_slug(Path::new("logo.png")), "logo");
  }

  #[test]
  fn renders_real_specdraw_diagram_to_valid_png_when_installed() {
    if detect_specdraw().is_none() {
      return;
    }
    let tmp = std::env::temp_dir().join(format!("codecard-specdraw-e2e-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    let ir_path = tmp.join("system-arch.specdraw.yaml");
    let init_out = ProcessCommand::new("specdraw")
      .args(["init", "--kind", "arch"])
      .output()
      .expect("specdraw init");
    assert!(init_out.status.success());
    let ir_yaml = String::from_utf8(init_out.stdout)
      .expect("utf8")
      .replace("slug: \"diagram\"", "slug: \"system-arch\"");
    fs::write(&ir_path, ir_yaml).expect("write specdraw ir");

    assert_eq!(infer_specdraw_slug(&ir_path), "system-arch");
    let (png_bytes, version) =
      render_specdraw_to_png_bytes(&ir_path, "light", 1.5).expect("render specdraw png");
    assert!(!version.is_empty());
    let payload = codecard_core::export::pptx::PptxImagePayload::from_png_bytes(png_bytes, "arch")
      .expect("valid png");
    assert!(payload.width_px >= 1000 && payload.height_px >= 500);

    let _ = fs::remove_dir_all(&tmp);
  }
}
