//! Multi-step storyboard layout and Pure-Rust code animation engine (`Stage 2`).
//!
//! - [`storyboard`]: Cross-step geometry locking (unified font size, canvas size, gutter
//!   alignment, and top-anchored window frame) powering progressive PNG sequences,
//!   1-step-per-slide PPTX decks, and downstream video animation interpolation.

pub mod storyboard;

pub use storyboard::{DEFAULT_STEP_DURATION_MS, Storyboard, StoryboardStep, build_storyboard};
