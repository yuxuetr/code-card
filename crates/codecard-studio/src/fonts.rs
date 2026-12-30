//! Embedded `@font-face` stylesheet generation from `codecard-core`'s 7 bundled
//! SIL OFL 1.1 `jb_noto` fonts (`JetBrains Mono`, `Inter`, `Noto Sans SC`).
//!
//! Injecting the exact same font binaries into `WKWebView` keeps Desktop Studio
//! preview text metrics aligned with `cosmic-text` / `resvg` / `svg2pdf` CLI exports
//! with zero system-font fallback drift and zero external network requests.

use std::sync::OnceLock;

use codecard_core::text::FontBundle;

const BASE64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encodes `bytes` using standard RFC 4648 base64 without line breaks.
#[must_use]
pub fn encode_base64(bytes: &[u8]) -> String {
  if bytes.is_empty() {
    return String::new();
  }
  let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
  for chunk in bytes.chunks(3) {
    let b0 = u32::from(chunk[0]);
    let b1 = chunk.get(1).copied().map_or(0, u32::from);
    let b2 = chunk.get(2).copied().map_or(0, u32::from);
    let triple = (b0 << 16) | (b1 << 8) | b2;

    out.push(char::from(BASE64_TABLE[((triple >> 18) & 0x3F) as usize]));
    out.push(char::from(BASE64_TABLE[((triple >> 12) & 0x3F) as usize]));
    if chunk.len() > 1 {
      out.push(char::from(BASE64_TABLE[((triple >> 6) & 0x3F) as usize]));
    } else {
      out.push('=');
    }
    if chunk.len() > 2 {
      out.push(char::from(BASE64_TABLE[(triple & 0x3F) as usize]));
    } else {
      out.push('=');
    }
  }
  out
}

/// Builds `@font-face` rules for all 7 bundled SIL OFL 1.1 `jb_noto` font faces.
#[must_use]
pub fn build_font_face_css() -> String {
  let assets = FontBundle::bundled_assets();
  let mut css = String::with_capacity(64 * 1024);
  for asset in assets {
    let encoded = encode_base64(asset.bytes);
    css.push_str(&format!(
      "@font-face {{\n  font-family: '{}';\n  font-style: {};\n  font-weight: {};\n  font-display: block;\n  src: url('data:{};base64,{}') format('{}');\n}}\n",
      asset.family, asset.style, asset.weight, asset.mime, encoded, asset.format
    ));
  }
  css
}

/// Builds `@font-face` rules for any dynamically loaded custom `.ttf`/`.otf` faces
/// inside `bundle` (such as user-selected `.ttf` files or on-demand system `Monaco.ttf`)
/// so `WKWebView` preview text stays pixel-aligned with `cosmic-text` / `resvg` / `svg2pdf`.
#[must_use]
pub fn build_custom_font_face_css(bundle: &FontBundle) -> String {
  let assets = bundle.custom_face_assets();
  if assets.is_empty() {
    return String::new();
  }
  let mut css = String::with_capacity(assets.len() * 32 * 1024);
  for asset in assets {
    let encoded = encode_base64(&asset.bytes);
    let escaped_family = asset.family.replace('\\', "\\\\").replace('\'', "\\'");
    css.push_str(&format!(
      "@font-face {{\n  font-family: '{}';\n  font-style: {};\n  font-weight: {};\n  font-display: block;\n  src: url('data:{};base64,{}') format('{}');\n}}\n",
      escaped_family, asset.style, asset.weight, asset.mime, encoded, asset.format
    ));
  }
  css
}

/// Returns a process-cached `@font-face` stylesheet so repeated renders do not
/// re-encode the bundled font binaries.
#[must_use]
pub fn bundled_font_face_css() -> &'static str {
  static CACHE: OnceLock<String> = OnceLock::new();
  CACHE.get_or_init(build_font_face_css).as_str()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn rfc4648_base64_vectors_match() {
    assert_eq!(encode_base64(b""), "");
    assert_eq!(encode_base64(b"f"), "Zg==");
    assert_eq!(encode_base64(b"fo"), "Zm8=");
    assert_eq!(encode_base64(b"foo"), "Zm9v");
    assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
  }

  #[test]
  fn bundled_font_face_css_contains_all_seven_faces() {
    let css = bundled_font_face_css();
    assert_eq!(css.matches("@font-face").count(), 7);
    assert!(css.contains("font-family: 'JetBrains Mono';"));
    assert!(css.contains("font-family: 'Inter';"));
    assert!(css.contains("font-family: 'Noto Sans SC';"));
    assert!(css.contains("font-style: italic;"));
    assert!(css.contains("font-weight: 700;"));
    assert!(css.contains("data:font/ttf;base64,"));
    assert!(css.contains("data:font/otf;base64,"));
    assert!(std::ptr::eq(css, bundled_font_face_css()));
  }
}
