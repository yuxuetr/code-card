//! Pure-Rust document delivery exporters:
//! - [`pptx`]: 16:9 PPTX slide deck generation and existing `.pptx` placeholder injection.
//! - [`pdf`]: Existing PDF page inspection and lossless pure-vector Form XObject overlay.

#[cfg(feature = "export-pdf")]
pub mod pdf;
#[cfg(feature = "export-pptx")]
pub mod pptx;
