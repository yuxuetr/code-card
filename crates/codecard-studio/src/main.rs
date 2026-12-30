//! Native Desktop Studio binary entrypoint for `codecard-studio`.

use std::path::PathBuf;

use codecard_core::render::export::render_svg_to_pixmap;
use codecard_core::text::FontBundle;
use codecard_studio::{BuiltInSample, StudioApp, StudioLaunchConfig};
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
  let config = parse_launch_config(std::env::args().skip(1));
  let mut window = WindowBuilder::new()
    .with_title("CodeCard Studio")
    .with_inner_size(LogicalSize::new(1440.0, 920.0))
    .with_min_inner_size(LogicalSize::new(960.0, 640.0));

  if let Ok(pixmap) = render_svg_to_pixmap(APP_ICON_SVG, &FontBundle::empty(), 1.0)
    && let Ok(icon) = Icon::from_rgba(pixmap.to_straight_rgba(), pixmap.width, pixmap.height)
  {
    window = window.with_window_icon(Some(icon));
  }

  let desktop_cfg = Config::new().with_window(window);

  dioxus::LaunchBuilder::desktop()
    .with_cfg(desktop_cfg)
    .with_context(config)
    .launch(desktop_root);
}

fn desktop_root() -> Element {
  let config = try_use_context::<StudioLaunchConfig>().unwrap_or_default();
  rsx! {
    StudioApp { config }
  }
}

fn parse_launch_config(args: impl Iterator<Item = String>) -> StudioLaunchConfig {
  let mut initial_file: Option<PathBuf> = None;
  let mut initial_sample = BuiltInSample::PptSingle;
  let mut iter = args;
  while let Some(arg) = iter.next() {
    if arg == "--sample"
      && let Some(sample_id) = iter.next()
      && let Some(sample) = BuiltInSample::from_id(&sample_id)
    {
      initial_sample = sample;
    } else if !arg.starts_with('-') && initial_file.is_none() {
      initial_file = Some(decode_file_arg(&arg));
    }
  }
  StudioLaunchConfig {
    initial_file,
    initial_sample,
    ..StudioLaunchConfig::default()
  }
}

fn decode_file_arg(raw: &str) -> PathBuf {
  if let Some(rest) = raw.strip_prefix("file://") {
    PathBuf::from(rest.replace("%20", " "))
  } else {
    PathBuf::from(raw)
  }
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
        "file:///tmp/my%20card.codecard.yaml".to_owned(),
      ]
      .into_iter(),
    );
    assert_eq!(
      cfg2.initial_file,
      Some(PathBuf::from("/tmp/my card.codecard.yaml"))
    );
  }

  #[test]
  fn embedded_brand_icon_rasterizes_cleanly() {
    let pix = render_svg_to_pixmap(APP_ICON_SVG, &FontBundle::empty(), 1.0).expect("rasterize");
    assert_eq!((pix.width, pix.height), (256, 256));
    assert!(Icon::from_rgba(pix.to_straight_rgba(), pix.width, pix.height).is_ok());
  }
}
