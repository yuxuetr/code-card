//! Dioxus 0.7 + `dioxus-shadcn` Desktop Studio library for `codecard`.
//!
//! Shares the exact same `codecard-core` IR, layout, syntax highlighting, linting,
//! and pure-SVG rendering engine as `codecard-cli`, keeping manual tweaks isolated
//! in the `overrides` layer and running filesystem hot-reload purely event-driven.

pub mod app;
pub mod clipboard;
pub mod export;
pub mod fonts;
pub mod highlight;
pub mod i18n;
pub mod state;
pub mod viewport;
pub mod visual_editor;
pub mod watcher;

pub use app::{StudioApp, StudioLaunchConfig};
pub use export::StudioExportFormat;
pub use i18n::UiLocale;
pub use state::{
  BuiltInSample, HistoryStack, NewCardKind, NoticeLevel, PathOpenKind, ReloadOutcome,
  StudioFontOptions, StudioWorkspace,
};
pub use viewport::{CalloutEntityKind, ViewportCamera, ViewportCommand, ViewportEvent};
pub use watcher::{OpenFileQueue, decode_file_url_str};
