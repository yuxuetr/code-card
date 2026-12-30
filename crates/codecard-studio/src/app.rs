//! Dioxus 0.7 + `dioxus-shadcn` 3-pane Desktop Studio root workbench (`S3.1`).
//!
//! Architectural invariants enforced here:
//! - Pure standard SVG preview (`BrowserClean`, zero `<foreignObject>`) with bundled
//!   SIL OFL 1.1 `@font-face` rules matching `cosmic-text` / `resvg` / `svg2pdf`.
//! - Pure event-driven filesystem watcher (`notify` parent-dir + `Condvar/Waker` async
//!   future, zero polling timers, zero idle CPU wakeups).
//! - Strict `overrides` isolation: disk reloads update `card` while preserving valid
//!   `overrides` and surfacing `ORPHAN_OVERRIDE` warnings.
//! - Floating overlays (`SonnerViewport`) mounted strictly OUTSIDE `ResizablePanelGroup`.

use std::path::PathBuf;
use std::time::Duration;

use codecard_core::diagnostics::DiagnosticSeverity;
use codecard_core::ir::Card;
use dioxus::prelude::*;
use dioxus_shadcn::{
  Badge, BadgeSize, BadgeVariant, Button, ButtonSize, ButtonVariant, LayoutOrientation,
  NativeSelect, NativeSelectOption, NativeSelectSize, ResizableHandle, ResizablePanel,
  ResizablePanelGroup, ResizablePanelState, SonnerClose, SonnerContent, SonnerDescription,
  SonnerIcon, SonnerPlacement, SonnerTitle, SonnerToast, SonnerVariant, SonnerViewport, Switch,
  SwitchSize, Tabs, TabsContent, TabsList, TabsTrigger, Theme, ThemeController,
  resizable_resize_pair,
};

use crate::fonts::bundled_font_face_css;
use crate::highlight;
use crate::state::{BuiltInSample, NoticeLevel, ReloadOutcome, StudioNotice, StudioWorkspace};
use crate::watcher::{FileWatcher, WatchEvent};

const STUDIO_CSS: &str = include_str!("../assets/studio.css");
const STAGE_ID: &str = "codecard-stage-main";

/// Launch parameters for [`StudioApp`], supporting both CLI startup and deterministic
/// `dioxus-ssr` unit/integration tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StudioLaunchConfig {
  pub initial_file: Option<PathBuf>,
  pub initial_source: Option<String>,
  pub initial_sample: BuiltInSample,
  pub initial_left_collapsed: bool,
  pub initial_right_collapsed: bool,
  pub initial_dark_chrome: bool,
}

impl Default for StudioLaunchConfig {
  fn default() -> Self {
    Self {
      initial_file: None,
      initial_source: None,
      initial_sample: BuiltInSample::PptSingle,
      initial_left_collapsed: false,
      initial_right_collapsed: false,
      initial_dark_chrome: true,
    }
  }
}

/// Zero-prop static stylesheet + bundled SIL OFL 1.1 `@font-face` wrapper so Dioxus
/// skips re-diffing multi-MB Base64 font CSS when interactive Studio signals change.
#[component]
fn StaticStudioStyles() -> Element {
  let font_css = bundled_font_face_css();
  rsx! {
    style { dangerous_inner_html: "{STUDIO_CSS}" }
    style { dangerous_inner_html: "{font_css}" }
  }
}

