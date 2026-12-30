//! Multi-step storyboard layout and Pure-Rust code animation engine (`Stage 2`).
//!
//! - [`storyboard`]: Cross-step geometry locking (unified font size, canvas size, gutter
//!   alignment, and top-anchored window frame) powering progressive PNG sequences,
//!   1-step-per-slide PPTX decks, and downstream video animation interpolation.
//! - [`magic_move`]: Pure-Rust two-stage line & token LCS matching, cubic-bezier easing,
//!   token position/color/opacity interpolation, and smooth window frame morphing.

pub mod magic_move;
pub mod storyboard;

pub use magic_move::{
  CompiledStoryboard, EvaluatedLineNumber, EvaluatedMagicMove, EvaluatedToken,
  LineNumberTrajectory, MagicMovePlan, MagicMoveStats, TimelineSample, TokenPose, TokenTrajectory,
  build_magic_move_plan, cubic_bezier, ease_in_out_cubic, ease_magic_move, lerp, lerp_rect,
  render_magic_move_svg,
};
pub use storyboard::{DEFAULT_STEP_DURATION_MS, Storyboard, StoryboardStep, build_storyboard};
