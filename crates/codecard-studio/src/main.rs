//! Native Desktop Studio binary entrypoint for `codecard-studio`.

use std::path::PathBuf;

#[cfg(target_os = "macos")]
use codecard_core::render::RenderedPixmap;
use codecard_core::render::export::render_svg_to_pixmap;
use codecard_core::text::FontBundle;
use codecard_studio::{
  BuiltInSample, OpenFileQueue, StudioApp, StudioFontOptions, StudioLaunchConfig, UiLocale,
  decode_file_url_str,
};
use dioxus::desktop::tao::event::{Event, WindowEvent};
use dioxus::desktop::tao::window::Icon;
use dioxus::desktop::{Config, LogicalSize, WindowBuilder};
use dioxus::prelude::*;

/// Minimal pure-SVG brand icon (`256x256`, zero `<foreignObject>`, zero text).
const APP_ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">
  <rect x="8" y="8" width="240" height="240" rx="54" fill="#1A1B26" stroke="#3B4261" stroke-width="6"/>
  <circle cx="52" cy="48" r="9" fill="#FF5F56"/>
  <circle cx="80" cy="48" r="9" fill="#FFBD2E"/>
  <circle cx="108" cy="48" r="9" fill="#27C93F"/>
  <rect x="34" y="82" width="188" height="24" rx="8" fill="#7AA2F7" fill-opacity="0.22"/>
  <rect x="34" y="82" width="8" height="24" rx="4" fill="#7AA2F7"/>
  <rect x="54" y="90" width="124" height="8" rx="4" fill="#C0CAF5"/>
  <rect x="54" y="128" width="146" height="8" rx="4" fill="#9ECE6A"/>
  <rect x="54" y="156" width="96" height="8" rx="4" fill="#BB9AF7"/>
  <rect x="54" y="184" width="132" height="8" rx="4" fill="#7DCFFF"/>
</svg>"##;

fn main() {
  let raw_args: Vec<String> = std::env::args().skip(1).collect();
  if let Some(pos) = raw_args.iter().position(|a| a == "--export-icon")
    && let Some(out_path) = raw_args.get(pos + 1)
  {
    match export_brand_icon_png(std::path::Path::new(out_path)) {
      Ok(()) => return,
      Err(err) => {
        eprintln!("failed to export CodeCard icon: {err}");
        std::process::exit(1);
      }
    }
  }

  #[cfg(target_os = "macos")]
  reexec_without_poisoned_dylib_env();

  let open_queue = OpenFileQueue::default();
  let mut config = parse_launch_config(raw_args.into_iter());
  config.open_queue = open_queue.clone();
  let mut window = WindowBuilder::new()
    .with_title("CodeCard")
    .with_inner_size(LogicalSize::new(1440.0, 920.0))
    .with_min_inner_size(LogicalSize::new(960.0, 640.0));

  if let Ok(pixmap) = render_svg_to_pixmap(APP_ICON_SVG, &FontBundle::empty(), 1.0)
    && let Ok(icon) = Icon::from_rgba(pixmap.to_straight_rgba(), pixmap.width, pixmap.height)
  {
    window = window.with_window_icon(Some(icon));
  }

  let event_queue = open_queue;
  let desktop_cfg = Config::new()
    .with_window(window)
    .with_custom_event_handler(move |event, _| match event {
      Event::Opened { urls } => {
        for url in urls {
          if let Ok(path) = url.to_file_path() {
            event_queue.push_path(path);
          } else {
            event_queue.push_url_str(url.as_str());
          }
        }
      }
      Event::WindowEvent {
        event: WindowEvent::DroppedFile(path),
        ..
      } => {
        event_queue.push_path(path.clone());
      }
      _ => {}
    });

  dioxus::LaunchBuilder::desktop()
    .with_cfg(desktop_cfg)
    .with_context(config)
    .launch(desktop_root);
}

fn export_brand_icon_png(out_path: &std::path::Path) -> Result<(), String> {
  let pix =
    render_svg_to_pixmap(APP_ICON_SVG, &FontBundle::empty(), 4.0).map_err(|e| e.to_string())?;
  let png = pix.encode_png().map_err(|e| e.to_string())?;
  if let Some(parent) = out_path.parent()
    && !parent.as_os_str().is_empty()
  {
    std::fs::create_dir_all(parent)
      .map_err(|e| format!("failed to create dir '{}': {e}", parent.display()))?;
  }
  std::fs::write(out_path, png)
    .map_err(|e| format!("failed to write '{}': {e}", out_path.display()))
}

