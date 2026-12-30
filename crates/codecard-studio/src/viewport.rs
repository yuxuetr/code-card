//! Pure viewport camera math and typed JS↔Rust IPC protocol for `assets/viewport.js`.
//!
//! All pan, wheel-zoom, and callout-drag preview frames run inside `viewport.js`
//! using `setPointerCapture` + `requestAnimationFrame` + CSS `transform: matrix(...)`
//! with **zero per-frame Rust IPC**.

use serde::{Deserialize, Serialize};

pub const MIN_ZOOM: f64 = 0.15;
pub const MAX_ZOOM: f64 = 4.0;
pub const FREE_DRAG_GRID_STEP: f64 = 1.0;

pub const STAGE_FIT_INSET_TOP: f64 = 24.0;
pub const STAGE_FIT_INSET_RIGHT: f64 = 24.0;
pub const STAGE_FIT_INSET_BOTTOM: f64 = 72.0;
pub const STAGE_FIT_INSET_LEFT: f64 = 24.0;

const VIEWPORT_JS_MODULE: &str = include_str!("../assets/viewport.js");

/// 2D affine viewport camera (`screen = svg * zoom + pan`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewportCamera {
  pub zoom: f64,
  pub pan_x: f64,
  pub pan_y: f64,
}

impl Default for ViewportCamera {
  fn default() -> Self {
    Self {
      zoom: 1.0,
      pan_x: 24.0,
      pan_y: 24.0,
    }
  }
}

impl ViewportCamera {
  /// Constructs a clamped, finite viewport camera.
  #[must_use]
  pub fn new(zoom: f64, pan_x: f64, pan_y: f64) -> Self {
    Self { zoom, pan_x, pan_y }.clamped()
  }

  /// Ensures zoom stays within `[MIN_ZOOM, MAX_ZOOM]` and replaces non-finite coordinates.
  #[must_use]
  pub fn clamped(self) -> Self {
    let zoom = if self.zoom.is_finite() {
      self.zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
      1.0
    };
    let pan_x = if self.pan_x.is_finite() {
      self.pan_x
    } else {
      0.0
    };
    let pan_y = if self.pan_y.is_finite() {
      self.pan_y
    } else {
      0.0
    };
    Self { zoom, pan_x, pan_y }
  }

  /// Formats the CSS `transform` matrix string (`matrix(z, 0, 0, z, tx, ty)`).
  #[must_use]
  pub fn to_css_matrix(self) -> String {
    let c = self.clamped();
    format!(
      "matrix({:.4}, 0, 0, {:.4}, {:.2}, {:.2})",
      c.zoom, c.zoom, c.pan_x, c.pan_y
    )
  }

  /// Returns integer zoom percentage (`15`..=`400`).
  #[must_use]
  pub fn zoom_percent(self) -> u32 {
    (self.clamped().zoom * 100.0).round() as u32
  }

  /// Converts stage-local screen coordinates to SVG coordinates.
  #[must_use]
  pub fn screen_to_svg(self, screen_x: f64, screen_y: f64) -> (f64, f64) {
    let c = self.clamped();
    ((screen_x - c.pan_x) / c.zoom, (screen_y - c.pan_y) / c.zoom)
  }

  /// Zooms by `factor` while keeping `(cursor_x, cursor_y)` stationary.
  #[must_use]
  pub fn zoom_around(self, cursor_x: f64, cursor_y: f64, factor: f64) -> Self {
    let cur = self.clamped();
    if !factor.is_finite() || factor <= 0.0 {
      return cur;
    }
    let (svg_x, svg_y) = cur.screen_to_svg(cursor_x, cursor_y);
    let next_zoom = (cur.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    Self {
      zoom: next_zoom,
      pan_x: cursor_x - svg_x * next_zoom,
      pan_y: cursor_y - svg_y * next_zoom,
    }
  }

  /// Centers `(canvas_w, canvas_h)` inside `(viewport_w, viewport_h)` at an explicit `zoom`
  /// while leaving breathing room above the floating bottom viewport toolbar.
  #[must_use]
  pub fn center_at_zoom(
    canvas_w: f64,
    canvas_h: f64,
    viewport_w: f64,
    viewport_h: f64,
    zoom: f64,
  ) -> Self {
    let clamped_zoom = if zoom.is_finite() {
      zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
      1.0
    };
    if canvas_w <= 0.0 || canvas_h <= 0.0 || viewport_w <= 0.0 || viewport_h <= 0.0 {
      return Self::new(clamped_zoom, 24.0, 24.0);
    }
    let avail_w = (viewport_w - STAGE_FIT_INSET_LEFT - STAGE_FIT_INSET_RIGHT).max(64.0);
    let avail_h = (viewport_h - STAGE_FIT_INSET_TOP - STAGE_FIT_INSET_BOTTOM).max(64.0);
    let pan_x = STAGE_FIT_INSET_LEFT + (avail_w - canvas_w * clamped_zoom) * 0.5;
    let pan_y = STAGE_FIT_INSET_TOP + (avail_h - canvas_h * clamped_zoom) * 0.5;
    Self::new(clamped_zoom, pan_x, pan_y)
  }

  /// Centers and fits `(canvas_w, canvas_h)` inside `(viewport_w, viewport_h)` while
  /// leaving breathing room above the floating bottom viewport toolbar.
  #[must_use]
  pub fn fit_stage(canvas_w: f64, canvas_h: f64, viewport_w: f64, viewport_h: f64) -> Self {
    if canvas_w <= 0.0 || canvas_h <= 0.0 || viewport_w <= 0.0 || viewport_h <= 0.0 {
      return Self::default();
    }
    let avail_w = (viewport_w - STAGE_FIT_INSET_LEFT - STAGE_FIT_INSET_RIGHT).max(64.0);
    let avail_h = (viewport_h - STAGE_FIT_INSET_TOP - STAGE_FIT_INSET_BOTTOM).max(64.0);
    let zoom = (avail_w / canvas_w)
      .min(avail_h / canvas_h)
      .clamp(MIN_ZOOM, 1.25);
    Self::center_at_zoom(canvas_w, canvas_h, viewport_w, viewport_h, zoom)
  }
}

/// Callout target category carried across viewport IPC and context menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CalloutEntityKind {
  Annotation,
  FocusLabel,
}