/// Root Desktop Studio Dioxus 0.7 component.
#[component]
pub fn StudioApp(#[props(default)] config: StudioLaunchConfig) -> Element {
  let init_cfg = config.clone();
  let mut workspace = use_signal(move || init_workspace(&init_cfg));

  let mut left_size = use_signal(|| 30.0_f64);
  let mut center_size = use_signal(|| 46.0_f64);
  let mut right_size = use_signal(|| 24.0_f64);
  let mut left_collapsed = use_signal(move || config.initial_left_collapsed);
  let mut right_collapsed = use_signal(move || config.initial_right_collapsed);
  let mut dark_chrome = use_signal(move || config.initial_dark_chrome);
  let mut show_checker = use_signal(|| true);
  let mut right_tab = use_signal(|| "overview".to_owned());
  let mut auto_apply = use_signal(|| true);
  let mut focus_source_line = use_signal(|| Option::<usize>::None);

  let mut editor_draft = use_signal(move || workspace.peek().raw_source.clone());
  let mut last_synced_source = use_signal(move || workspace.peek().raw_source.clone());
  let mut notices = use_signal(Vec::<StudioNotice>::new);
  let mut next_notice_id = use_signal(|| 1_u64);
  let mut watcher_active = use_signal(|| false);

  let mut push_notice = move |title: &str, desc: String, level: NoticeLevel| {
    let id = next_notice_id();
    next_notice_id.set(id.saturating_add(1));
    notices.with_mut(|list| {
      list.push(StudioNotice {
        id,
        title: title.to_owned(),
        description: desc,
        level,
      });
      if list.len() > 4 {
        list.remove(0);
      }
    });
  };

  // Keep editor textarea draft synchronized whenever workspace replaces `raw_source`
  // (e.g., hot-reload, format, auto-fix, undo/redo, or sample switch).
  use_effect(move || {
    let latest = workspace.read().raw_source.clone();
    if latest != *last_synced_source.peek() {
      last_synced_source.set(latest.clone());
      editor_draft.set(latest);
    }
  });

  // Pure event-driven filesystem watcher (0 polling timers, 0.0% idle CPU).
  let mut watcher_task: Signal<Option<dioxus::core::Task>> = use_signal(|| None);
  let active_file = use_memo(move || workspace.read().file_path.clone());
  use_effect(move || {
    if let Some(prev) = watcher_task.write().take() {
      prev.cancel();
    }
    watcher_active.set(false);
    let Some(path) = active_file() else {
      return;
    };
    let Ok(watcher) = FileWatcher::start(&path, Duration::from_millis(120)) else {
      return;
    };
    watcher_active.set(true);
    let task = spawn(async move {
      let watcher = watcher;
      while let Some(ev) = watcher.next_event().await {
        match ev {
          WatchEvent::Changed(_) => match workspace.write().reload_from_disk() {
            ReloadOutcome::Reloaded {
              preserved_overrides,
              orphan_warnings,
            } => {
              let mut msg = "Reloaded updated IR from disk.".to_owned();
              if preserved_overrides {
                msg.push_str(" Preserved active manual overrides.");
              }
              if orphan_warnings > 0 {
                msg.push_str(&format!(" ({orphan_warnings} orphan override warning(s))"));
              }
              push_notice("Hot Reloaded", msg, NoticeLevel::Success);
            }
            ReloadOutcome::Error(err) => {
              push_notice("Reload Parse Error", err, NoticeLevel::Error);
            }
            ReloadOutcome::SkippedSelfWrite | ReloadOutcome::NoFileAttached => {}
          },
          WatchEvent::Removed(p) => {
            push_notice(
              "Watched File Removed",
              format!("{} was removed from disk.", p.display()),
              NoticeLevel::Warning,
            );
          }
          WatchEvent::Error(err) => {
            push_notice("File Watcher Error", err, NoticeLevel::Error);
          }
        }
      }
    });
    watcher_task.set(Some(task));
  });

  let source_highlight = use_memo(move || {
    if left_collapsed() {
      return (String::new(), String::new(), Option::<usize>::None);
    }
    let draft = editor_draft();
    let ws = workspace.read();
    let fmt = ws.format;
    let err_line = ws
      .parse_error_report
      .as_ref()
      .and_then(|r| r.diagnostics.first())
      .and_then(|d| d.line)
      .or_else(|| highlight::extract_error_line(ws.parse_error.as_deref()));
    drop(ws);
    let sel_line = focus_source_line();
    let html = highlight::highlight_ir_html(&draft, fmt, err_line, sel_line);
    let gutter = highlight::gutter_html(&draft, err_line, sel_line);
    (html, gutter, err_line)
  });

  let ws_read = workspace.read();
  let display_name = ws_read.display_name();
  let is_dirty = ws_read.dirty;
  let active_sample = ws_read.active_sample;
  let has_file = ws_read.file_path.is_some();
  let file_path_str = ws_read
    .file_path
    .as_ref()
    .map(|p| p.display().to_string())
    .unwrap_or_else(|| "Unsaved built-in sample".to_owned());
  let card_kind = ws_read.doc.card.kind_str().to_owned();
  let theme_preset = format!("{:?}", ws_read.doc.theme.preset);
  let canvas_preset = format!("{:?}", ws_read.doc.canvas.preset);
  let transparent_card = ws_read.doc.canvas.transparent;
  let overrides_count = ws_read.overrides_count();
  let can_undo = ws_read.history.can_undo();
  let can_redo = ws_read.history.can_redo();
  let parse_error = ws_read.parse_error.clone();
  let preview = ws_read.preview.clone();
  let report = ws_read.effective_report().clone();
  let fixable_count = report.diagnostics.iter().filter(|d| d.fixable).count();
  let step_labels: Vec<(usize, String)> = match &ws_read.doc.card {
    Card::Sequence(seq) => seq
      .steps
      .iter()
      .enumerate()
      .map(|(i, s)| {
        let label = s
          .title
          .as_deref()
          .filter(|t| !t.trim().is_empty())
          .map_or_else(|| s.id.clone(), ToOwned::to_owned);
        (i, format!("{}. {label}", i + 1))
      })
      .collect(),
    _ => Vec::new(),
  };
  drop(ws_read);

  let (eff_left, eff_center, eff_right) = compute_panel_layout(
    left_size(),
    right_size(),
    left_collapsed(),
    right_collapsed(),
  );
  let (highlighted_html, gutter_html, _err_line) = source_highlight();
  let chrome_theme = if dark_chrome() {
    Theme::Dark
  } else {
    Theme::Light
  };
  let window_title = if is_dirty {
    format!("● {display_name} — CodeCard Studio")
  } else {
    format!("{display_name} — CodeCard Studio")
  };

  rsx! {
    document::Title { "{window_title}" }
    StaticStudioStyles {}

    ThemeController {
      theme: chrome_theme,
      storage_key: "codecard-studio-theme".to_owned(),
      on_theme_change: move |_| {},
    }

    div {
      class: "studio-shell",
      "data-studio-root": "true",
      "data-ui-chrome": if dark_chrome() { "dark" } else { "light" },

      header {
        class: "studio-topbar",
        div {
          class: "studio-topbar-left",
          div {
            class: "studio-brand",
            span { class: "studio-brand-badge", "</>" }
            span { "CodeCard Studio" }
          }
          div {
            class: "studio-file-chip",
            "data-testid": "studio-file-chip",
            if is_dirty {
              span { class: "studio-dirty-dot", title: "Unsaved changes" }
            }
            span { "{display_name}" }
          }
          if watcher_active() {
            Badge {
              variant: BadgeVariant::Secondary,
              size: BadgeSize::Sm,
              "Live Watch"
            }
          }
        }

        div {
          class: "studio-topbar-center",
          NativeSelect {
            size: NativeSelectSize::Sm,
            "aria-label": "Select built-in sample",
            on_value_change: move |val: String| {
              if let Some(sample) = BuiltInSample::from_id(&val) {
                match StudioWorkspace::from_sample(sample) {
                  Ok(next) => {
                    workspace.set(next);
                    focus_source_line.set(None);
                    push_notice("Sample Loaded", sample.label().to_owned(), NoticeLevel::Info);
                  }
                  Err(err) => push_notice("Sample Error", err, NoticeLevel::Error),
                }
              }
            },
            if active_sample.is_none() {
              NativeSelectOption {
                value: "__file".to_owned(),
                selected: true,
                disabled: true,
                "{display_name}"
              }
            }
            for sample in BuiltInSample::ALL {
              NativeSelectOption {
                key: "{sample.id()}",
                value: sample.id().to_owned(),
                selected: active_sample == Some(sample),
                "{sample.label()}"
              }
            }
          }

          Button {
            variant: ButtonVariant::Outline,
            size: ButtonSize::Xs,
            onclick: move |_| {
              if let Some(path) = rfd::FileDialog::new()
                .add_filter("CodeCard IR", &["yaml", "yml", "json", "codecard"])
                .pick_file()
              {
                match StudioWorkspace::from_file(&path) {
                  Ok(next) => {
                    workspace.set(next);
                    focus_source_line.set(None);
                    push_notice(
                      "Opened File",
                      format!("Watching {} for external updates.", path.display()),
                      NoticeLevel::Success,
                    );
                  }
                  Err(err) => push_notice("Open Failed", err, NoticeLevel::Error),
                }
              }
            },
            "Open"
          }

          Button {
            variant: ButtonVariant::Outline,
            size: ButtonSize::Xs,
            onclick: move |_| {
              let save_result = if has_file {
                workspace.write().save()
              } else if let Some(path) = rfd::FileDialog::new()
                .set_file_name(&display_name)
                .add_filter("CodeCard YAML", &["yaml", "codecard"])
                .add_filter("CodeCard JSON", &["json"])
                .save_file()
              {
                workspace.write().save_as(path)
              } else {
                return;
              };
              match save_result {
                Ok(path) => push_notice("Saved", path.display().to_string(), NoticeLevel::Success),
                Err(err) => push_notice("Save Failed", err, NoticeLevel::Error),
              }
            },
            "Save"
          }

          Button {
            variant: ButtonVariant::Ghost,
            size: ButtonSize::Xs,
            disabled: !can_undo,
            onclick: move |_| {
              match workspace.write().undo() {
                Ok(Some(label)) => push_notice("Undo", label, NoticeLevel::Info),
                Ok(None) => {}
                Err(err) => push_notice("Undo Failed", err, NoticeLevel::Error),
              }
            },
            "Undo"
          }

          Button {
            variant: ButtonVariant::Ghost,
            size: ButtonSize::Xs,
            disabled: !can_redo,
            onclick: move |_| {
              match workspace.write().redo() {
                Ok(Some(label)) => push_notice("Redo", label, NoticeLevel::Info),
                Ok(None) => {}
                Err(err) => push_notice("Redo Failed", err, NoticeLevel::Error),
              }
            },
            "Redo"
          }
        }

        div {
          class: "studio-topbar-right",
          Button {
            variant: ButtonVariant::Ghost,
            size: ButtonSize::Xs,
            onclick: move |_| left_collapsed.set(!left_collapsed()),
            if left_collapsed() { "Show IR" } else { "Hide IR" }
          }
          Button {
            variant: ButtonVariant::Ghost,
            size: ButtonSize::Xs,
            onclick: move |_| right_collapsed.set(!right_collapsed()),
            if right_collapsed() { "Show Panel" } else { "Hide Panel" }
          }
          Button {
            variant: ButtonVariant::Outline,
            size: ButtonSize::Xs,
            onclick: move |_| dark_chrome.set(!dark_chrome()),
            if dark_chrome() { "Light UI" } else { "Dark UI" }
          }
        }
      }

      main {
        class: "studio-body",
        ResizablePanelGroup {
          orientation: LayoutOrientation::Horizontal,
          "data-studio-workbench": "true",

          ResizablePanel {
            size: eff_left,
            min_size: if left_collapsed() { 0.0 } else { 18.0 },
            max_size: 48.0,
            collapsed: left_collapsed(),
            "data-testid": "studio-left-panel",
            if !left_collapsed() {
              div {
                class: "studio-pane",
                div {
                  class: "studio-editor-toolbar",
                  div {
                    class: "flex items-center gap-2",
                    span { class: "studio-pane-title", "IR Source" }
                    Switch {
                      checked: auto_apply(),
                      size: SwitchSize::Sm,
                      on_checked_change: move |checked: bool| auto_apply.set(checked),
                    }
                    span { class: "text-xs text-muted-foreground", "Live" }
                  }
                  div {
                    class: "flex items-center gap-1",
                    if !auto_apply() {
                      Button {
                        variant: ButtonVariant::Primary,
                        size: ButtonSize::Xs,
                        onclick: move |_| {
                          let draft = editor_draft();
                          if let Err(err) = workspace.write().apply_raw_source(draft, "Apply IR") {
                            push_notice("IR Parse Error", err, NoticeLevel::Error);
                          }
                        },
                        "Apply"
                      }
                    }
                    Button {
                      variant: ButtonVariant::Outline,
                      size: ButtonSize::Xs,
                      onclick: move |_| {
                        match workspace.write().format_source() {
                          Ok(()) => push_notice("Formatted", "Canonical IR formatted.".to_owned(), NoticeLevel::Info),
                          Err(err) => push_notice("Format Failed", err, NoticeLevel::Error),
                        }
                      },
                      "Format"
                    }
                  }
                }

                div {
                  class: "studio-editor-wrap",
                  "data-testid": "studio-ir-editor",
                  pre {
                    class: "studio-editor-gutter",
                    "aria-hidden": "true",
                    dangerous_inner_html: "{gutter_html}",
                  }
                  div {
                    class: "studio-editor-surface",
                    pre {
                      class: "studio-editor-pre",
                      "aria-hidden": "true",
                      code { dangerous_inner_html: "{highlighted_html}" }
                    }
                    textarea {
                      class: "studio-editor-textarea",
                      spellcheck: "false",
                      autocomplete: "off",
                      autocapitalize: "off",
                      value: "{editor_draft}",
                      oninput: move |ev: FormEvent| {
                        let next = ev.value();
                        editor_draft.set(next.clone());
                        if auto_apply() {
                          last_synced_source.set(next.clone());
                          let _ = workspace.write().apply_raw_source(next, "Edit IR");
                        }
                      },
                    }
                  }
                }

                if let Some(ref err) = parse_error {
                  div {
                    class: "studio-error-banner",
                    "data-testid": "studio-parse-error",
                    "{err}"
                  }
                }
              }
            }
          }

          if !left_collapsed() {
            ResizableHandle {
              orientation: LayoutOrientation::Horizontal,
              value: left_size(),
              min: 18.0,
              max: 48.0,
              step: 2.0,
              on_resize: move |delta| {
                let left_state = ResizablePanelState::new(left_size(), 18.0, 48.0);
                let center_max = if right_collapsed() { 82.0 } else { 66.0 };
                let center_state = ResizablePanelState::new(eff_center, 28.0, center_max);
                let (next_left, next_center) =
                  resizable_resize_pair(left_state, center_state, delta);
                left_size.set(next_left.size);
                center_size.set(next_center.size);
              },
            }
          }

          ResizablePanel {
            size: eff_center,
            min_size: 28.0,
            max_size: 100.0,
            "data-testid": "studio-center-panel",
            div {
              class: "studio-stage-shell",
              div {
                class: if show_checker() && transparent_card { "studio-stage is-checker" } else { "studio-stage" },
                "data-studio-stage": "{STAGE_ID}",
                div {
                  class: "studio-transform",
                  "data-studio-transform": "true",
                  div {
                    class: "studio-svg-frame",
                    "data-testid": "studio-svg-preview",
                    dangerous_inner_html: "{preview.svg}",
                  }
                }
              }

              div {
                class: "studio-stage-hud",
                div {
                  class: "flex items-center gap-2",
                  span { "{preview.width as u32}×{preview.height as u32}px" }
                  span { "·" }
                  span { "{preview.effective_font_size:.1}px font" }
                  span { "·" }
                  span { "{preview.visible_lines} lines" }
                  if preview.step_count > 1 {
                    span { "·" }
                    span { "Step {preview.step_index + 1}/{preview.step_count}" }
                  }
                }

                div {
                  class: "flex items-center gap-1.5",
                  for (idx, label) in &step_labels {
                    {
                      let step_i = *idx;
                      let is_active = preview.step_index == step_i;
                      rsx! {
                        Button {
                          key: "step-{step_i}",
                          variant: if is_active { ButtonVariant::Primary } else { ButtonVariant::Outline },
                          size: ButtonSize::Xs,
                          onclick: move |_| {
                            if let Err(err) = workspace.write().select_step(step_i) {
                              push_notice("Step Error", err, NoticeLevel::Error);
                            }
                          },
                          "{label}"
                        }
                      }
                    }
                  }
                  if transparent_card {
                    Button {
                      variant: ButtonVariant::Ghost,
                      size: ButtonSize::Xs,
                      onclick: move |_| show_checker.set(!show_checker()),
                      if show_checker() { "Checker: On" } else { "Checker: Off" }
                    }
                  }
                }
              }
            }
          }

          if !right_collapsed() {
            ResizableHandle {
              orientation: LayoutOrientation::Horizontal,
              value: eff_center,
              min: 28.0,
              max: if left_collapsed() { 84.0 } else { 66.0 },
              step: 2.0,
              on_resize: move |delta| {
                let center_max = if left_collapsed() { 84.0 } else { 66.0 };
                let center_state = ResizablePanelState::new(eff_center, 28.0, center_max);
                let right_state = ResizablePanelState::new(right_size(), 16.0, 42.0);
                let (next_center, next_right) =
                  resizable_resize_pair(center_state, right_state, delta);
                center_size.set(next_center.size);
                right_size.set(next_right.size);
              },
            }
          }

          ResizablePanel {
            size: eff_right,
            min_size: if right_collapsed() { 0.0 } else { 16.0 },
            max_size: 42.0,
            collapsed: right_collapsed(),
            "data-testid": "studio-right-panel",
            if !right_collapsed() {
              div {
                class: "studio-pane",
                Tabs {
                  value: Some(right_tab()),
                  on_value_change: move |next: String| right_tab.set(next),
                  div {
                    class: "studio-pane-header",
                    TabsList {
                      TabsTrigger { value: "overview".to_owned(), "Overview" }
                      TabsTrigger {
                        value: "lint".to_owned(),
                        "Lint ({report.error_count}/{report.warning_count})"
                      }
                    }
                  }

                  TabsContent {
                    value: "overview".to_owned(),
                    div {
                      class: "studio-pane-scroll",
                      div {
                        class: "studio-section",
                        div { class: "studio-section-title", "Card Spec" }
                        div { class: "studio-kv", span { class: "studio-kv-key", "Kind" } span { class: "studio-kv-val", "{card_kind}" } }
                        div { class: "studio-kv", span { class: "studio-kv-key", "Theme" } span { class: "studio-kv-val", "{theme_preset}" } }
                        div { class: "studio-kv", span { class: "studio-kv-key", "Canvas" } span { class: "studio-kv-val", "{canvas_preset}" } }
                        div { class: "studio-kv", span { class: "studio-kv-key", "Transparent" } span { class: "studio-kv-val", "{transparent_card}" } }
                      }

                      div {
                        class: "studio-section",
                        div { class: "studio-section-title", "Overrides Isolation" }
                        div {
                          class: "studio-kv",
                          span { class: "studio-kv-key", "Active Overrides" }
                          span { class: "studio-kv-val", "{overrides_count}" }
                        }
                        p {
                          class: "text-xs text-muted-foreground",
                          style: "margin: 0; line-height: 1.45;",
                          "Studio visual tweaks stay isolated inside `overrides` so AI Agent edits to `card` hot-reload cleanly."
                        }
                        if overrides_count > 0 {
                          Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Xs,
                            onclick: move |_| {
                              match workspace.write().reset_overrides() {
                                Ok(()) => push_notice("Overrides Cleared", "Restored automatic card layout.".to_owned(), NoticeLevel::Info),
                                Err(err) => push_notice("Reset Failed", err, NoticeLevel::Error),
                              }
                            },
                            "Reset Overrides"
                          }
                        }
                      }
                    }
                  }

                  TabsContent {
                    value: "lint".to_owned(),
                    div {
                      class: "studio-pane-scroll",
                      div {
                        class: "flex items-center justify-between gap-2",
                        Badge {
                          variant: if report.error_count > 0 { BadgeVariant::Destructive } else { BadgeVariant::Secondary },
                          size: BadgeSize::Sm,
                          if report.error_count == 0 && report.warning_count == 0 {
                            "All 13 Gates Passed"
                          } else {
                            "{report.error_count} err · {report.warning_count} warn"
                          }
                        }
                        if fixable_count > 0 {
                          Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Xs,
                            onclick: move |_| {
                              match workspace.write().run_safe_fixes() {
                                Ok(res) => push_notice(
                                  "Auto-Fixed",
                                  format!("Applied {} lossless fix(es).", res.actions.len()),
                                  NoticeLevel::Success,
                                ),
                                Err(err) => push_notice("Fix Failed", err, NoticeLevel::Error),
                              }
                            },
                            "Auto-Fix ({fixable_count})"
                          }
                        }
                      }

                      if report.diagnostics.is_empty() {
                        div {
                          class: "studio-section",
                          span { class: "text-xs text-muted-foreground", "Zero readability, glyph, contrast, or collision issues detected." }
                        }
                      } else {
                        for (idx, diag) in report.diagnostics.iter().enumerate() {
                          {
                            let d_line = diag.line;
                            let is_err = diag.severity == DiagnosticSeverity::Error;
                            let code_str = format!("{:?}", diag.code);
                            let msg = diag.message.clone();
                            let suggestion = diag.suggestion.clone();
                            let loc = diag
                              .path
                              .clone()
                              .or_else(|| d_line.map(|l| format!("line {l}")))
                              .unwrap_or_else(|| "document".to_owned());
                            rsx! {
                              button {
                                key: "diag-{idx}",
                                r#type: "button",
                                class: "studio-diag-card",
                                onclick: move |_| {
                                  if let Some(line_no) = d_line {
                                    focus_source_line.set(Some(line_no));
                                    if left_collapsed() {
                                      left_collapsed.set(false);
                                    }
                                  }
                                },
                                div {
                                  class: "studio-diag-head",
                                  span {
                                    style: if is_err { "color: var(--destructive);" } else { "color: var(--warning);" },
                                    "{code_str}"
                                  }
                                  span { class: "text-muted-foreground", "{loc}" }
                                }
                                div { class: "studio-diag-msg", "{msg}" }
                                if let Some(ref hint) = suggestion {
                                  div { class: "studio-diag-hint", "{hint}" }
                                }
                              }
                            }
                          }
                        }
                      }
                    }
                  }
                }
              }
            }
          }
        }
      }

      footer {
        class: "studio-statusbar",
        div {
          class: "studio-status-group",
          span { "{file_path_str}" }
          span { "overrides: {overrides_count}" }
        }
        div {
          class: "studio-status-group",
          span { "errors: {report.error_count}  warnings: {report.warning_count}" }
          span { if watcher_active() { "watcher: event-driven" } else { "watcher: idle" } }
        }
      }
    }

    // Floating overlays strictly mounted OUTSIDE ResizablePanelGroup (`overflow-hidden`).
    SonnerViewport {
      placement: SonnerPlacement::BottomRight,
      "data-studio-overlays": "true",
      for notice in notices() {
        {
          let nid = notice.id;
          let variant = notice_to_sonner(notice.level);
          rsx! {
            SonnerToast {
              key: "{nid}",
              variant,
              open: true,
              duration_ms: 4000,
              on_dismiss: move |_| {
                notices.with_mut(|list| list.retain(|n| n.id != nid));
              },
              SonnerIcon { variant }
              SonnerContent {
                SonnerTitle { "{notice.title}" }
                SonnerDescription { variant, "{notice.description}" }
              }
              SonnerClose {
                on_dismiss: move |_| {
                  notices.with_mut(|list| list.retain(|n| n.id != nid));
                },
                "×"
              }
            }
          }
        }
      }
    }
  }
}

