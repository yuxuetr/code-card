//! Cross-platform native OS clipboard helpers for CodeCard Studio.
//!
//! On macOS, writes lossless PNG bytes directly to `NSPasteboardTypePNG` (`public.png`),
//! completely bypassing AppKit's `NSImage` -> `ImageIO` -> `libTIFF` re-encoding path
//! (which crashes with `SIGBUS` when Homebrew's `libtiff.6.dylib` is on `LD_LIBRARY_PATH`).
//! Uses `arboard` for UTF-8 text copy and non-macOS straight-RGBA image clipboard writes.

#[cfg(not(target_os = "macos"))]
use std::borrow::Cow;

use arboard::Clipboard;
#[cfg(not(target_os = "macos"))]
use arboard::ImageData;
use codecard_core::render::RenderedPixmap;

const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Writes UTF-8 text (pure SVG or canonical IR YAML/JSON) to the OS clipboard.
pub fn copy_text(text: &str) -> Result<(), String> {
  let mut clipboard =
    Clipboard::new().map_err(|e| format!("failed to open system clipboard: {e}"))?;
  clipboard
    .set_text(text.to_owned())
    .map_err(|e| format!("failed to copy text to clipboard: {e}"))
}

/// Validates PNG signature + IHDR chunk and returns `(width, height)` in pixels.
pub fn validate_png_bytes(png: &[u8]) -> Result<(u32, u32), String> {
  if png.len() < 24 || &png[..8] != PNG_SIGNATURE {
    return Err("clipboard payload is not a valid PNG image".to_owned());
  }
  if &png[12..16] != b"IHDR" {
    return Err("clipboard PNG is missing an IHDR header chunk".to_owned());
  }
  let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
  let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
  if width == 0 || height == 0 {
    return Err("cannot copy empty 0x0 PNG image to clipboard".to_owned());
  }
  Ok((width, height))
}

/// Copies a rendered code card to the OS clipboard as a lossless transparent PNG.
///
/// On macOS, encodes PNG in pure Rust (`tiny_skia`) and writes directly to
/// `NSPasteboardTypePNG` without touching `NSImage`, `ImageIO`, or `libTIFF`.
pub fn copy_rendered_png(pixmap: &RenderedPixmap) -> Result<(u32, u32), String> {
  #[cfg(target_os = "macos")]
  {
    let png = pixmap.encode_png().map_err(|e| e.to_string())?;
    copy_png_bytes(&png)
  }
  #[cfg(not(target_os = "macos"))]
  {
    let straight = pixmap.to_straight_rgba();
    let expected = (pixmap.width as usize)
      .checked_mul(pixmap.height as usize)
      .and_then(|px| px.checked_mul(4))
      .ok_or_else(|| "clipboard image dimensions overflowed".to_owned())?;
    if pixmap.width == 0 || pixmap.height == 0 || straight.len() != expected {
      return Err("invalid RGBA buffer for clipboard".to_owned());
    }
    let mut clipboard =
      Clipboard::new().map_err(|e| format!("failed to open system clipboard: {e}"))?;
    clipboard
      .set_image(ImageData {
        width: pixmap.width as usize,
        height: pixmap.height as usize,
        bytes: Cow::Borrowed(&straight),
      })
      .map_err(|e| format!("failed to copy PNG image to clipboard: {e}"))?;
    Ok((pixmap.width, pixmap.height))
  }
}

/// Writes validated lossless PNG bytes directly to macOS `NSPasteboardTypePNG`.
#[cfg(target_os = "macos")]
pub fn copy_png_bytes(png: &[u8]) -> Result<(u32, u32), String> {
  use objc2::rc::{Retained, autoreleasepool};
  use objc2::{ClassType, msg_send};
  use objc2_app_kit::NSPasteboard;

  let dims = validate_png_bytes(png)?;
  autoreleasepool(|_| {
    let pasteboard: Option<Retained<NSPasteboard>> =
      unsafe { msg_send![NSPasteboard::class(), generalPasteboard] };
    let pasteboard =
      pasteboard.ok_or_else(|| "system clipboard (NSPasteboard) is unavailable".to_owned())?;
    write_png_to_pasteboard(&pasteboard, png)?;
    Ok(dims)
  })
}

#[cfg(target_os = "macos")]
fn write_png_to_pasteboard(
  pasteboard: &objc2_app_kit::NSPasteboard,
  png: &[u8],
) -> Result<(), String> {
  use objc2_app_kit::NSPasteboardTypePNG;
  use objc2_foundation::NSData;

  pasteboard.clearContents();
  let data = NSData::with_bytes(png);
  let png_type = unsafe { NSPasteboardTypePNG };
  if pasteboard.setData_forType(Some(&data), png_type) {
    Ok(())
  } else {
    Err("failed to write PNG bytes to macOS pasteboard (NSPasteboardTypePNG)".to_owned())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  #[cfg(target_os = "macos")]
  use crate::state::{BuiltInSample, StudioWorkspace};

  #[test]
  fn validate_png_bytes_checks_magic_ihdr_and_dimensions() {
    let mut valid = Vec::from(*PNG_SIGNATURE);
    valid.extend_from_slice(&13u32.to_be_bytes());
    valid.extend_from_slice(b"IHDR");
    valid.extend_from_slice(&640u32.to_be_bytes());
    valid.extend_from_slice(&360u32.to_be_bytes());
    assert_eq!(validate_png_bytes(&valid), Ok((640, 360)));

    assert!(validate_png_bytes(b"").is_err());
    assert!(validate_png_bytes(b"not a png payload at all!!").is_err());

    let mut zero_w = valid.clone();
    zero_w[16..20].copy_from_slice(&0u32.to_be_bytes());
    assert!(validate_png_bytes(&zero_w).is_err());
  }

  #[cfg(target_os = "macos")]
  #[test]
  fn macos_private_pasteboard_roundtrips_pure_rust_png_without_imageio() {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::{ClassType, msg_send};
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG};

    let mut ws = StudioWorkspace::from_sample(BuiltInSample::PptSingle).expect("load sample");
    let png = ws.render_current_png_bytes(1.0).expect("render png");
    let (w, h) = validate_png_bytes(&png).expect("valid png bytes");
    assert!(w > 200 && h > 100);

    autoreleasepool(|_| {
      let pb: Option<Retained<NSPasteboard>> =
        unsafe { msg_send![NSPasteboard::class(), pasteboardWithUniqueName] };
      let Some(pb) = pb else {
        return;
      };
      write_png_to_pasteboard(&pb, &png).expect("write png to ephemeral pasteboard");
      let png_type = unsafe { NSPasteboardTypePNG };
      let read_back = pb
        .dataForType(png_type)
        .expect("read back NSPasteboardTypePNG");
      assert_eq!(read_back.to_vec(), png);
    });
  }
}