/// Downlink command sent from Rust to `viewport.js`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ViewportCommand {
  Init {
    stage_id: String,
    camera: ViewportCamera,
    grid_step: f64,
  },
  SetCamera {
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
  },
  SelectCallout {
    entity_kind: CalloutEntityKind,
    entity_id: String,
  },
  ClearSelection,
  Destroy,
}

/// Discrete uplink event sent from `viewport.js` to Rust on interaction commit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ViewportEvent {
  StageResize {
    width: f64,
    height: f64,
  },
  CameraCommit {
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
  },
  SelectCallout {
    entity_kind: CalloutEntityKind,
    entity_id: String,
  },
  ClearSelection,
  CalloutMove {
    entity_kind: CalloutEntityKind,
    entity_id: String,
    dx: f64,
    dy: f64,
  },
  ContextMenu {
    client_x: f64,
    client_y: f64,
    entity_kind: Option<CalloutEntityKind>,
    entity_id: Option<String>,
  },
}

/// Builds the self-contained script passed to `dioxus::document::eval` so `viewport.js`
/// attaches cleanly to the WebView stage with zero runtime `eval()` calls.
#[must_use]
pub fn viewport_eval_script() -> String {
  let body = VIEWPORT_JS_MODULE.replace(
    "export async function run(dioxus)",
    "async function run(dioxus)",
  );
  format!("{body}\nreturn run(dioxus);\n")
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn camera_zoom_around_keeps_anchor_svg_point_stationary() {
    let cam = ViewportCamera::new(1.0, 40.0, 20.0);
    let before = cam.screen_to_svg(240.0, 120.0);
    let zoomed = cam.zoom_around(240.0, 120.0, 1.5);
    let after = zoomed.screen_to_svg(240.0, 120.0);
    assert!((before.0 - after.0).abs() < 1e-6);
    assert!((before.1 - after.1).abs() < 1e-6);
    assert_eq!(zoomed.zoom_percent(), 150);
  }

  #[test]
  fn fit_stage_centers_canvas_within_safe_bounds() {
    let cam = ViewportCamera::fit_stage(1280.0, 720.0, 800.0, 600.0);
    assert!(cam.zoom >= MIN_ZOOM && cam.zoom <= 1.25);
    assert!(cam.pan_x >= STAGE_FIT_INSET_LEFT - 0.1);
    assert!(cam.pan_y >= STAGE_FIT_INSET_TOP - 0.1);
  }

  #[test]
  fn center_at_zoom_centers_canvas_horizontally_and_vertically() {
    let cam = ViewportCamera::center_at_zoom(1280.0, 720.0, 800.0, 600.0, 1.0);
    assert_eq!(cam.zoom_percent(), 100);
    let avail_w = 800.0 - STAGE_FIT_INSET_LEFT - STAGE_FIT_INSET_RIGHT;
    let avail_h = 600.0 - STAGE_FIT_INSET_TOP - STAGE_FIT_INSET_BOTTOM;
    let expected_x = STAGE_FIT_INSET_LEFT + (avail_w - 1280.0) * 0.5;
    let expected_y = STAGE_FIT_INSET_TOP + (avail_h - 720.0) * 0.5;
    assert!((cam.pan_x - expected_x).abs() < 1e-6);
    assert!((cam.pan_y - expected_y).abs() < 1e-6);
  }

  #[test]
  fn viewport_script_is_csp_safe_and_roundtrips_ipc_events() {
    let script = viewport_eval_script();
    assert!(script.contains("setPointerCapture"));
    assert!(script.contains("requestAnimationFrame"));
    assert!(!script.contains("eval("));
    assert!(!script.contains("new Function"));

    let raw = r#"{"type":"callout_move","entity_kind":"annotation","entity_id":"snapshot_copy","dx":16,"dy":-8}"#;
    let ev: ViewportEvent = serde_json::from_str(raw).expect("parse callout_move");
    assert_eq!(
      ev,
      ViewportEvent::CalloutMove {
        entity_kind: CalloutEntityKind::Annotation,
        entity_id: "snapshot_copy".to_owned(),
        dx: 16.0,
        dy: -8.0,
      }
    );
  }
}