fn init_workspace(config: &StudioLaunchConfig) -> StudioWorkspace {
  if let Some(ref path) = config.initial_file
    && let Ok(ws) = StudioWorkspace::from_file(path)
  {
    return ws;
  }
  if let Some(ref raw) = config.initial_source
    && let Ok(ws) = StudioWorkspace::from_raw_source(raw.clone(), None)
  {
    return ws;
  }
  match StudioWorkspace::from_sample(config.initial_sample) {
    Ok(ws) => ws,
    Err(_) => match StudioWorkspace::from_sample(BuiltInSample::PptSingle) {
      Ok(ws) => ws,
      Err(err) => unreachable!("built-in golden PPT sample failed to parse: {err}"),
    },
  }
}

fn compute_panel_layout(
  left_size: f64,
  right_size: f64,
  left_collapsed: bool,
  right_collapsed: bool,
) -> (f64, f64, f64) {
  let eff_left = if left_collapsed {
    0.0
  } else {
    left_size.clamp(18.0, 48.0)
  };
  let eff_right = if right_collapsed {
    0.0
  } else {
    right_size.clamp(16.0, 42.0)
  };
  let eff_center = (100.0 - eff_left - eff_right).clamp(24.0, 100.0);
  (eff_left, eff_center, eff_right)
}

