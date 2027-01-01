//! Pure-Rust document delivery exporters:
//! - [`html_player`]: Zero-CDN single-file offline interactive HTML algorithm player (WASM-safe).
//! - [`pptx`]: 16:9 PPTX slide deck generation and existing `.pptx` placeholder injection.
//! - [`pdf`]: Existing PDF page inspection and lossless pure-vector Form XObject overlay.

pub mod html_player;
#[cfg(feature = "export-pdf")]
pub mod pdf;
#[cfg(feature = "export-pptx")]
pub mod pptx;