/// On macOS, user shells with `LD_LIBRARY_PATH=/opt/homebrew/lib` cause Apple's
/// `ShareKit` -> `IconServices` -> `ImageIO` background queue to load Homebrew's
/// `libpng`/`libtiff` and abort with `SIGBUS (0x0bad4007)`. Re-exec cleanly once
/// without those loader variables before AppKit/WebKit initializes.
#[cfg(target_os = "macos")]
fn reexec_without_poisoned_dylib_env() {
  use std::os::unix::process::CommandExt;

  if std::env::var_os("CODECARD_STUDIO_CLEAN_ENV").is_some() {
    return;
  }
  let has_poison = std::env::var_os("LD_LIBRARY_PATH").is_some()
    || std::env::var_os("DYLD_LIBRARY_PATH").is_some();
  if !has_poison {
    return;
  }
  if let Ok(exe) = std::env::current_exe() {
    let mut cmd = std::process::Command::new(exe);
    cmd
      .args(std::env::args_os().skip(1))
      .env_remove("LD_LIBRARY_PATH")
      .env_remove("DYLD_LIBRARY_PATH")
      .env("CODECARD_STUDIO_CLEAN_ENV", "1");
    let _ = cmd.exec();
  }
}

fn desktop_root() -> Element {
  #[cfg(target_os = "macos")]
  use_hook(|| {
    if let Ok(pixmap) = render_svg_to_pixmap(APP_ICON_SVG, &FontBundle::empty(), 1.0) {
      apply_macos_dock_icon(&pixmap);
    }
  });

  let config = try_use_context::<StudioLaunchConfig>().unwrap_or_default();
  rsx! {
    StudioApp { config }
  }
}

/// Builds a macOS `NSImage` directly from straight RGBA pixels via `NSBitmapImageRep`,
/// bypassing `NSImage::initWithData` / `ImageIO` / `libTIFF` `SIGBUS` hazards.
#[cfg(target_os = "macos")]
fn build_macos_nsimage_from_pixmap(
  pixmap: &RenderedPixmap,
) -> Option<objc2::rc::Retained<objc2_app_kit::NSImage>> {
  use objc2::AnyThread;
  use objc2_app_kit::{NSBitmapFormat, NSBitmapImageRep, NSCalibratedRGBColorSpace, NSImage};
  use objc2_foundation::NSSize;

  let straight = pixmap.to_straight_rgba();
  let width = isize::try_from(pixmap.width).ok()?;
  let height = isize::try_from(pixmap.height).ok()?;
  let expected_len = usize::try_from(pixmap.width)
    .ok()?
    .checked_mul(usize::try_from(pixmap.height).ok()?)?
    .checked_mul(4)?;
  if width <= 0 || height <= 0 || straight.len() != expected_len {
    return None;
  }
  let bytes_per_row = width.checked_mul(4)?;

  // SAFETY: Passing null `planes` lets AppKit allocate and own the bitmap backing store.
  let rep = unsafe {
    NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
      NSBitmapImageRep::alloc(),
      std::ptr::null_mut(),
      width,
      height,
      8,
      4,
      true,
      false,
      NSCalibratedRGBColorSpace,
      NSBitmapFormat::AlphaNonpremultiplied,
      bytes_per_row,
      32,
    )
  }?;

  let dst = rep.bitmapData();
  if dst.is_null() {
    return None;
  }
  // SAFETY: `dst` points to AppKit's freshly allocated buffer of exact length `expected_len`.
  unsafe {
    std::ptr::copy_nonoverlapping(straight.as_ptr(), dst, expected_len);
  }

  let ns_image = NSImage::initWithSize(
    NSImage::alloc(),
    NSSize::new(f64::from(pixmap.width), f64::from(pixmap.height)),
  );
  ns_image.addRepresentation(&rep);
  Some(ns_image)
}

#[cfg(target_os = "macos")]
fn apply_macos_dock_icon(pixmap: &RenderedPixmap) {
  use objc2::MainThreadMarker;
  use objc2::rc::autoreleasepool;
  use objc2_app_kit::NSApplication;

  autoreleasepool(|_| {
    let Some(mtm) = MainThreadMarker::new() else {
      return;
    };
    let Some(image) = build_macos_nsimage_from_pixmap(pixmap) else {
      return;
    };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: Running on the macOS main thread with a valid retained `NSImage`.
    unsafe {
      app.setApplicationIconImage(Some(&image));
    }
  });
}