const fn notice_to_sonner(level: NoticeLevel) -> SonnerVariant {
  match level {
    NoticeLevel::Info => SonnerVariant::Info,
    NoticeLevel::Success => SonnerVariant::Success,
    NoticeLevel::Warning => SonnerVariant::Warning,
    NoticeLevel::Error => SonnerVariant::Error,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn studio_stylesheet_forbids_backdrop_filter_blur() {
    assert!(
      !STUDIO_CSS.contains("backdrop-filter"),
      "Studio CSS must never use backdrop-filter (idle GPU/CPU overhead invariant)"
    );
  }

  #[test]
  fn studio_app_renders_all_three_panes_and_pure_svg_via_dioxus_ssr() {
    for sample in BuiltInSample::ALL {
      let cfg = StudioLaunchConfig {
        initial_sample: sample,
        ..StudioLaunchConfig::default()
      };
      let mut dom = VirtualDom::new_with_props(StudioApp, StudioAppProps { config: cfg });
      dom.rebuild_in_place();
      let html = dioxus_ssr::render(&dom);

      assert!(html.contains(r#"data-studio-root="true""#));
      assert!(html.contains(r#"data-testid="studio-left-panel""#));
      assert!(html.contains(r#"data-testid="studio-center-panel""#));
      assert!(html.contains(r#"data-testid="studio-right-panel""#));
      assert!(html.contains(r#"data-testid="studio-ir-editor""#));
      assert!(html.contains(r#"data-testid="studio-svg-preview""#));
      assert!(html.contains(r#"data-studio-overlays="true""#));
      assert!(html.contains("<svg "));
      assert!(!html.contains("foreignObject"));
      assert!(html.contains("JetBrains Mono"));
    }
  }
}