fn parse_launch_config(args: impl Iterator<Item = String>) -> StudioLaunchConfig {
  let mut initial_file: Option<PathBuf> = None;
  let mut initial_sample = BuiltInSample::PptSingle;
  let mut initial_locale: Option<UiLocale> = None;
  let mut font_options = if cfg!(test) {
    StudioFontOptions::default()
  } else {
    StudioFontOptions::from_user_config()
  };

  let mut iter = args;
  while let Some(arg) = iter.next() {
    if arg == "--sample"
      && let Some(sample_id) = iter.next()
      && let Some(sample) = BuiltInSample::from_id(&sample_id)
    {
      initial_sample = sample;
    } else if arg == "--lang"
      && let Some(lang) = iter.next()
    {
      initial_locale = UiLocale::parse(&lang);
    } else if arg == "--font"
      && let Some(family) = iter.next()
    {
      let trimmed = family.trim();
      if !trimmed.is_empty() {
        font_options.default_font_family = Some(trimmed.to_owned());
      }
    } else if arg == "--font-dir"
      && let Some(dir) = iter.next()
    {
      font_options.font_dirs.push(PathBuf::from(dir));
    } else if arg == "--font-file"
      && let Some(file) = iter.next()
    {
      font_options.font_files.push(PathBuf::from(file));
    } else if arg == "--no-system-fonts" {
      font_options.allow_system_fonts = false;
    } else if !arg.starts_with('-') && initial_file.is_none() {
      initial_file = Some(decode_file_arg(&arg));
    }
  }
  StudioLaunchConfig {
    initial_file,
    initial_sample,
    initial_locale,
    font_options,
    ..StudioLaunchConfig::default()
  }
}

fn decode_file_arg(raw: &str) -> PathBuf {
  decode_file_url_str(raw)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_cli_sample_and_file_arguments() {
    let cfg = parse_launch_config(vec!["--sample".to_owned(), "video".to_owned()].into_iter());
    assert_eq!(cfg.initial_sample, BuiltInSample::VideoSequence);
    assert!(cfg.initial_file.is_none());

    let cfg2 = parse_launch_config(
      vec![
        "-psn_0_999".to_owned(),
        "--lang".to_owned(),
        "zh".to_owned(),
        "--font".to_owned(),
        "Monaco".to_owned(),
        "--font-file".to_owned(),
        "/System/Library/Fonts/Monaco.ttf".to_owned(),
        "file:///tmp/my%20card.codecard.yaml".to_owned(),
      ]
      .into_iter(),
    );
    assert_eq!(cfg2.initial_locale, Some(UiLocale::Zh));
    assert_eq!(
      cfg2.initial_file,
      Some(PathBuf::from("/tmp/my card.codecard.yaml"))
    );
    assert_eq!(
      cfg2.font_options.default_font_family.as_deref(),
      Some("Monaco")
    );
    assert_eq!(
      cfg2.font_options.font_files,
      vec![PathBuf::from("/System/Library/Fonts/Monaco.ttf")]
    );
  }

  #[test]
  fn embedded_brand_icon_rasterizes_cleanly() {
    let pix = render_svg_to_pixmap(APP_ICON_SVG, &FontBundle::empty(), 1.0).expect("rasterize");
    assert_eq!((pix.width, pix.height), (256, 256));
    assert!(Icon::from_rgba(pix.to_straight_rgba(), pix.width, pix.height).is_ok());

    let tmp_icon = std::env::temp_dir().join(format!(
      "codecard-studio-icon-test-{}.png",
      std::process::id()
    ));
    export_brand_icon_png(&tmp_icon).expect("export 1024px icon");
    let png = std::fs::read(&tmp_icon).expect("read png");
    let _ = std::fs::remove_file(&tmp_icon);
    assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
  }

  #[cfg(target_os = "macos")]
  #[test]
  fn macos_dock_nsimage_builds_without_imageio() {
    use objc2::rc::autoreleasepool;

    let pix = render_svg_to_pixmap(APP_ICON_SVG, &FontBundle::empty(), 0.25).expect("rasterize");
    autoreleasepool(|_| {
      assert!(build_macos_nsimage_from_pixmap(&pix).is_some());
    });
  }
}
