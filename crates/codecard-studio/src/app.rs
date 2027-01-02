//! Dioxus 0.7 + `dioxus-shadcn` 3-pane Desktop Studio root workbench (`S3.1` + `S3.2`).
//!
//! Architectural invariants enforced here:
//! - Pure standard SVG preview (`BrowserClean`, zero `<foreignObject>`) with bundled
//!   SIL OFL 1.1 `@font-face` rules matching `cosmic-text` / `resvg` / `svg2pdf`.
//! - Thin WebView JS 60fps viewport & callout-drag controller (`assets/viewport.js`)
//!   running pan, wheel-zoom, and callout dragging via `setPointerCapture` + `rAF`
//!   with **zero per-frame Rust IPC**.
//! - Pure event-driven filesystem watcher (`notify` parent-dir + `Condvar/Waker` async
//!   future, zero polling timers, zero idle CPU wakeups).
//! - Strict `overrides` isolation: manual callout drags & viewport saves only mutate
//!   `overrides`; disk hot-reloads preserve valid `overrides`.
//! - All floating overlays (Context Menu, `SonnerViewport`) are mounted strictly
//!   **outside** `ResizablePanelGroup` (`overflow-hidden`) and CSS Transform containers.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use codecard_core::animate::format_timestamp_ms;
use codecard_core::config::{
  DEFAULT_EDITOR_FONT_SIZE, MAX_EDITOR_FONT_SIZE, MIN_EDITOR_FONT_SIZE, UserConfig,
  clamp_editor_font_size,
};
use codecard_core::diagnostics::{DiagnosticSeverity, explain_diagnostic_code};
use codecard_core::ir::{
  AnnotationPlacement, Backdrop, CanvasPreset, Card, ChromeStyle, ShadowStyle, WrapMode,
};
use codecard_core::text::discover_system_monospace_fonts;
use codecard_core::theme::{ThemeCategory, builtin_backdrops, builtin_themes};
use dioxus::document::Eval;
use dioxus::html::HasFileData;
use dioxus::prelude::*;
use dioxus_shadcn::{
  Badge, BadgeSize, BadgeVariant, Button, ButtonSize, ButtonVariant, LayoutOrientation,
  NativeSelect, NativeSelectOption, NativeSelectSize, ResizableHandle, ResizablePanel,
  ResizablePanelGroup, ResizablePanelState, SonnerClose, SonnerContent, SonnerDescription,
  SonnerIcon, SonnerPlacement, SonnerTitle, SonnerToast, SonnerVariant, SonnerViewport, Switch,
  SwitchSize, Tabs, TabsContent, TabsList, TabsTrigger, Theme, ThemeController, Toolbar,
  ToolbarButton, ToolbarGroup, ToolbarSeparator, resizable_resize_pair,
};

use crate::clipboard;
use crate::export::{
  ExportSnapshot, StudioExportFormat, export_snapshot_in_background, ffmpeg_available,
};
use crate::fonts::bundled_font_face_css;
use crate::highlight;
use crate::i18n::UiLocale;
use crate::state::{
  BuiltInSample, NewCardKind, NoticeLevel, PathOpenKind, ReloadOutcome, StudioFontOptions,
  StudioNotice, StudioWorkspace,
};
use crate::viewport::{
  CalloutEntityKind, FREE_DRAG_GRID_STEP, MAX_ZOOM, MIN_ZOOM, ViewportCamera, ViewportCommand,
  ViewportEvent, viewport_eval_script,
};
use crate::visual_editor::VisualCardEditor;
use crate::watcher::{FileWatcher, OpenFileQueue, WatchEvent};

const STUDIO_CSS: &str = include_str!("../assets/studio.css");
const STAGE_ID: &str = "codecard-stage-main";
const DEFAULT_STAGE_W: f64 = 840.0;
const DEFAULT_STAGE_H: f64 = 640.0;

/// Selected callout entity (annotation or focus label) for micro-adjustments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedCallout {
  pub kind: CalloutEntityKind,
  pub id: String,
}

/// Floating context menu anchored at viewport coordinates outside Transform containers.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasContextMenuState {
  pub client_x: f64,
  pub client_y: f64,
  pub target: Option<SelectedCallout>,
}

/// Non-blocking action deferred when switching away from a buffer with unsaved edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingDiscardAction {
  NewCard(NewCardKind),
  LoadSample(BuiltInSample),
  OpenDialog,
  ImportDialog,
  OpenPath(PathBuf),
}

impl PendingDiscardAction {
  fn describe(&self, loc: UiLocale) -> String {
    match (loc, self) {
      (UiLocale::En, Self::NewCard(kind)) => format!("create '{}'", loc.new_card_label(*kind)),
      (UiLocale::En, Self::LoadSample(sample)) => format!("load '{}'", loc.sample_label(*sample)),
      (UiLocale::En, Self::OpenDialog) => "open another file".to_owned(),
      (UiLocale::En, Self::ImportDialog) => "import a source file".to_owned(),
      (UiLocale::En, Self::OpenPath(path)) => format!("open '{}'", short_path_label(path)),
      (UiLocale::Zh, Self::NewCard(kind)) => format!("新建「{}」", loc.new_card_label(*kind)),
      (UiLocale::Zh, Self::LoadSample(sample)) => format!("加载「{}」", loc.sample_label(*sample)),
      (UiLocale::Zh, Self::OpenDialog) => "打开其他文件".to_owned(),
      (UiLocale::Zh, Self::ImportDialog) => "导入源码文件".to_owned(),
      (UiLocale::Zh, Self::OpenPath(path)) => format!("打开「{}」", short_path_label(path)),
    }
  }
}

fn short_path_label(path: &Path) -> String {
  path
    .file_name()
    .and_then(|n| n.to_str())
    .map_or_else(|| path.display().to_string(), ToOwned::to_owned)
}

/// Launch parameters for [`StudioApp`], supporting both CLI startup and deterministic
/// `dioxus-ssr` unit/integration tests.
#[derive(Debug, Clone, PartialEq)]
pub struct StudioLaunchConfig {
  pub initial_file: Option<PathBuf>,
  pub initial_source: Option<String>,
  pub initial_sample: BuiltInSample,
  pub initial_left_collapsed: bool,
  pub initial_right_collapsed: bool,
  pub initial_left_mode: Option<String>,
  pub initial_dark_chrome: bool,
  pub initial_locale: Option<UiLocale>,
  pub initial_editor_font_family: Option<String>,
  pub initial_editor_font_size: Option<u16>,
  pub initial_settings_open: bool,
  pub initial_git_import_open: bool,
  pub initial_selected_callout: Option<SelectedCallout>,
  pub initial_context_menu: Option<CanvasContextMenuState>,
  pub initial_notices: Vec<StudioNotice>,
  pub initial_recent_files: Vec<PathBuf>,
  pub initial_pending_discard: Option<PendingDiscardAction>,
  pub font_options: StudioFontOptions,
  pub open_queue: OpenFileQueue,
}

impl Default for StudioLaunchConfig {
  fn default() -> Self {
    Self {
      initial_file: None,
      initial_source: None,
      initial_sample: BuiltInSample::PptSingle,
      initial_left_collapsed: false,
      initial_right_collapsed: false,
      initial_left_mode: None,
      initial_dark_chrome: true,
      initial_locale: None,
      initial_editor_font_family: None,
      initial_editor_font_size: None,
      initial_settings_open: false,
      initial_git_import_open: false,
      initial_selected_callout: None,
      initial_context_menu: None,
      initial_notices: Vec::new(),
      initial_recent_files: Vec::new(),
      initial_pending_discard: None,
      font_options: StudioFontOptions::default(),
      open_queue: OpenFileQueue::default(),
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
  let mut left_mode = use_signal(move || {
    config
      .initial_left_mode
      .clone()
      .unwrap_or_else(|| "visual".to_owned())
  });
  let mut dark_chrome = use_signal(move || config.initial_dark_chrome);
  let mut locale = use_signal(move || UiLocale::resolve_initial(config.initial_locale));
  let mut settings_open = use_signal(move || config.initial_settings_open);
  let mut git_import_open = use_signal(move || config.initial_git_import_open);
  let mut git_import_path = use_signal(move || {
    workspace
      .peek()
      .file_path
      .as_ref()
      .and_then(|p| p.parent())
      .map(|p| p.display().to_string())
      .or_else(|| {
        std::env::current_dir()
          .ok()
          .map(|p| p.display().to_string())
      })
      .unwrap_or_default()
  });
  let mut git_import_range = use_signal(|| "HEAD~1..HEAD".to_owned());
  let mut git_import_multi_file = use_signal(|| true);
  let mut git_import_max_steps = use_signal(|| 6usize);
  let init_editor_font = config.initial_editor_font_family.clone();
  let mut editor_font_family: Signal<Option<String>> = use_signal(move || {
    if let Some(ref explicit) = init_editor_font {
      let trimmed = explicit.trim();
      if !trimmed.is_empty() {
        return Some(trimmed.to_owned());
      }
    }
    if cfg!(test) {
      return None;
    }
    workspace.peek().font_options().editor_font_family.clone()
  });
  let init_editor_size = config.initial_editor_font_size;
  let mut editor_font_size: Signal<u16> = use_signal(move || {
    if let Some(sz) = init_editor_size {
      return clamp_editor_font_size(sz);
    }
    if cfg!(test) {
      return DEFAULT_EDITOR_FONT_SIZE;
    }
    UserConfig::load_default()
      .map(|cfg| cfg.effective_editor_font_size())
      .unwrap_or(DEFAULT_EDITOR_FONT_SIZE)
  });
  let mut show_checker = use_signal(|| true);
  let mut right_tab = use_signal(|| "design".to_owned());
  let mut auto_apply = use_signal(|| true);
  let mut focus_source_line = use_signal(|| Option::<usize>::None);
  let has_ffmpeg = use_hook(ffmpeg_available);
  let allow_sys_fonts = config.font_options.allow_system_fonts;
  let system_mono_fonts = use_hook(move || {
    if cfg!(test) || !allow_sys_fonts {
      Vec::new()
    } else {
      discover_system_monospace_fonts()
        .into_iter()
        .map(|f| f.family)
        .collect::<Vec<_>>()
    }
  });

  let mut stage_size = use_signal(|| (DEFAULT_STAGE_W, DEFAULT_STAGE_H));
  let mut has_initial_fit = use_signal(|| false);
  let mut camera = use_signal(move || {
    let ws = workspace.peek();
    if let Some(ref vp) = ws.doc.overrides.viewport {
      ViewportCamera::new(f64::from(vp.zoom), f64::from(vp.pan_x), f64::from(vp.pan_y))
    } else {
      ViewportCamera::fit_stage(
        f64::from(ws.preview.width),
        f64::from(ws.preview.height),
        DEFAULT_STAGE_W,
        DEFAULT_STAGE_H,
      )
    }
  });
  let mut viewport_channel: Signal<Option<Eval>> = use_signal(|| None);
  let mut selected_callout = use_signal(move || config.initial_selected_callout.clone());
  let mut context_menu = use_signal(move || config.initial_context_menu.clone());

  let mut editor_draft = use_signal(move || workspace.peek().raw_source.clone());
  let mut last_synced_source = use_signal(move || workspace.peek().raw_source.clone());
  let initial_notices = config.initial_notices.clone();
  let mut notices = use_signal(move || initial_notices.clone());
  let mut next_notice_id = use_signal(|| 100_u64);
  let mut watcher_active = use_signal(|| false);
  let mut is_playing = use_signal(|| false);
  let mut loop_playback = use_signal(|| true);
  let mut is_file_drag_over = use_signal(|| false);
  let mut last_opened_path: Signal<Option<(PathBuf, Instant)>> = use_signal(|| None);
  let mut exporting_format: Signal<Option<StudioExportFormat>> = use_signal(|| None);
  let initial_pending = config.initial_pending_discard.clone();
  let mut pending_discard: Signal<Option<PendingDiscardAction>> =
    use_signal(move || initial_pending.clone());
  let initial_recents = config.initial_recent_files.clone();
  let mut recent_files: Signal<Vec<PathBuf>> = use_signal(move || {
    if !initial_recents.is_empty() || cfg!(test) {
      initial_recents.clone()
    } else {
      UserConfig::load_default()
        .map(|cfg| cfg.recent_files)
        .unwrap_or_default()
    }
  });
  let open_queue = config.open_queue.clone();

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

  let mut remember_recent_file = move |path: &Path| {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    recent_files.with_mut(|list| {
      list.retain(|existing| existing != &canonical);
      list.insert(0, canonical.clone());
      list.truncate(8);
    });
    if !cfg!(test) {
      let mut cfg = UserConfig::load_default().unwrap_or_default();
      cfg.record_recent_file(canonical, 8);
      let _ = cfg.save_default();
    }
  };

  let mut update_editor_font_family = move |next: Option<String>| {
    let cleaned = next.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    workspace.write().set_editor_font_family(cleaned.clone());
    editor_font_family.set(cleaned.clone());
    if !cfg!(test) {
      let mut cfg = UserConfig::load_default().unwrap_or_default();
      cfg.editor_font_family = cleaned;
      let _ = cfg.save_default();
    }
  };

  let mut update_editor_font_size = move |next: u16| {
    let clamped = clamp_editor_font_size(next);
    editor_font_size.set(clamped);
    if !cfg!(test) {
      let mut cfg = UserConfig::load_default().unwrap_or_default();
      cfg.editor_font_size = Some(clamped);
      let _ = cfg.save_default();
    }
  };

  let mut reset_editor_typography = move || {
    workspace.write().set_editor_font_family(None);
    editor_font_family.set(None);
    editor_font_size.set(DEFAULT_EDITOR_FONT_SIZE);
    if !cfg!(test) {
      let mut cfg = UserConfig::load_default().unwrap_or_default();
      cfg.editor_font_family = None;
      cfg.editor_font_size = None;
      let _ = cfg.save_default();
    }
  };

  let mut start_async_export = move |fmt: StudioExportFormat, target: PathBuf| {
    let l = *locale.peek();
    if exporting_format.peek().is_some() {
      push_notice(
        l.t("Export In Progress", "正在导出中"),
        l.t(
          "Wait for the current background export to finish.",
          "请等待当前后台导出任务完成。",
        )
        .to_owned(),
        NoticeLevel::Warning,
      );
      return;
    }
    let snapshot = {
      let ws = workspace.read();
      ExportSnapshot::from_workspace(&ws)
    };
    if let Some(ref err) = snapshot.parse_error {
      push_notice(
        l.t("Export Failed", "导出失败"),
        format!(
          "{}: {err}",
          l.t(
            "fix IR syntax error before exporting",
            "请先修复 IR 语法错误"
          )
        ),
        NoticeLevel::Error,
      );
      return;
    }
    exporting_format.set(Some(fmt));
    let rx = export_snapshot_in_background(snapshot, fmt, target);
    spawn(async move {
      let outcome = match rx.await {
        Ok(res) => res,
        Err(_) => Err("background export worker exited unexpectedly".to_owned()),
      };
      exporting_format.set(None);
      let l = *locale.peek();
      match outcome {
        Ok(msg) => push_notice(l.t("Exported", "导出成功"), msg, NoticeLevel::Success),
        Err(err) => push_notice(l.t("Export Failed", "导出失败"), err, NoticeLevel::Error),
      }
    });
  };

  let mut save_current_document = move || -> bool {
    let l = *locale.peek();
    let (attached, default_name) = {
      let ws = workspace.read();
      (ws.file_path.is_some(), ws.display_name())
    };
    let save_result = if attached {
      workspace.write().save()
    } else if let Some(path) = rfd::FileDialog::new()
      .set_file_name(&default_name)
      .add_filter("CodeCard YAML", &["yaml", "codecard"])
      .add_filter("CodeCard JSON", &["json"])
      .save_file()
    {
      workspace.write().save_as(path)
    } else {
      return false;
    };
    match save_result {
      Ok(path) => {
        remember_recent_file(&path);
        push_notice(
          l.t("Saved", "已保存"),
          path.display().to_string(),
          NoticeLevel::Success,
        );
        true
      }
      Err(err) => {
        push_notice(l.t("Save Failed", "保存失败"), err, NoticeLevel::Error);
        false
      }
    }
  };

  let mut sync_camera_to_js = move |next_cam: ViewportCamera| {
    let clamped = next_cam.clamped();
    camera.set(clamped);
    if let Some(eval) = viewport_channel.peek().as_ref() {
      let _ = eval.send(ViewportCommand::SetCamera {
        zoom: clamped.zoom,
        pan_x: clamped.pan_x,
        pan_y: clamped.pan_y,
      });
    }
  };

  let mut fit_stage_camera = move || {
    let (cw, ch) = {
      let ws = workspace.read();
      (f64::from(ws.preview.width), f64::from(ws.preview.height))
    };
    let (vw, vh) = stage_size();
    sync_camera_to_js(ViewportCamera::fit_stage(cw, ch, vw, vh));
  };

  let mut center_100_camera = move || {
    let (cw, ch) = {
      let ws = workspace.read();
      (f64::from(ws.preview.width), f64::from(ws.preview.height))
    };
    let (vw, vh) = stage_size();
    sync_camera_to_js(ViewportCamera::center_at_zoom(cw, ch, vw, vh, 1.0));
  };

  let mut load_external_path = move |path: &Path| {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some((prev_path, prev_at)) = last_opened_path.peek().as_ref()
      && prev_path == &canonical
      && prev_at.elapsed() < Duration::from_millis(400)
    {
      return;
    }
    last_opened_path.set(Some((canonical, Instant::now())));

    let l = *locale.peek();
    let font_opts = workspace.read().font_options().clone();
    match StudioWorkspace::open_or_import_path_with_fonts(path, font_opts) {
      Ok((next, open_kind)) => {
        is_playing.set(false);
        workspace.set(next);
        focus_source_line.set(None);
        selected_callout.set(None);
        context_menu.set(None);
        fit_stage_camera();
        match open_kind {
          PathOpenKind::IrFile => {
            remember_recent_file(path);
            push_notice(
              l.t("Opened File", "已打开文件"),
              if l == UiLocale::Zh {
                format!("正在实时监听 {} 的外部更新。", path.display())
              } else {
                format!("Watching {} for external updates.", path.display())
              },
              NoticeLevel::Success,
            );
          }
          PathOpenKind::ImportedSource {
            language,
            total_lines,
            shown_lines,
            truncated,
          } => {
            let detail = match (l, truncated) {
              (UiLocale::Zh, true) => format!(
                "已导入 {}（{language}，第 1–{shown_lines} / {total_lines} 行）。请使用「另存为」保存为 .codecard.yaml。",
                path.display()
              ),
              (UiLocale::Zh, false) => format!(
                "已导入 {}（{language}，共 {shown_lines} 行）。请使用「另存为」保存为 .codecard.yaml。",
                path.display()
              ),
              (UiLocale::En, true) => format!(
                "Imported {} ({language}, lines 1–{shown_lines} of {total_lines}). Use Save As to write .codecard.yaml.",
                path.display()
              ),
              (UiLocale::En, false) => format!(
                "Imported {} ({language}, {shown_lines} lines). Use Save As to write .codecard.yaml.",
                path.display()
              ),
            };
            push_notice(
              l.t("Imported Source", "已导入源码"),
              detail,
              NoticeLevel::Success,
            );
          }
          PathOpenKind::ImportedTrace {
            original_steps,
            emitted_steps,
            semantic_anchors,
          } => {
            let detail = match l {
              UiLocale::Zh => format!(
                "已从 {} 编译执行轨迹（{original_steps} 步 -> {emitted_steps} 步，{semantic_anchors} 处语义锚点）。请使用「另存为」保存为 .codecard.yaml。",
                path.display()
              ),
              UiLocale::En => format!(
                "Compiled trace {} ({original_steps} -> {emitted_steps} steps, {semantic_anchors} semantic anchors). Use Save As to write .codecard.yaml.",
                path.display()
              ),
            };
            push_notice(
              l.t("Imported Trace", "已导入算法轨迹"),
              detail,
              NoticeLevel::Success,
            );
          }
        }
      }
      Err(err) => push_notice(l.t("Open Failed", "打开失败"), err, NoticeLevel::Error),
    }
  };

  let mut execute_switch_action = move |action: PendingDiscardAction| {
    let l = *locale.peek();
    pending_discard.set(None);
    match action {
      PendingDiscardAction::NewCard(kind) => {
        let font_opts = workspace.read().font_options().clone();
        match StudioWorkspace::new_card_with_fonts(kind, font_opts) {
          Ok(next) => {
            is_playing.set(false);
            workspace.set(next);
            focus_source_line.set(None);
            selected_callout.set(None);
            context_menu.set(None);
            fit_stage_camera();
            push_notice(
              l.t("New Card", "已新建卡片"),
              l.new_card_label(kind).to_owned(),
              NoticeLevel::Info,
            );
          }
          Err(err) => push_notice(l.t("New Card Error", "新建失败"), err, NoticeLevel::Error),
        }
      }
      PendingDiscardAction::LoadSample(sample) => {
        let font_opts = workspace.read().font_options().clone();
        match StudioWorkspace::from_sample_with_fonts(sample, font_opts) {
          Ok(next) => {
            is_playing.set(false);
            workspace.set(next);
            focus_source_line.set(None);
            selected_callout.set(None);
            context_menu.set(None);
            fit_stage_camera();
            push_notice(
              l.t("Sample Loaded", "已切换样例"),
              l.sample_label(sample).to_owned(),
              NoticeLevel::Info,
            );
          }
          Err(err) => push_notice(l.t("Sample Error", "样例加载失败"), err, NoticeLevel::Error),
        }
      }
      PendingDiscardAction::OpenDialog => {
        if let Some(path) = rfd::FileDialog::new()
          .add_filter("CodeCard IR", &["yaml", "yml", "json", "codecard"])
          .pick_file()
        {
          load_external_path(&path);
        }
      }
      PendingDiscardAction::ImportDialog => {
        if let Some(path) = rfd::FileDialog::new().pick_file() {
          let font_opts = workspace.read().font_options().clone();
          let is_trace = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"));
          let res = if is_trace {
            StudioWorkspace::import_trace_file_with_fonts(&path, font_opts)
          } else {
            StudioWorkspace::import_source_file_with_fonts(&path, font_opts)
          };
          match res {
            Ok((next, open_kind)) => {
              is_playing.set(false);
              workspace.set(next);
              focus_source_line.set(None);
              selected_callout.set(None);
              context_menu.set(None);
              fit_stage_camera();
              match open_kind {
                PathOpenKind::ImportedSource {
                  language,
                  shown_lines,
                  total_lines,
                  truncated,
                } => {
                  let msg = match (l, truncated) {
                    (UiLocale::Zh, true) => format!(
                      "已导入 {}（{language}，第 1–{shown_lines} / {total_lines} 行）。",
                      path.display()
                    ),
                    (UiLocale::Zh, false) => {
                      format!(
                        "已导入 {}（{language}，共 {shown_lines} 行）。",
                        path.display()
                      )
                    }
                    (UiLocale::En, true) => format!(
                      "Imported {} ({language}, lines 1–{shown_lines} of {total_lines}).",
                      path.display()
                    ),
                    (UiLocale::En, false) => {
                      format!(
                        "Imported {} ({language}, {shown_lines} lines).",
                        path.display()
                      )
                    }
                  };
                  push_notice(
                    l.t("Imported Source", "已导入源码"),
                    msg,
                    NoticeLevel::Success,
                  );
                }
                PathOpenKind::ImportedTrace {
                  original_steps,
                  emitted_steps,
                  semantic_anchors,
                } => {
                  let msg = match l {
                    UiLocale::Zh => format!(
                      "已编译 {}（{original_steps} 步 -> {emitted_steps} 步，{semantic_anchors} 处语义锚点）。",
                      path.display()
                    ),
                    UiLocale::En => format!(
                      "Compiled trace {} ({original_steps} -> {emitted_steps} steps, {semantic_anchors} semantic anchors).",
                      path.display()
                    ),
                  };
                  push_notice(
                    l.t("Imported Trace", "已导入算法轨迹"),
                    msg,
                    NoticeLevel::Success,
                  );
                }
                PathOpenKind::IrFile => {}
              }
            }
            Err(err) => push_notice(l.t("Import Failed", "导入失败"), err, NoticeLevel::Error),
          }
        }
      }
      PendingDiscardAction::OpenPath(path) => {
        load_external_path(&path);
      }
    }
  };

  let mut request_switch_action = move |action: PendingDiscardAction| {
    if workspace.read().dirty {
      pending_discard.set(Some(action));
    } else {
      execute_switch_action(action);
    }
  };

  // Pure event-driven consumer for macOS Finder double-clicks (`Event::Opened`) and native drops.
  use_effect(move || {
    if cfg!(test) {
      return;
    }
    let queue = open_queue.clone();
    spawn(async move {
      loop {
        let path = queue.next_path().await;
        load_external_path(&path);
      }
    });
  });

  // Real-time `sequence` playback task: spawned ONLY while `is_playing() == true` and
  // cancelled immediately on pause/completion so idle CPU stays strictly `0.0%`.
  let mut playback_task: Signal<Option<dioxus::core::Task>> = use_signal(|| None);
  use_effect(move || {
    if let Some(prev) = playback_task.write().take() {
      prev.cancel();
    }
    if cfg!(test) || !is_playing() {
      return;
    }
    let task = spawn(async move {
      let mut last_tick = Instant::now();
      loop {
        tokio::time::sleep(Duration::from_millis(33)).await;
        let elapsed_ms = last_tick.elapsed().as_millis().clamp(1, 250) as u64;
        last_tick = Instant::now();
        let mut ws = workspace.write();
        let total = ws.total_duration_ms();
        if total == 0 || ws.preview.step_count <= 1 {
          drop(ws);
          is_playing.set(false);
          break;
        }
        let next = ws.preview_time_ms.saturating_add(elapsed_ms);
        if next >= total {
          if *loop_playback.peek() {
            let _ = ws.scrub_time_ms(next % total);
          } else {
            let _ = ws.scrub_time_ms(total);
            drop(ws);
            is_playing.set(false);
            break;
          }
        } else {
          let _ = ws.scrub_time_ms(next);
        }
      }
    });
    playback_task.set(Some(task));
  });

  // Mount the thin 60fps JS viewport controller once on client startup (zero per-frame IPC).
  use_effect(move || {
    if cfg!(test) {
      return;
    }
    let script = viewport_eval_script();
    let mut eval = dioxus::document::eval(&script);
    let init_cmd = ViewportCommand::Init {
      stage_id: STAGE_ID.to_owned(),
      camera: *camera.peek(),
      grid_step: FREE_DRAG_GRID_STEP,
    };
    let _ = eval.send(init_cmd);
    viewport_channel.set(Some(eval));

    spawn(async move {
      while let Ok(ev) = eval.recv::<ViewportEvent>().await {
        match ev {
          ViewportEvent::StageResize { width, height } => {
            stage_size.set((width, height));
            if !*has_initial_fit.peek() {
              has_initial_fit.set(true);
              let has_saved_vp = workspace.read().doc.overrides.viewport.is_some();
              if !has_saved_vp {
                let (cw, ch) = {
                  let ws = workspace.read();
                  (f64::from(ws.preview.width), f64::from(ws.preview.height))
                };
                sync_camera_to_js(ViewportCamera::fit_stage(cw, ch, width, height));
              }
            }
          }
          ViewportEvent::CameraCommit { zoom, pan_x, pan_y } => {
            camera.set(ViewportCamera::new(zoom, pan_x, pan_y));
          }
          ViewportEvent::SelectCallout {
            entity_kind,
            entity_id,
          } => {
            context_menu.set(None);
            selected_callout.set(Some(SelectedCallout {
              kind: entity_kind,
              id: entity_id,
            }));
          }
          ViewportEvent::ClearSelection => {
            context_menu.set(None);
            selected_callout.set(None);
          }
          ViewportEvent::CalloutMove {
            entity_kind,
            entity_id,
            dx,
            dy,
          } => {
            context_menu.set(None);
            selected_callout.set(Some(SelectedCallout {
              kind: entity_kind,
              id: entity_id.clone(),
            }));
            let res = match entity_kind {
              CalloutEntityKind::Annotation => workspace
                .write()
                .nudge_annotation_override(&entity_id, dx as f32, dy as f32),
              CalloutEntityKind::FocusLabel => workspace
                .write()
                .nudge_focus_label_override(&entity_id, dx as f32, dy as f32),
            };
            match res {
              Ok(()) => push_notice(
                "Callout Updated",
                format!("Saved offset ({dx:+.0}, {dy:+.0}) to overrides for '{entity_id}'."),
                NoticeLevel::Info,
              ),
              Err(err) => push_notice("Override Error", err, NoticeLevel::Error),
            }
          }
          ViewportEvent::ContextMenu {
            client_x,
            client_y,
            entity_kind,
            entity_id,
          } => {
            let target = match (entity_kind, entity_id) {
              (Some(kind), Some(id)) => {
                let sel = SelectedCallout { kind, id };
                selected_callout.set(Some(sel.clone()));
                Some(sel)
              }
              _ => None,
            };
            context_menu.set(Some(CanvasContextMenuState {
              client_x,
              client_y,
              target,
            }));
          }
        }
      }
    });
  });

  // Keep editor textarea draft synchronized whenever workspace replaces `raw_source`.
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

  let loc = locale();
  let ws_read = workspace.read();
  let display_name = ws_read.display_name();
  let is_dirty = ws_read.dirty;
  let active_sample = ws_read.active_sample;
  let file_path_str = ws_read
    .file_path
    .as_ref()
    .map(|p| p.display().to_string())
    .unwrap_or_else(|| {
      loc
        .t("Unsaved built-in sample", "未保存的内置样例")
        .to_owned()
    });
  let card_kind = ws_read.doc.card.kind_str().to_owned();
  let doc_slug = ws_read.doc.meta.slug.clone();
  let theme_preset_enum = ws_read.doc.theme.preset;
  let user_default_theme = ws_read.user_default_theme;
  let active_backdrop = ws_read.doc.canvas.backdrop.clone();
  let is_custom_backdrop = matches!(active_backdrop, Some(Backdrop::Linear(_)));
  let (grad_angle, grad_start, grad_end, grad_mid, grad_radius) =
    ws_read.active_linear_backdrop_params();
  let chrome_style_enum = ws_read.doc.theme.chrome;
  let shadow_style_enum = ws_read.doc.theme.shadow;
  let line_numbers_on = ws_read.doc.theme.line_numbers;
  let ligatures_on = ws_read.doc.theme.ligatures;
  let doc_font_family = ws_read.doc.theme.font_family.clone().unwrap_or_default();
  let active_code_font = ws_read.active_code_font_family();
  let user_default_card_font = ws_read
    .font_options()
    .default_font_family
    .clone()
    .unwrap_or_default();
  let default_font_label = {
    let raw = ws_read.default_code_font_label();
    if loc == UiLocale::Zh {
      raw.replacen("Default (", "默认 (", 1)
    } else {
      raw
    }
  };
  let available_code_fonts = ws_read.available_code_fonts(&system_mono_fonts);
  let custom_font_css = ws_read.custom_font_face_css().to_owned();
  let cur_editor_font_override = editor_font_family();
  let effective_editor_font = cur_editor_font_override
    .as_deref()
    .filter(|s| !s.trim().is_empty())
    .unwrap_or(active_code_font.as_str())
    .to_owned();
  let cur_editor_font_size = editor_font_size();
  let editor_typography_vars =
    build_editor_typography_vars(&effective_editor_font, cur_editor_font_size);
  let editor_typography_css =
    build_editor_typography_css(&effective_editor_font, cur_editor_font_size);
  let canvas_preset_enum = ws_read.doc.canvas.preset;
  let canvas_padding = ws_read.doc.canvas.padding;
  let canvas_font_size = ws_read.doc.canvas.font_size;
  let wrap_mode_enum = ws_read.doc.canvas.wrap;
  let transparent_card = ws_read.doc.canvas.transparent;
  let min_font_floor = ws_read.doc.canvas.effective_min_font_size();
  let overrides_count = ws_read.overrides_count();
  let can_undo = ws_read.history.can_undo();
  let can_redo = ws_read.history.can_redo();
  let undo_label = ws_read.history.undo_label().map(ToOwned::to_owned);
  let redo_label = ws_read.history.redo_label().map(ToOwned::to_owned);
  let parse_error = ws_read.parse_error.clone();
  let preview = ws_read.preview.clone();
  let preview_time_ms = ws_read.preview_time_ms;
  let total_duration_ms = ws_read.total_duration_ms();
  let narration_count = ws_read.narration_step_count();
  let is_sequence_card = matches!(ws_read.doc.card, Card::Sequence(_));
  let report = ws_read.effective_report().clone();
  let diag_lines: Vec<Option<usize>> = report
    .diagnostics
    .iter()
    .map(|d| ws_read.locate_diagnostic_line(d))
    .collect();
  let fixable_count = report.diagnostics.iter().filter(|d| d.fixable).count();
  let step_entries: Vec<(usize, String, u64)> = match (&ws_read.doc.card, &ws_read.storyboard) {
    (Card::Sequence(seq), Some(sb)) => seq
      .steps
      .iter()
      .enumerate()
      .map(|(i, s)| {
        let label = s
          .title
          .as_deref()
          .filter(|t| !t.trim().is_empty())
          .map_or_else(|| s.id.clone(), ToOwned::to_owned);
        let start_ms = sb.steps.get(i).map_or(0, |st| st.start_ms);
        (i, format!("{}. {label}", i + 1), start_ms)
      })
      .collect(),
    _ => Vec::new(),
  };
  let selected_callout_offset = selected_callout()
    .as_ref()
    .map(|sel| ws_read.callout_override_offset(sel.kind, &sel.id));
  drop(ws_read);

  let (eff_left, eff_center, eff_right) = compute_panel_layout(
    left_size(),
    right_size(),
    left_collapsed(),
    right_collapsed(),
  );
  let (highlighted_html, gutter_html, _err_line) = source_highlight();
  let cur_cam = camera();
  let cam_matrix = cur_cam.to_css_matrix();
  let zoom_pct = cur_cam.zoom_percent();
  let chrome_theme = if dark_chrome() {
    Theme::Dark
  } else {
    Theme::Light
  };
  let window_title = if is_dirty {
    format!("● {display_name} — CodeCard")
  } else {
    format!("{display_name} — CodeCard")
  };
  let cur_selected = selected_callout();
  let cur_ctx_menu = context_menu();

  rsx! {
    document::Title { "{window_title}" }
    StaticStudioStyles {}
    if !custom_font_css.is_empty() {
      style { dangerous_inner_html: "{custom_font_css}" }
    }
    style { dangerous_inner_html: "{editor_typography_css}" }

    ThemeController {
      theme: chrome_theme,
      storage_key: "codecard-studio-theme".to_owned(),
      on_theme_change: move |_| {},
    }

    div {
      class: "studio-shell",
      style: "{editor_typography_vars}",
      tabindex: "0",
      "data-studio-root": "true",
      "data-ui-chrome": if dark_chrome() { "dark" } else { "light" },
      ondragover: move |ev: DragEvent| {
        ev.prevent_default();
        if !*is_file_drag_over.peek() {
          is_file_drag_over.set(true);
        }
      },
      ondragleave: move |_| {
        is_file_drag_over.set(false);
      },
      ondrop: move |ev: DragEvent| {
        ev.prevent_default();
        is_file_drag_over.set(false);
        if let Some(file) = ev.files().into_iter().next() {
          let path = file.path();
          if !path.as_os_str().is_empty() {
            load_external_path(&path);
          }
        }
      },
      onkeydown: move |ev: KeyboardEvent| {
        let mods = ev.modifiers();
        let primary = mods.meta() || mods.ctrl();
        match ev.key() {
          Key::Escape => {
            context_menu.set(None);
            settings_open.set(false);
            git_import_open.set(false);
          }
          Key::Character(ref ch) if primary && ch == "," => {
            ev.prevent_default();
            context_menu.set(None);
            settings_open.set(!settings_open());
          }
          Key::Character(ref ch) if primary && ch.eq_ignore_ascii_case("z") && mods.shift() => {
            ev.prevent_default();
            if let Ok(Some(lbl)) = workspace.write().redo() {
              push_notice("Redo", lbl, NoticeLevel::Info);
            }
          }
          Key::Character(ref ch) if primary && ch.eq_ignore_ascii_case("z") => {
            ev.prevent_default();
            if let Ok(Some(lbl)) = workspace.write().undo() {
              push_notice("Undo", lbl, NoticeLevel::Info);
            }
          }
          Key::Character(ref ch) if primary && ch.eq_ignore_ascii_case("y") => {
            ev.prevent_default();
            if let Ok(Some(lbl)) = workspace.write().redo() {
              push_notice("Redo", lbl, NoticeLevel::Info);
            }
          }
          Key::Character(ref ch) if primary && ch.eq_ignore_ascii_case("o") => {
            ev.prevent_default();
            request_switch_action(PendingDiscardAction::OpenDialog);
          }
          Key::Character(ref ch) if primary && ch.eq_ignore_ascii_case("e") => {
            ev.prevent_default();
            let slug = workspace.read().doc.meta.slug.clone();
            if let Some(target) = rfd::FileDialog::new()
              .set_file_name(StudioExportFormat::Png2x.default_filename(&slug))
              .add_filter(
                StudioExportFormat::Png2x.label(),
                &[StudioExportFormat::Png2x.extension()],
              )
              .save_file()
            {
              start_async_export(StudioExportFormat::Png2x, target);
            }
          }
          Key::Character(ref ch) if primary && ch.eq_ignore_ascii_case("s") && mods.shift() => {
            ev.prevent_default();
            let default_name = workspace.read().display_name();
            if let Some(path) = rfd::FileDialog::new()
              .set_file_name(&default_name)
              .add_filter("CodeCard YAML", &["yaml", "codecard"])
              .add_filter("CodeCard JSON", &["json"])
              .save_file()
            {
              match workspace.write().save_as(path) {
                Ok(saved) => {
                  remember_recent_file(&saved);
                  push_notice("Saved As", saved.display().to_string(), NoticeLevel::Success)
                }
                Err(err) => push_notice("Save Failed", err, NoticeLevel::Error),
              }
            }
          }
          Key::Character(ref ch) if primary && ch.eq_ignore_ascii_case("s") => {
            ev.prevent_default();
            let _ = save_current_document();
          }
          Key::Character(ref ch) if primary && (ch == "+" || ch == "=") => {
            ev.prevent_default();
            let (vw, vh) = stage_size();
            sync_camera_to_js(camera().zoom_around(vw * 0.5, vh * 0.5, 1.2));
          }
          Key::Character(ref ch) if primary && ch == "-" => {
            ev.prevent_default();
            let (vw, vh) = stage_size();
            sync_camera_to_js(camera().zoom_around(vw * 0.5, vh * 0.5, 1.0 / 1.2));
          }
          Key::Character(ref ch) if primary && ch == "0" => {
            ev.prevent_default();
            fit_stage_camera();
          }
          Key::Character(ref ch) if primary && ch == "1" => {
            ev.prevent_default();
            center_100_camera();
          }
          _ => {}
        }
      },

      header {
        class: "studio-topbar",
        div {
          class: "studio-topbar-left",
          div {
            class: "studio-brand",
            span { class: "studio-brand-badge", "</>" }
            span { "CodeCard" }
          }
          div {
            class: "studio-file-chip",
            "data-testid": "studio-file-chip",
            title: "{file_path_str}",
            if is_dirty {
              span {
                class: "studio-dirty-dot",
                title: loc.t("Unsaved changes", "有未保存的更改"),
              }
            }
            span { class: "studio-file-name", "{display_name}" }
          }
          if watcher_active() {
            Badge {
              variant: BadgeVariant::Secondary,
              size: BadgeSize::Sm,
              {loc.t("Live", "热监听")}
            }
          }
        }

        div {
          class: "studio-topbar-center",
          div {
            class: "studio-topbar-select-new",
            NativeSelect {
              size: NativeSelectSize::Sm,
              "data-testid": "studio-new-card-select",
              "aria-label": loc.t("Create a new blank card", "新建空白卡片"),
              on_value_change: move |val: String| {
                if let Some(kind) = NewCardKind::from_id(&val) {
                  request_switch_action(PendingDiscardAction::NewCard(kind));
                }
              },
              NativeSelectOption {
                value: "__new".to_owned(),
                selected: true,
                disabled: true,
                {loc.t("+ New", "+ 新建")}
              }
              for kind in NewCardKind::ALL {
                NativeSelectOption {
                  key: "{kind.id()}",
                  value: kind.id().to_owned(),
                  "{loc.new_card_label(kind)}"
                }
              }
            }
          }

          div {
            class: "studio-topbar-select-sample",
            NativeSelect {
              size: NativeSelectSize::Sm,
              "aria-label": loc.t("Select built-in sample", "选择内置样例"),
              on_value_change: move |val: String| {
                if let Some(sample) = BuiltInSample::from_id(&val) {
                  request_switch_action(PendingDiscardAction::LoadSample(sample));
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
                  "{loc.sample_label(sample)}"
                }
              }
            }
          }

          Button {
            variant: ButtonVariant::Outline,
            size: ButtonSize::Xs,
            title: loc.t(
              "Open .codecard.yaml / .json IR file (Cmd/Ctrl O)",
              "打开 .codecard.yaml / .json 文件 (⌘O / Ctrl+O)",
            ),
            onclick: move |_| {
              request_switch_action(PendingDiscardAction::OpenDialog);
            },
            {loc.t("Open", "打开")}
          }

          if !recent_files().is_empty() {
            div {
              class: "studio-topbar-select-recent",
              NativeSelect {
                size: NativeSelectSize::Sm,
                "data-testid": "studio-recent-select",
                "aria-label": loc.t("Open recent CodeCard file", "打开最近文件"),
                on_value_change: move |val: String| {
                  if !val.is_empty() && val != "__recent" {
                    request_switch_action(PendingDiscardAction::OpenPath(PathBuf::from(val)));
                  }
                },
                NativeSelectOption {
                  value: "__recent".to_owned(),
                  selected: true,
                  disabled: true,
                  {loc.t("Recent", "最近")}
                }
                for path in recent_files() {
                  {
                    let full = path.display().to_string();
                    let label = short_path_label(&path);
                    rsx! {
                      NativeSelectOption {
                        key: "recent-{full}",
                        value: full,
                        "{label}"
                      }
                    }
                  }
                }
              }
            }
          }

          Button {
            variant: ButtonVariant::Outline,
            size: ButtonSize::Xs,
            "data-testid": "studio-import-source-btn",
            title: loc.t(
              "Import any source file (.rs, .ts, .py, .go, ...) or algorithm trace.jsonl",
              "导入任意源码文件 (.rs, .ts, .py, .go, ...) 或算法执行轨迹 trace.jsonl",
            ),
            onclick: move |_| {
              request_switch_action(PendingDiscardAction::ImportDialog);
            },
            {loc.t("Import", "导入")}
          }

          Button {
            variant: ButtonVariant::Outline,
            size: ButtonSize::Xs,
            "data-testid": "studio-import-git-btn",
            title: loc.t(
              "Import Git Commit / Diff or Multi-File PR Storyboard",
              "导入 Git Commit / Diff 或跨文件 PR 故事板",
            ),
            onclick: move |_| {
              context_menu.set(None);
              settings_open.set(false);
              if git_import_path().trim().is_empty()
                && let Some(dir) = workspace
                  .read()
                  .file_path
                  .as_ref()
                  .and_then(|p| p.parent())
                  .map(|p| p.display().to_string())
                  .or_else(|| std::env::current_dir().ok().map(|p| p.display().to_string()))
              {
                git_import_path.set(dir);
              }
              git_import_open.set(true);
            },
            {loc.t("Git", "导入 Git")}
          }

          Button {
            variant: ButtonVariant::Outline,
            size: ButtonSize::Xs,
            title: loc.t("Save (Cmd/Ctrl S)", "保存 (⌘S / Ctrl+S)"),
            onclick: move |_| {
              let _ = save_current_document();
            },
            {loc.t("Save", "保存")}
          }

          Button {
            variant: ButtonVariant::Ghost,
            size: ButtonSize::Xs,
            "data-testid": "studio-save-as-btn",
            title: loc.t("Save As... (Cmd/Ctrl Shift S)", "另存为... (⇧⌘S / Ctrl+Shift+S)"),
            onclick: move |_| {
              let default_name = workspace.read().display_name();
              if let Some(path) = rfd::FileDialog::new()
                .set_file_name(&default_name)
                .add_filter("CodeCard YAML", &["yaml", "codecard"])
                .add_filter("CodeCard JSON", &["json"])
                .save_file()
              {
                match workspace.write().save_as(path) {
                  Ok(saved) => {
                    remember_recent_file(&saved);
                    push_notice("Saved As", saved.display().to_string(), NoticeLevel::Success)
                  }
                  Err(err) => push_notice("Save Failed", err, NoticeLevel::Error),
                }
              }
            },
            {loc.t("Save As", "另存为")}
          }

          span { class: "studio-topbar-sep", "aria-hidden": "true" }

          button {
            r#type: "button",
            class: "studio-icon-btn",
            disabled: !can_undo,
            "aria-label": loc.t("Undo", "撤销"),
            title: undo_label
              .as_deref()
              .unwrap_or_else(|| loc.t("Nothing to undo (Cmd/Ctrl Z)", "暂无可撤销操作 (⌘Z)")),
            onclick: move |_| {
              match workspace.write().undo() {
                Ok(Some(label)) => push_notice(loc.t("Undo", "已撤销"), label, NoticeLevel::Info),
                Ok(None) => {}
                Err(err) => push_notice(loc.t("Undo Failed", "撤销失败"), err, NoticeLevel::Error),
              }
            },
            svg {
              width: "14",
              height: "14",
              view_box: "0 0 24 24",
              fill: "none",
              stroke: "currentColor",
              stroke_width: "2",
              stroke_linecap: "round",
              stroke_linejoin: "round",
              "aria-hidden": "true",
              path { d: "M9 14 4 9l5-5" }
              path { d: "M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11" }
            }
          }

          button {
            r#type: "button",
            class: "studio-icon-btn",
            disabled: !can_redo,
            "aria-label": loc.t("Redo", "重做"),
            title: redo_label
              .as_deref()
              .unwrap_or_else(|| loc.t("Nothing to redo (Cmd/Ctrl Shift Z)", "暂无可重做操作 (⇧⌘Z)")),
            onclick: move |_| {
              match workspace.write().redo() {
                Ok(Some(label)) => push_notice(loc.t("Redo", "已重做"), label, NoticeLevel::Info),
                Ok(None) => {}
                Err(err) => push_notice(loc.t("Redo Failed", "重做失败"), err, NoticeLevel::Error),
              }
            },
            svg {
              width: "14",
              height: "14",
              view_box: "0 0 24 24",
              fill: "none",
              stroke: "currentColor",
              stroke_width: "2",
              stroke_linecap: "round",
              stroke_linejoin: "round",
              "aria-hidden": "true",
              path { d: "m15 14 5-5-5-5" }
              path { d: "M20 9H9.5A5.5 5.5 0 0 0 4 14.5A5.5 5.5 0 0 0 9.5 20H13" }
            }
          }
        }

        div {
          class: "studio-topbar-right",
          Button {
            variant: ButtonVariant::Primary,
            size: ButtonSize::Xs,
            "data-testid": "studio-copy-png-btn",
            title: loc.t("Copy 2× transparent PNG to clipboard", "复制 2× 透明 PNG 到剪贴板"),
            onclick: move |_| {
              let res = workspace
                .write()
                .render_current_pixmap(2.0)
                .and_then(|pix| clipboard::copy_rendered_png(&pix));
              match res {
                Ok((w, h)) => push_notice(
                  loc.t("Copied PNG", "已复制 PNG"),
                  if loc == UiLocale::Zh {
                    format!("已直接写入 {w}×{h} 透明 PNG 到系统剪贴板。")
                  } else {
                    format!("Copied {w}×{h} transparent PNG directly to clipboard.")
                  },
                  NoticeLevel::Success,
                ),
                Err(err) => push_notice(loc.t("Copy PNG Failed", "复制 PNG 失败"), err, NoticeLevel::Error),
              }
            },
            {loc.t("Copy PNG", "复制 PNG")}
          }

          span { class: "studio-topbar-sep", "aria-hidden": "true" }

          button {
            r#type: "button",
            class: "studio-icon-btn",
            "data-active": if !left_collapsed() { "true" } else { "false" },
            "data-testid": "studio-toggle-left-btn",
            "aria-label": if left_collapsed() {
              loc.t("Show Editor", "显示左侧编辑栏")
            } else {
              loc.t("Hide Editor", "隐藏左侧编辑栏")
            },
            title: if left_collapsed() {
              loc.t("Show Editor", "显示左侧编辑栏")
            } else {
              loc.t("Hide Editor", "隐藏左侧编辑栏")
            },
            onclick: move |_| left_collapsed.set(!left_collapsed()),
            svg {
              width: "15",
              height: "15",
              view_box: "0 0 24 24",
              fill: "none",
              stroke: "currentColor",
              stroke_width: "1.85",
              stroke_linecap: "round",
              stroke_linejoin: "round",
              "aria-hidden": "true",
              rect { width: "18", height: "18", x: "3", y: "3", rx: "2" }
              path { d: "M9 3v18" }
            }
          }

          button {
            r#type: "button",
            class: "studio-icon-btn",
            "data-active": if !right_collapsed() { "true" } else { "false" },
            "data-testid": "studio-toggle-right-btn",
            "aria-label": if right_collapsed() {
              loc.t("Show Panel", "显示右侧检查器")
            } else {
              loc.t("Hide Panel", "隐藏右侧检查器")
            },
            title: if right_collapsed() {
              loc.t("Show Panel", "显示右侧检查器")
            } else {
              loc.t("Hide Panel", "隐藏右侧检查器")
            },
            onclick: move |_| right_collapsed.set(!right_collapsed()),
            svg {
              width: "15",
              height: "15",
              view_box: "0 0 24 24",
              fill: "none",
              stroke: "currentColor",
              stroke_width: "1.85",
              stroke_linecap: "round",
              stroke_linejoin: "round",
              "aria-hidden": "true",
              rect { width: "18", height: "18", x: "3", y: "3", rx: "2" }
              path { d: "M15 3v18" }
            }
          }

          button {
            r#type: "button",
            class: "studio-lang-btn",
            "data-testid": "studio-lang-toggle",
            "aria-label": loc.t("Switch UI language to Chinese", "切换界面语言为英文"),
            title: loc.t("Switch UI language to 中文", "切换界面语言为 English"),
            onclick: move |_| {
              let next = locale().toggle();
              locale.set(next);
              if !cfg!(test) {
                let mut cfg = UserConfig::load_default().unwrap_or_default();
                cfg.locale = Some(next.id().to_owned());
                let _ = cfg.save_default();
              }
            },
            span { "data-active": if loc == UiLocale::Zh { "true" } else { "false" }, "中" }
            span { class: "studio-lang-sep", "/" }
            span { "data-active": if loc == UiLocale::En { "true" } else { "false" }, "EN" }
          }

          button {
            r#type: "button",
            class: "studio-icon-btn",
            "data-testid": "studio-toggle-chrome-btn",
            "aria-label": if dark_chrome() {
              loc.t("Switch to Light UI", "切换浅色界面")
            } else {
              loc.t("Switch to Dark UI", "切换深色界面")
            },
            title: if dark_chrome() {
              loc.t("Switch to Light UI", "切换浅色界面")
            } else {
              loc.t("Switch to Dark UI", "切换深色界面")
            },
            onclick: move |_| dark_chrome.set(!dark_chrome()),
            if dark_chrome() {
              svg {
                width: "15",
                height: "15",
                view_box: "0 0 24 24",
                fill: "none",
                stroke: "currentColor",
                stroke_width: "1.85",
                stroke_linecap: "round",
                stroke_linejoin: "round",
                "aria-hidden": "true",
                circle { cx: "12", cy: "12", r: "4" }
                path { d: "M12 2v2" }
                path { d: "M12 20v2" }
                path { d: "m4.93 4.93 1.41 1.41" }
                path { d: "m17.66 17.66 1.41 1.41" }
                path { d: "M2 12h2" }
                path { d: "M20 12h2" }
                path { d: "m6.34 17.66-1.41 1.41" }
                path { d: "m19.07 4.93-1.41 1.41" }
              }
            } else {
              svg {
                width: "15",
                height: "15",
                view_box: "0 0 24 24",
                fill: "none",
                stroke: "currentColor",
                stroke_width: "1.85",
                stroke_linecap: "round",
                stroke_linejoin: "round",
                "aria-hidden": "true",
                path { d: "M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z" }
              }
            }
          }

          button {
            r#type: "button",
            class: "studio-icon-btn",
            "data-active": if settings_open() { "true" } else { "false" },
            "data-testid": "studio-settings-btn",
            "aria-label": loc.t("Settings", "设置"),
            title: loc.t("Settings (Cmd/Ctrl ,)", "设置 (⌘, / Ctrl+,)"),
            onclick: move |_| {
              context_menu.set(None);
              settings_open.set(!settings_open());
            },
            svg {
              width: "15",
              height: "15",
              view_box: "0 0 24 24",
              fill: "none",
              stroke: "currentColor",
              stroke_width: "1.85",
              stroke_linecap: "round",
              stroke_linejoin: "round",
              "aria-hidden": "true",
              path { d: "M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" }
              circle { cx: "12", cy: "12", r: "3" }
            }
          }
        }
      }

      if let Some(pending) = pending_discard() {
        {
          let pending_desc = pending.describe(loc);
          let action_after_save = pending.clone();
          let action_discard = pending;
          let unsaved_prompt = match loc {
            UiLocale::En => format!("Unsaved changes in '{display_name}'. Save before you {pending_desc}?"),
            UiLocale::Zh => format!("「{display_name}」有未保存的更改，是否在{pending_desc}前先保存？"),
          };
          rsx! {
            div {
              class: "studio-unsaved-banner",
              "data-testid": "studio-unsaved-banner",
              span { "{unsaved_prompt}" }
              div {
                class: "studio-unsaved-actions",
                Button {
                  variant: ButtonVariant::Primary,
                  size: ButtonSize::Xs,
                  onclick: move |_| {
                    if save_current_document() {
                      execute_switch_action(action_after_save.clone());
                    }
                  },
                  {loc.t("Save & Continue", "保存并继续")}
                }
                Button {
                  variant: ButtonVariant::Destructive,
                  size: ButtonSize::Xs,
                  onclick: move |_| {
                    execute_switch_action(action_discard.clone());
                  },
                  {loc.t("Discard", "放弃更改")}
                }
                Button {
                  variant: ButtonVariant::Ghost,
                  size: ButtonSize::Xs,
                  onclick: move |_| pending_discard.set(None),
                  {loc.t("Cancel", "取消")}
                }
              }
            }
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
                    class: "studio-mode-tabs",
                    "data-testid": "studio-left-mode-tabs",
                    button {
                      r#type: "button",
                      class: "studio-mode-btn",
                      "data-testid": "studio-mode-visual-btn",
                      "data-active": if left_mode() == "visual" { "true" } else { "false" },
                      onclick: move |_| left_mode.set("visual".to_owned()),
                      {loc.t("Visual", "可视化")}
                    }
                    button {
                      r#type: "button",
                      class: "studio-mode-btn",
                      "data-testid": "studio-mode-source-btn",
                      "data-active": if left_mode() == "source" { "true" } else { "false" },
                      onclick: move |_| left_mode.set("source".to_owned()),
                      {loc.t("IR Source", "IR 源码")}
                    }
                  }
                  if left_mode() == "source" {
                    div {
                      class: "flex items-center gap-1.5",
                      Switch {
                        checked: auto_apply(),
                        size: SwitchSize::Sm,
                        on_checked_change: move |checked: bool| auto_apply.set(checked),
                      }
                      span { class: "text-xs text-muted-foreground", {loc.t("Live", "实时")} }
                      if !auto_apply() {
                        Button {
                          variant: ButtonVariant::Primary,
                          size: ButtonSize::Xs,
                          onclick: move |_| {
                            let draft = editor_draft();
                            if let Err(err) = workspace.write().apply_raw_source(draft, "Apply IR") {
                              push_notice(loc.t("IR Parse Error", "IR 解析错误"), err, NoticeLevel::Error);
                            }
                          },
                          {loc.t("Apply", "应用")}
                        }
                      }
                      Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Xs,
                        onclick: move |_| {
                          match workspace.write().format_source() {
                            Ok(()) => push_notice(
                              loc.t("Formatted", "已格式化"),
                              loc.t("Canonical IR formatted.", "已按规范格式化 IR 源码。").to_owned(),
                              NoticeLevel::Info,
                            ),
                            Err(err) => push_notice(loc.t("Format Failed", "格式化失败"), err, NoticeLevel::Error),
                          }
                        },
                        {loc.t("Format", "格式化")}
                      }
                    }
                  } else {
                    Badge {
                      variant: BadgeVariant::Secondary,
                      size: BadgeSize::Sm,
                      "{loc.card_kind_label(&card_kind)}"
                    }
                  }
                }

                if left_mode() == "visual" {
                  VisualCardEditor { workspace, dark_chrome: dark_chrome(), locale: loc }
                } else {
                  div {
                    class: "studio-editor-wrap",
                    "data-testid": "studio-ir-editor",
                    div {
                      class: "studio-code-editor-inner",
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
                  }
                }

                if let Some(ref err) = parse_error {
                  div {
                    class: "studio-error-banner",
                    "data-testid": "studio-parse-error",
                    span { class: "studio-error-banner-text", "{err}" }
                    if fixable_count > 0 {
                      Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Xs,
                        onclick: move |_| {
                          match workspace.write().run_safe_fixes() {
                            Ok(res) => push_notice(
                              loc.t("Auto-Fixed", "已自动修复"),
                              if loc == UiLocale::Zh {
                                format!("已应用 {} 项无损安全修复。", res.actions.len())
                              } else {
                                format!("Applied {} lossless fix(es).", res.actions.len())
                              },
                              NoticeLevel::Success,
                            ),
                            Err(fix_err) => push_notice(
                              loc.t("Fix Failed", "自动修复失败"),
                              fix_err,
                              NoticeLevel::Error,
                            ),
                          }
                        },
                        {format!("{} ({fixable_count})", loc.t("Auto-Fix", "一键修复"))}
                      }
                    }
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
                class: "studio-stage-viewport",
                tabindex: "0",
                onkeydown: move |ev: KeyboardEvent| {
                  if ev.key() == Key::Character(" ".to_owned()) && preview.step_count > 1 && total_duration_ms > 0 {
                    ev.prevent_default();
                    let next = !is_playing();
                    if next && workspace.read().preview_time_ms >= total_duration_ms {
                      let _ = workspace.write().scrub_time_ms(0);
                    }
                    is_playing.set(next);
                  }
                },
                div {
                  class: if show_checker() && transparent_card && active_backdrop.is_none() {
                    "studio-stage is-checker"
                  } else {
                    "studio-stage"
                  },
                  "data-studio-stage": "{STAGE_ID}",
                  div {
                    class: "studio-transform",
                    "data-studio-transform": "true",
                    style: "transform: {cam_matrix};",
                    div {
                      class: if transparent_card && active_backdrop.is_none() {
                        "studio-svg-frame is-transparent"
                      } else {
                        "studio-svg-frame"
                      },
                      "data-testid": "studio-svg-preview",
                      dangerous_inner_html: "{preview.svg}",
                    }
                  }
                }

                // Floating 60fps viewport controls toolbar mounted strictly OUTSIDE
                // `[data-studio-stage]` so stage pointer-capture panning never hijacks clicks.
                div {
                  class: "studio-stage-toolbar",
                  "data-testid": "studio-viewport-toolbar",
                  "data-studio-viewport-ignore": "true",
                  Toolbar {
                    class: "shadow-lg".to_owned(),
                    "aria-label": loc.t("Viewport zoom controls", "画布缩放控制"),
                    ToolbarGroup {
                      ToolbarButton {
                        disabled: cur_cam.zoom <= MIN_ZOOM + 0.001,
                        title: loc.t("Zoom out (Cmd/Ctrl -)", "缩小画布 (⌘-)"),
                        "aria-label": loc.t("Zoom out", "缩小"),
                        onclick: move |_| {
                          let (vw, vh) = stage_size();
                          sync_camera_to_js(camera().zoom_around(vw * 0.5, vh * 0.5, 1.0 / 1.2));
                        },
                        "−"
                      }
                      span { class: "studio-zoom-readout", "{zoom_pct}%" }
                      ToolbarButton {
                        disabled: cur_cam.zoom >= MAX_ZOOM - 0.001,
                        title: loc.t("Zoom in (Cmd/Ctrl +)", "放大画布 (⌘+)"),
                        "aria-label": loc.t("Zoom in", "放大"),
                        onclick: move |_| {
                          let (vw, vh) = stage_size();
                          sync_camera_to_js(camera().zoom_around(vw * 0.5, vh * 0.5, 1.2));
                        },
                        "+"
                      }
                    }
                    ToolbarSeparator {}
                    ToolbarGroup {
                      ToolbarButton {
                        title: loc.t("Fit card to viewport (Cmd/Ctrl 0)", "适配窗口大小 (⌘0)"),
                        onclick: move |_| fit_stage_camera(),
                        {loc.t("Fit", "适配")}
                      }
                      ToolbarButton {
                        title: loc.t("Zoom to 100% (Cmd/Ctrl 1)", "缩放到 100% (⌘1)"),
                        onclick: move |_| center_100_camera(),
                        "100%"
                      }
                      ToolbarButton {
                        onclick: move |_| {
                          let c = camera();
                          match workspace.write().set_viewport_override(
                            c.zoom as f32,
                            c.pan_x as f32,
                            c.pan_y as f32,
                          ) {
                            Ok(()) => push_notice(
                              loc.t("Viewport Saved", "已保存视角"),
                              if loc == UiLocale::Zh {
                                format!("已保存 {}% 视角至 overrides.viewport。", c.zoom_percent())
                              } else {
                                format!("Saved {}% camera in overrides.viewport.", c.zoom_percent())
                              },
                              NoticeLevel::Info,
                            ),
                            Err(err) => push_notice(loc.t("Save Viewport Failed", "保存视角失败"), err, NoticeLevel::Error),
                          }
                        },
                        {loc.t("Save View", "保存视角")}
                      }
                    }
                  }
                }
              }

              // Sequence timeline scrubber bar (present only for `sequence` cards).
              if preview.step_count > 1 && total_duration_ms > 0 {
                div {
                  class: "studio-timeline-bar",
                  "data-testid": "studio-sequence-timeline",
                  div {
                    class: "studio-timeline-row",
                    div {
                      class: "studio-timeline-controls",
                      Button {
                        variant: if is_playing() { ButtonVariant::Primary } else { ButtonVariant::Outline },
                        size: ButtonSize::Xs,
                        "data-testid": "studio-timeline-play",
                        title: if is_playing() {
                          loc.t("Pause animation (Space on canvas)", "暂停播放（画布按空格键）")
                        } else {
                          loc.t("Play animation (Space on canvas)", "播放动画（画布按空格键）")
                        },
                        onclick: move |_| {
                          let next = !is_playing();
                          if next && workspace.read().preview_time_ms >= total_duration_ms {
                            let _ = workspace.write().scrub_time_ms(0);
                          }
                          is_playing.set(next);
                        },
                        if is_playing() { {loc.t("Pause", "暂停")} } else { {loc.t("Play", "播放")} }
                      }
                      Button {
                        variant: if loop_playback() { ButtonVariant::Secondary } else { ButtonVariant::Ghost },
                        size: ButtonSize::Xs,
                        "data-testid": "studio-timeline-loop",
                        title: loc.t("Loop sequence playback", "循环播放分镜动画"),
                        onclick: move |_| {
                          let next = !loop_playback();
                          loop_playback.set(next);
                        },
                        if loop_playback() { {loc.t("Loop", "循环")} } else { "1×" }
                      }
                    }
                    span {
                      class: "studio-timeline-time",
                      "{format_timestamp_ms(preview_time_ms)} / {format_timestamp_ms(total_duration_ms)}"
                    }
                    input {
                      r#type: "range",
                      class: "studio-timeline-slider",
                      min: "0",
                      max: "{total_duration_ms}",
                      step: "33",
                      value: "{preview_time_ms}",
                      "aria-label": "Sequence animation timeline scrubber",
                      oninput: move |ev: FormEvent| {
                        if is_playing() {
                          is_playing.set(false);
                        }
                        if let Ok(ms) = ev.value().parse::<u64>() {
                          let _ = workspace.write().scrub_time_ms(ms);
                        }
                      },
                    }
                    Button {
                      variant: ButtonVariant::Ghost,
                      size: ButtonSize::Xs,
                      onclick: move |_| {
                        is_playing.set(false);
                        let _ = workspace.write().scrub_time_ms(0);
                      },
                      "0:00"
                    }
                  }
                  div {
                    class: "flex items-center gap-1.5",
                    for (idx, label, start_ms) in &step_entries {
                      {
                        let step_i = *idx;
                        let step_ms = *start_ms;
                        let is_active = preview.step_index == step_i;
                        rsx! {
                          Button {
                            key: "step-{step_i}",
                            variant: if is_active { ButtonVariant::Primary } else { ButtonVariant::Outline },
                            size: ButtonSize::Xs,
                            onclick: move |_| {
                              is_playing.set(false);
                              if let Err(err) = workspace.write().select_step(step_i) {
                                push_notice("Step Error", err, NoticeLevel::Error);
                              }
                            },
                            "{label} ({format_timestamp_ms(step_ms)})"
                          }
                        }
                      }
                    }
                  }
                }
              }

              div {
                class: "studio-stage-hud",
                div {
                  class: "flex items-center gap-2",
                  span { "{preview.width as u32}×{preview.height as u32}px" }
                  span { "·" }
                  span { {format!("{:.1}px {}", preview.effective_font_size, loc.t("font", "字号"))} }
                  span { "·" }
                  span { {format!("{} {}", preview.visible_lines, loc.t("lines", "行"))} }
                  if preview.step_count > 1 {
                    span { "·" }
                    span {
                      if loc == UiLocale::Zh {
                        "第 {preview.step_index + 1}/{preview.step_count} 步"
                      } else {
                        "Step {preview.step_index + 1}/{preview.step_count}"
                      }
                    }
                  }
                }

                div {
                  class: "flex items-center gap-1.5 min-w-0",
                  span {
                    class: "studio-hud-hints",
                    {loc.t("Drag callouts · Shift=8px · Wheel=Zoom", "拖拽气泡 · Shift=8px 对齐 · 滚轮缩放")}
                  }
                  if transparent_card {
                    Button {
                      variant: ButtonVariant::Ghost,
                      size: ButtonSize::Xs,
                      onclick: move |_| show_checker.set(!show_checker()),
                      if show_checker() {
                        {loc.t("Checker: On", "透明格: 开")}
                      } else {
                        {loc.t("Checker: Off", "透明格: 关")}
                      }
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
                      TabsTrigger { value: "design".to_owned(), {loc.t("Design", "样式")} }
                      TabsTrigger {
                        value: "lint".to_owned(),
                        {format!("{} ({}/{})", loc.t("Lint", "质检"), report.error_count, report.warning_count)}
                      }
                      TabsTrigger { value: "export".to_owned(), {loc.t("Export", "导出")} }
                    }
                  }

                  TabsContent {
                    value: "design".to_owned(),
                    div {
                      class: "studio-pane-scroll",
                      if let Some(ref sel) = cur_selected {
                        {
                          let sel_kind = sel.kind;
                          let sel_id = sel.id.clone();
                          let (dx, dy) = selected_callout_offset.unwrap_or((0.0, 0.0));
                          let sel_id_reset = sel_id.clone();
                          let sel_id_below = sel_id.clone();
                          let sel_id_right = sel_id.clone();
                          let sel_id_auto = sel_id.clone();
                          let sel_id_nudge_l = sel_id.clone();
                          let sel_id_nudge_r = sel_id.clone();
                          let sel_id_nudge_u = sel_id.clone();
                          let sel_id_nudge_d = sel_id.clone();
                          rsx! {
                            div {
                              class: "studio-section",
                              "data-testid": "studio-selected-callout",
                              div { class: "studio-section-title", {loc.t("Selected Callout", "已选标注气泡")} }
                              div { class: "studio-kv", span { class: "studio-kv-key", {loc.t("Target", "目标")} } span { class: "studio-kv-val", "{sel_id}" } }
                              div { class: "studio-kv", span { class: "studio-kv-key", {loc.t("Offset", "偏移量")} } span { class: "studio-kv-val", "dx {dx:+.0} · dy {dy:+.0}" } }
                              div {
                                class: "flex items-center gap-1",
                                Button {
                                  variant: ButtonVariant::Outline,
                                  size: ButtonSize::Xs,
                                  onclick: move |_| {
                                    let _ = nudge_callout(&mut workspace.write(), sel_kind, &sel_id_nudge_l, -8.0, 0.0);
                                  },
                                  "← 8"
                                }
                                Button {
                                  variant: ButtonVariant::Outline,
                                  size: ButtonSize::Xs,
                                  onclick: move |_| {
                                    let _ = nudge_callout(&mut workspace.write(), sel_kind, &sel_id_nudge_r, 8.0, 0.0);
                                  },
                                  "→ 8"
                                }
                                Button {
                                  variant: ButtonVariant::Outline,
                                  size: ButtonSize::Xs,
                                  onclick: move |_| {
                                    let _ = nudge_callout(&mut workspace.write(), sel_kind, &sel_id_nudge_u, 0.0, -8.0);
                                  },
                                  "↑ 8"
                                }
                                Button {
                                  variant: ButtonVariant::Outline,
                                  size: ButtonSize::Xs,
                                  onclick: move |_| {
                                    let _ = nudge_callout(&mut workspace.write(), sel_kind, &sel_id_nudge_d, 0.0, 8.0);
                                  },
                                  "↓ 8"
                                }
                              }
                              if sel_kind == CalloutEntityKind::Annotation {
                                div {
                                  class: "flex items-center gap-1",
                                  Button {
                                    variant: ButtonVariant::Ghost,
                                    size: ButtonSize::Xs,
                                    onclick: move |_| {
                                      let _ = workspace.write().set_annotation_placement(&sel_id_auto, None);
                                    },
                                    {loc.t("Auto", "自动")}
                                  }
                                  Button {
                                    variant: ButtonVariant::Ghost,
                                    size: ButtonSize::Xs,
                                    onclick: move |_| {
                                      let _ = workspace.write().set_annotation_placement(&sel_id_below, Some(AnnotationPlacement::Below));
                                    },
                                    {loc.t("Below", "行下")}
                                  }
                                  Button {
                                    variant: ButtonVariant::Ghost,
                                    size: ButtonSize::Xs,
                                    onclick: move |_| {
                                      let _ = workspace.write().set_annotation_placement(&sel_id_right, Some(AnnotationPlacement::Right));
                                    },
                                    {loc.t("Right", "右侧")}
                                  }
                                }
                              }
                              Button {
                                variant: ButtonVariant::Outline,
                                size: ButtonSize::Xs,
                                onclick: move |_| {
                                  let _ = workspace.write().reset_callout_override(sel_kind, &sel_id_reset);
                                },
                                {loc.t("Reset Callout Offset", "重置气泡偏移")}
                              }
                            }
                          }
                        }
                      }

                      div {
                        class: "studio-section",
                        "data-testid": "studio-theme-inspector",
                        div {
                          class: "flex items-center justify-between gap-1",
                          div {
                            class: "studio-section-title",
                            {format!("{} ({})", loc.t("Theme", "主题"), theme_preset_enum.label())}
                          }
                          Button {
                            variant: if user_default_theme == Some(theme_preset_enum) {
                              ButtonVariant::Secondary
                            } else {
                              ButtonVariant::Ghost
                            },
                            size: ButtonSize::Xs,
                            "data-testid": "studio-set-default-theme-btn",
                            onclick: move |_| {
                              match workspace.write().save_active_theme_as_default() {
                                Ok((preset, path)) => push_notice(
                                  loc.t("Default Theme Saved", "已保存默认主题"),
                                  format!("Saved '{}' in {}.", preset.label(), path.display()),
                                  NoticeLevel::Success,
                                ),
                                Err(err) => push_notice(loc.t("Config Save Failed", "配置保存失败"), err, NoticeLevel::Error),
                              }
                            },
                            if user_default_theme == Some(theme_preset_enum) {
                              {loc.t("Default ✓", "已默认 ✓")}
                            } else {
                              {loc.t("Set Default", "设为默认")}
                            }
                          }
                        }

                        div {
                          class: "studio-theme-picker",
                          "data-testid": "studio-theme-swatch-picker",
                          for (group_title, category) in [
                            (loc.t("Dark (13)", "深色主题 (13)"), ThemeCategory::Dark),
                            (loc.t("Light (7)", "浅色主题 (7)"), ThemeCategory::Light),
                          ] {
                            div {
                              key: "{group_title}",
                              class: "studio-theme-group",
                              div { class: "studio-theme-group-label", "{group_title}" }
                              div {
                                class: "studio-theme-grid",
                                for theme in builtin_themes().into_iter().filter(|t| t.category == category) {
                                  {
                                    let is_active = theme_preset_enum == theme.preset;
                                    let preset_val = theme.preset;
                                    let bg = theme.swatch.background.to_hex();
                                    let fg = theme.swatch.foreground.to_hex();
                                    let accent = theme.swatch.accent.to_hex();
                                    let kw = theme.swatch.keyword.to_hex();
                                    let str_c = theme.swatch.string.to_hex();
                                    let is_default = user_default_theme == Some(theme.preset);
                                    rsx! {
                                      button {
                                        key: "{theme.id}",
                                        r#type: "button",
                                        class: "studio-theme-swatch",
                                        "data-testid": "studio-theme-swatch-{theme.id}",
                                        "data-active": if is_active { "true" } else { "false" },
                                        title: "{theme.label} — {theme.description}",
                                        onclick: move |_| {
                                          let _ = workspace.write().set_theme_preset(preset_val);
                                        },
                                        div {
                                          class: "studio-swatch-preview",
                                          style: "background:{bg};",
                                          span { class: "studio-swatch-dot", style: "background:{accent};" }
                                          span { class: "studio-swatch-dot", style: "background:{kw};" }
                                          span { class: "studio-swatch-dot", style: "background:{str_c};" }
                                          span { class: "studio-swatch-dot", style: "background:{fg};" }
                                        }
                                        span {
                                          class: "studio-swatch-name",
                                          "{theme.label}"
                                          if is_default {
                                            " ★"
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

                        div {
                          class: "studio-backdrop-block",
                          "data-testid": "studio-backdrop-inspector",
                          div {
                            class: "flex items-center justify-between gap-1",
                            span { class: "studio-theme-group-label", {loc.t("Gradient Backdrop", "渐变壁纸背景")} }
                            span {
                              class: "studio-kv-val",
                              "{loc.active_backdrop_label(active_backdrop.as_ref())}"
                            }
                          }
                          div {
                            class: "studio-backdrop-grid",
                            button {
                              r#type: "button",
                              class: "studio-backdrop-chip studio-backdrop-none",
                              "data-testid": "studio-backdrop-none",
                              "data-active": if active_backdrop.is_none() { "true" } else { "false" },
                              title: loc.t(
                                "No gradient backdrop (uses transparent or theme canvas_bg)",
                                "无渐变背景（使用透明背景或主题底色）",
                              ),
                              onclick: move |_| {
                                let _ = workspace.write().set_backdrop(None);
                              },
                              {loc.t("None", "无")}
                            }
                            for bd in builtin_backdrops() {
                              {
                                let is_active = active_backdrop == Some(Backdrop::Preset(bd.preset));
                                let bd_preset = bd.preset;
                                let bd_label = loc.backdrop_preset_label(bd.preset);
                                rsx! {
                                  button {
                                    key: "{bd.id}",
                                    r#type: "button",
                                    class: "studio-backdrop-chip",
                                    "data-testid": "studio-backdrop-{bd.id}",
                                    "data-active": if is_active { "true" } else { "false" },
                                    title: "{bd_label}",
                                    onclick: move |_| {
                                      let _ = workspace.write().set_backdrop(Some(Backdrop::Preset(bd_preset)));
                                    },
                                    span {
                                      class: "studio-backdrop-swatch",
                                      style: "background:{bd.css_gradient};",
                                    }
                                    span { class: "studio-backdrop-name", "{bd_label}" }
                                  }
                                }
                              }
                            }
                            {
                              let init_start = grad_start.clone();
                              let init_end = grad_end.clone();
                              let init_mid = grad_mid.clone();
                              let custom_preview = if let Some(ref m) = init_mid {
                                format!("linear-gradient({grad_angle:.0}deg, {init_start}, {m}, {init_end})")
                              } else {
                                format!("linear-gradient({grad_angle:.0}deg, {init_start}, {init_end})")
                              };
                              rsx! {
                                button {
                                  r#type: "button",
                                  class: "studio-backdrop-chip",
                                  "data-testid": "studio-backdrop-custom",
                                  "data-active": if is_custom_backdrop { "true" } else { "false" },
                                  title: loc.t("Custom pure-vector linear gradient", "自定义纯矢量线性渐变"),
                                  onclick: move |_| {
                                    let _ = workspace.write().set_custom_gradient_backdrop(
                                      grad_angle,
                                      init_start.clone(),
                                      init_end.clone(),
                                      init_mid.clone(),
                                      grad_radius,
                                    );
                                  },
                                  span {
                                    class: "studio-backdrop-swatch",
                                    style: "background:{custom_preview};",
                                  }
                                  span { class: "studio-backdrop-name", {loc.t("Custom", "自定义")} }
                                }
                              }
                            }
                          }
                          if is_custom_backdrop {
                            {
                              let start_for_angle = grad_start.clone();
                              let end_for_angle = grad_end.clone();
                              let mid_for_angle = grad_mid.clone();

                              let start_for_rad = grad_start.clone();
                              let end_for_rad = grad_end.clone();
                              let mid_for_rad = grad_mid.clone();

                              let end_for_start = grad_end.clone();
                              let mid_for_start = grad_mid.clone();

                              let start_for_end = grad_start.clone();
                              let mid_for_end = grad_mid.clone();

                              let start_for_mid = grad_start.clone();
                              let end_for_mid = grad_end.clone();
                              let mid_val = grad_mid.clone();

                              let start_for_toggle = grad_start.clone();
                              let end_for_toggle = grad_end.clone();
                              let has_mid = grad_mid.is_some();

                              rsx! {
                                div {
                                  class: "studio-custom-gradient-editor",
                                  "data-testid": "studio-custom-gradient-editor",
                                  div {
                                    class: "studio-slider-row",
                                    span { class: "studio-kv-key", {loc.t("Angle", "角度")} }
                                    input {
                                      r#type: "range",
                                      min: "0",
                                      max: "360",
                                      step: "5",
                                      value: "{grad_angle:.0}",
                                      oninput: move |ev: FormEvent| {
                                        if let Ok(a) = ev.value().parse::<f32>() {
                                          let _ = workspace.write().set_custom_gradient_backdrop(
                                            a,
                                            start_for_angle.clone(),
                                            end_for_angle.clone(),
                                            mid_for_angle.clone(),
                                            grad_radius,
                                          );
                                        }
                                      },
                                    }
                                    span { class: "studio-kv-val", "{grad_angle:.0}°" }
                                  }
                                  div {
                                    class: "studio-slider-row",
                                    span { class: "studio-kv-key", {loc.t("Radius", "圆角")} }
                                    input {
                                      r#type: "range",
                                      min: "0",
                                      max: "48",
                                      step: "2",
                                      value: "{grad_radius:.0}",
                                      oninput: move |ev: FormEvent| {
                                        if let Ok(r) = ev.value().parse::<f32>() {
                                          let _ = workspace.write().set_custom_gradient_backdrop(
                                            grad_angle,
                                            start_for_rad.clone(),
                                            end_for_rad.clone(),
                                            mid_for_rad.clone(),
                                            r,
                                          );
                                        }
                                      },
                                    }
                                    span { class: "studio-kv-val", "{grad_radius:.0}px" }
                                  }
                                  div {
                                    class: "studio-color-row",
                                    label {
                                      class: "studio-color-stop",
                                      input {
                                        r#type: "color",
                                        value: "{grad_start}",
                                        oninput: move |ev: FormEvent| {
                                          let _ = workspace.write().set_custom_gradient_backdrop(
                                            grad_angle,
                                            ev.value(),
                                            end_for_start.clone(),
                                            mid_for_start.clone(),
                                            grad_radius,
                                          );
                                        },
                                      }
                                      span { "{grad_start}" }
                                    }
                                    if let Some(ref cur_mid) = mid_val {
                                      label {
                                        class: "studio-color-stop",
                                        input {
                                          r#type: "color",
                                          value: "{cur_mid}",
                                          oninput: move |ev: FormEvent| {
                                            let _ = workspace.write().set_custom_gradient_backdrop(
                                              grad_angle,
                                              start_for_mid.clone(),
                                              end_for_mid.clone(),
                                              Some(ev.value()),
                                              grad_radius,
                                            );
                                          },
                                        }
                                        span { "{cur_mid}" }
                                      }
                                    }
                                    label {
                                      class: "studio-color-stop",
                                      input {
                                        r#type: "color",
                                        value: "{grad_end}",
                                        oninput: move |ev: FormEvent| {
                                          let _ = workspace.write().set_custom_gradient_backdrop(
                                            grad_angle,
                                            start_for_end.clone(),
                                            ev.value(),
                                            mid_for_end.clone(),
                                            grad_radius,
                                          );
                                        },
                                      }
                                      span { "{grad_end}" }
                                    }
                                    Button {
                                      variant: ButtonVariant::Ghost,
                                      size: ButtonSize::Xs,
                                      onclick: move |_| {
                                        let next_mid = if has_mid { None } else { Some("#8b5cf6".to_owned()) };
                                        let _ = workspace.write().set_custom_gradient_backdrop(
                                          grad_angle,
                                          start_for_toggle.clone(),
                                          end_for_toggle.clone(),
                                          next_mid,
                                          grad_radius,
                                        );
                                      },
                                      if has_mid { {loc.t("− Mid", "− 中间色")} } else { {loc.t("+ Mid", "+ 中间色")} }
                                    }
                                  }
                                }
                              }
                            }
                          }
                        }

                        div {
                          class: "studio-kv",
                          span { class: "studio-kv-key", {loc.t("Chrome", "窗口边框")} }
                          div {
                            class: "studio-kv-control",
                            NativeSelect {
                              size: NativeSelectSize::Sm,
                              "aria-label": loc.t("Window chrome", "窗口边框样式"),
                              on_value_change: move |val: String| {
                                if let Some(c) = parse_chrome_style(&val) {
                                  let _ = workspace.write().set_chrome_style(c);
                                }
                              },
                              for (id, _, style_val) in CHROME_STYLE_OPTIONS {
                                NativeSelectOption {
                                  key: "{id}",
                                  value: id.to_owned(),
                                  selected: chrome_style_enum == style_val,
                                  "{loc.chrome_style_label(style_val)}"
                                }
                              }
                            }
                          }
                        }
                        div {
                          class: "studio-kv",
                          span { class: "studio-kv-key", {loc.t("Shadow", "阴影样式")} }
                          div {
                            class: "studio-kv-control",
                            NativeSelect {
                              size: NativeSelectSize::Sm,
                              "aria-label": loc.t("Shadow mode", "阴影模式"),
                              on_value_change: move |val: String| {
                                if let Some(s) = parse_shadow_style(&val) {
                                  let _ = workspace.write().set_shadow_style(s);
                                }
                              },
                              for (id, _, sh_val) in SHADOW_STYLE_OPTIONS {
                                NativeSelectOption {
                                  key: "{id}",
                                  value: id.to_owned(),
                                  selected: shadow_style_enum == sh_val,
                                  "{loc.shadow_style_label(sh_val)}"
                                }
                              }
                            }
                          }
                        }
                        div {
                          class: "studio-kv",
                          span { class: "studio-kv-key", {loc.t("Code Font", "代码字体")} }
                          div {
                            class: "studio-kv-control",
                            NativeSelect {
                              size: NativeSelectSize::Sm,
                              "aria-label": loc.t("Code font family", "代码等宽字体"),
                              "data-testid": "studio-font-select",
                              on_value_change: move |val: String| {
                                let next = if val.is_empty() { None } else { Some(val) };
                                if let Err(err) = workspace.write().set_font_family(next) {
                                  push_notice(loc.t("Font Error", "字体设置失败"), err, NoticeLevel::Error);
                                }
                              },
                              NativeSelectOption {
                                value: "".to_owned(),
                                selected: doc_font_family.is_empty(),
                                "{default_font_label}"
                              }
                              for font_name in &available_code_fonts {
                                NativeSelectOption {
                                  key: "font-{font_name}",
                                  value: font_name.clone(),
                                  selected: !doc_font_family.is_empty() && doc_font_family.eq_ignore_ascii_case(font_name),
                                  "{font_name}"
                                }
                              }
                            }
                          }
                        }
                        div {
                          class: "studio-font-actions",
                          Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Xs,
                            "data-testid": "studio-load-font-btn",
                            onclick: move |_| {
                              if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Monospace Fonts", &["ttf", "otf", "ttc", "otc"])
                                .pick_file()
                              {
                                match workspace.write().load_custom_font_file(&path) {
                                  Ok(family) => push_notice(
                                    loc.t("Font Loaded", "已加载字体"),
                                    format!("Applied '{family}' from {}.", path.display()),
                                    NoticeLevel::Success,
                                  ),
                                  Err(err) => push_notice(loc.t("Font Load Failed", "字体加载失败"), err, NoticeLevel::Error),
                                }
                              }
                            },
                            {loc.t("+ Load .ttf/.otf", "+ 加载字体文件")}
                          }
                          Button {
                            variant: ButtonVariant::Ghost,
                            size: ButtonSize::Xs,
                            title: format!("{}: {active_code_font}", loc.t("Save active code font as default", "将当前字体设为默认代码字体")),
                            onclick: move |_| {
                              match workspace.write().save_active_font_as_default() {
                                Ok((family, path)) => push_notice(
                                  loc.t("Default Font Saved", "已保存默认字体"),
                                  format!("Saved '{family}' in {}.", path.display()),
                                  NoticeLevel::Success,
                                ),
                                Err(err) => push_notice(loc.t("Save Default Failed", "保存默认字体失败"), err, NoticeLevel::Error),
                              }
                            },
                            {loc.t("Set Default", "设为默认")}
                          }
                        }
                        div {
                          class: "studio-kv",
                          span { class: "studio-kv-key", {loc.t("Line Numbers", "显示行号")} }
                          Switch {
                            checked: line_numbers_on,
                            size: SwitchSize::Sm,
                            on_checked_change: move |v: bool| {
                              let _ = workspace.write().set_line_numbers(v);
                            },
                          }
                        }
                        div {
                          class: "studio-kv",
                          span { class: "studio-kv-key", {loc.t("Ligatures", "代码连字")} }
                          Switch {
                            checked: ligatures_on,
                            size: SwitchSize::Sm,
                            on_checked_change: move |v: bool| {
                              let _ = workspace.write().set_ligatures(v);
                            },
                          }
                        }
                      }

                      div {
                        class: "studio-section",
                        "data-testid": "studio-canvas-inspector",
                        div { class: "studio-section-title", {loc.t("Canvas & Readability", "画布与可读性")} }
                        div {
                          class: "studio-kv",
                          span { class: "studio-kv-key", {loc.t("Kind", "类型")} }
                          span { class: "studio-kv-val", "{loc.card_kind_label(&card_kind)}" }
                        }
                        div {
                          class: "studio-kv",
                          span { class: "studio-kv-key", {loc.t("Preset", "画布预设")} }
                          div {
                            class: "studio-kv-control",
                            NativeSelect {
                              size: NativeSelectSize::Sm,
                              "aria-label": loc.t("Canvas preset", "画布预设"),
                              on_value_change: move |val: String| {
                                if let Some(c) = parse_canvas_preset(&val) {
                                  let _ = workspace.write().set_canvas_preset(c);
                                  fit_stage_camera();
                                }
                              },
                              for (id, _, c_val) in CANVAS_PRESET_OPTIONS {
                                NativeSelectOption {
                                  key: "{id}",
                                  value: id.to_owned(),
                                  selected: canvas_preset_enum == c_val,
                                  "{loc.canvas_preset_label(c_val)}"
                                }
                              }
                            }
                          }
                        }
                        div {
                          class: "studio-kv",
                          span { class: "studio-kv-key", {loc.t("Wrap", "长行折行")} }
                          div {
                            class: "studio-kv-control",
                            NativeSelect {
                              size: NativeSelectSize::Sm,
                              "aria-label": loc.t("Wrap mode", "折行模式"),
                              on_value_change: move |val: String| {
                                if let Some(w) = parse_wrap_mode(&val) {
                                  let _ = workspace.write().set_wrap_mode(w);
                                }
                              },
                              for (id, _, w_val) in WRAP_MODE_OPTIONS {
                                NativeSelectOption {
                                  key: "{id}",
                                  value: id.to_owned(),
                                  selected: wrap_mode_enum == w_val,
                                  "{loc.wrap_mode_label(w_val)}"
                                }
                              }
                            }
                          }
                        }
                        div {
                          class: "studio-kv",
                          span { class: "studio-kv-key", {loc.t("Transparent", "透明背景")} }
                          Switch {
                            checked: transparent_card,
                            size: SwitchSize::Sm,
                            on_checked_change: move |v: bool| {
                              let _ = workspace.write().set_transparent(v);
                            },
                          }
                        }
                        div {
                          class: "studio-slider-row",
                          "data-testid": "studio-padding-slider",
                          span { class: "studio-kv-key", {loc.t("Padding", "外边距")} }
                          input {
                            r#type: "range",
                            min: "0",
                            max: "128",
                            step: "4",
                            value: "{canvas_padding}",
                            oninput: move |ev: FormEvent| {
                              if let Ok(p) = ev.value().parse::<u32>() {
                                let _ = workspace.write().set_canvas_padding(p);
                              }
                            },
                          }
                          span { class: "studio-kv-val", "{canvas_padding} px" }
                        }
                        div {
                          class: "studio-slider-row",
                          "data-testid": "studio-font-size-control",
                          span { class: "studio-kv-key", {loc.t("Size", "字号")} }
                          input {
                            r#type: "range",
                            min: "10",
                            max: "36",
                            step: "0.5",
                            value: "{canvas_font_size.unwrap_or(preview.effective_font_size):.1}",
                            oninput: move |ev: FormEvent| {
                              if let Ok(sz) = ev.value().parse::<f32>() {
                                let _ = workspace.write().set_canvas_font_size(Some(sz));
                              }
                            },
                          }
                          Button {
                            variant: if canvas_font_size.is_none() { ButtonVariant::Secondary } else { ButtonVariant::Ghost },
                            size: ButtonSize::Xs,
                            title: loc.t("Reset to adaptive readability sizing", "恢复自适应可读字号"),
                            onclick: move |_| {
                              let _ = workspace.write().set_canvas_font_size(None);
                            },
                            if canvas_font_size.is_some() {
                              {loc.t("Auto", "自动")}
                            } else {
                              {loc.t("Auto ✓", "自动 ✓")}
                            }
                          }
                        }
                        div {
                          class: "studio-kv",
                          span { class: "studio-kv-key", {loc.t("Font / Floor", "字号 / 下限")} }
                          span { class: "studio-kv-val", "{preview.effective_font_size:.1} / {min_font_floor:.1} px" }
                        }
                      }

                      div {
                        class: "studio-section",
                        div { class: "studio-section-title", {loc.t("Overrides Isolation", "手工微调隔离")} }
                        div {
                          class: "studio-kv",
                          span { class: "studio-kv-key", {loc.t("Active Overrides", "已存覆盖项")} }
                          span { class: "studio-kv-val", "{overrides_count}" }
                        }
                        p {
                          class: "text-xs text-muted-foreground",
                          style: "margin: 0; line-height: 1.45;",
                          {loc.t("Callout drags and viewport saves only write to `overrides` so AI Agent edits to `card` hot-reload cleanly.", "气泡拖拽与视角保存仅写入 `overrides` 层，AI Agent 更新 `card` 语义层时热重载不丢失手工精修。")}
                        }
                        if overrides_count > 0 {
                          Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Xs,
                            onclick: move |_| {
                              match workspace.write().reset_overrides() {
                                Ok(()) => push_notice(
                                  loc.t("Overrides Cleared", "已清空覆盖"),
                                  loc.t("Restored automatic card layout.", "已恢复卡片自动布局。").to_owned(),
                                  NoticeLevel::Info,
                                ),
                                Err(err) => push_notice(loc.t("Reset Failed", "重置失败"), err, NoticeLevel::Error),
                              }
                            },
                            {loc.t("Reset All Overrides", "重置全部微调")}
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
                            {loc.t("All 24 Gates Passed", "全部 24 项门禁通过")}
                          } else if loc == UiLocale::Zh {
                            "{report.error_count} 错误 · {report.warning_count} 警告"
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
                                  loc.t("Auto-Fixed", "已自动修复"),
                                  if loc == UiLocale::Zh {
                                    format!("已应用 {} 项无损安全修复。", res.actions.len())
                                  } else {
                                    format!("Applied {} lossless fix(es).", res.actions.len())
                                  },
                                  NoticeLevel::Success,
                                ),
                                Err(err) => push_notice(loc.t("Fix Failed", "自动修复失败"), err, NoticeLevel::Error),
                              }
                            },
                            {format!("{} ({fixable_count})", loc.t("Auto-Fix", "一键修复"))}
                          }
                        }
                      }

                      if report.diagnostics.is_empty() {
                        div {
                          class: "studio-section",
                          span {
                            class: "text-xs text-muted-foreground",
                            {loc.t("Zero syntax hygiene, anchor, placeholder, contrast, collision, or pure-vector SVG invariant issues detected.", "未检测到语法卫生、歧义锚点、占位符、对比度、标注碰撞或纯矢量 SVG 不变量问题。")}
                          }
                        }
                      } else {
                        for (idx, diag) in report.diagnostics.iter().enumerate() {
                          {
                            let located_line = diag_lines.get(idx).copied().flatten();
                            let is_err = diag.severity == DiagnosticSeverity::Error;
                            let code_str = diag.code.as_str();
                            let explain_summary =
                              explain_diagnostic_code(code_str).map(|info| info.summary);
                            let msg = diag.message.clone();
                            let suggestion = diag.suggestion.clone();
                            let diag_loc = diag
                              .path
                              .clone()
                              .or_else(|| located_line.map(|l| format!("line {l}")))
                              .unwrap_or_else(|| "document".to_owned());
                            rsx! {
                              button {
                                key: "diag-{idx}",
                                r#type: "button",
                                class: "studio-diag-card",
                                onclick: move |_| {
                                  if let Some(line_no) = located_line {
                                    focus_source_line.set(Some(line_no));
                                    left_mode.set("source".to_owned());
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
                                  span { class: "text-muted-foreground", "{diag_loc}" }
                                }
                                div { class: "studio-diag-msg", "{msg}" }
                                if let Some(ref hint) = suggestion {
                                  div { class: "studio-diag-hint", "{hint}" }
                                }
                                if let Some(summary) = explain_summary {
                                  div { class: "studio-diag-explain", "{summary}" }
                                }
                              }
                            }
                          }
                        }
                      }
                    }
                  }

                  TabsContent {
                    value: "export".to_owned(),
                    div {
                      class: "studio-pane-scroll",
                      "data-testid": "studio-export-panel",
                      div {
                        class: "studio-section",
                        div { class: "studio-section-title", {loc.t("Clipboard (Zero ImageIO)", "剪贴板（纯 Rust 零 ImageIO）")} }
                        Button {
                          variant: ButtonVariant::Primary,
                          size: ButtonSize::Sm,
                          onclick: move |_| {
                            let res = workspace
                              .write()
                              .render_current_pixmap(2.0)
                              .and_then(|pix| clipboard::copy_rendered_png(&pix));
                            match res {
                              Ok((w, h)) => push_notice(
                                loc.t("Copied 2× PNG", "已复制 2× PNG"),
                                if loc == UiLocale::Zh {
                                  format!("已将 {w}×{h} 透明 PNG 直接写入系统剪贴板。")
                                } else {
                                  format!("Wrote {w}×{h} PNG directly to OS clipboard.")
                                },
                                NoticeLevel::Success,
                              ),
                              Err(err) => push_notice(loc.t("Copy PNG Failed", "复制 PNG 失败"), err, NoticeLevel::Error),
                            }
                          },
                          {loc.t("Copy 2× Transparent PNG", "复制 2× 透明 PNG")}
                        }
                        div {
                          class: "flex items-center gap-1.5",
                          Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Xs,
                            onclick: move |_| {
                              let svg = workspace.read().preview.svg.clone();
                              match clipboard::copy_text(&svg) {
                                Ok(()) => push_notice(
                                  loc.t("Copied SVG", "已复制 SVG"),
                                  loc.t("Copied pure zero-<foreignObject> SVG.", "已复制纯矢量零 foreignObject SVG。").to_owned(),
                                  NoticeLevel::Info,
                                ),
                                Err(err) => push_notice(loc.t("Copy SVG Failed", "复制 SVG 失败"), err, NoticeLevel::Error),
                              }
                            },
                            {loc.t("Copy SVG", "复制 SVG")}
                          }
                          Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Xs,
                            onclick: move |_| {
                              let ir = workspace.read().raw_source.clone();
                              match clipboard::copy_text(&ir) {
                                Ok(()) => push_notice(
                                  loc.t("Copied IR", "已复制 IR"),
                                  loc.t("Copied declarative IR source.", "已复制声明式 IR 源码。").to_owned(),
                                  NoticeLevel::Info,
                                ),
                                Err(err) => push_notice(loc.t("Copy IR Failed", "复制 IR 失败"), err, NoticeLevel::Error),
                              }
                            },
                            {loc.t("Copy IR", "复制 IR")}
                          }
                        }
                      }

                      div {
                        class: "studio-section",
                        div {
                          class: "studio-section-title",
                          {loc.t("Deliverables (Pure Rust · Cmd/Ctrl E)", "多端静态交付（纯 Rust · ⌘E）")}
                        }
                        for fmt in [
                          StudioExportFormat::Svg,
                          StudioExportFormat::Png2x,
                          StudioExportFormat::Png3x,
                          StudioExportFormat::VectorPdf,
                          StudioExportFormat::Pptx,
                          StudioExportFormat::HtmlPlayer,
                          StudioExportFormat::HtmlPlayerEmbed,
                        ] {
                          {
                            let slug_for_btn = doc_slug.clone();
                            let active_exp = exporting_format();
                            let is_loading = active_exp == Some(fmt);
                            let fmt_label = loc.export_format_label(fmt);
                            rsx! {
                              Button {
                                key: "exp-{fmt.extension()}-{fmt.label()}",
                                variant: ButtonVariant::Outline,
                                size: ButtonSize::Sm,
                                loading: is_loading,
                                disabled: active_exp.is_some() && !is_loading,
                                onclick: move |_| {
                                  if let Some(target) = rfd::FileDialog::new()
                                    .set_file_name(fmt.default_filename(&slug_for_btn))
                                    .add_filter(fmt.label(), &[fmt.extension()])
                                    .save_file()
                                  {
                                    start_async_export(fmt, target);
                                  }
                                },
                                "{fmt_label}"
                              }
                            }
                          }
                        }
                      }

                      div {
                        class: "studio-section",
                        div { class: "studio-section-title", {loc.t("Transparent Video Overlay", "透明通道视频动画")} }
                        if preview.step_count <= 1 {
                          span {
                            class: "text-xs text-muted-foreground",
                            {loc.t("Single-step card: exports a static transparent clip. Use a multi-step 'sequence' card for Magic Move animations.", "当前为单步卡片，导出静止透明片段；切换多步分镜卡片可导出 Magic Move 动画。")}
                          }
                        }
                        {
                          let slug_asvg = doc_slug.clone();
                          let slug_apng = doc_slug.clone();
                          let slug_seq = doc_slug.clone();
                          let slug_webm = doc_slug.clone();
                          let slug_mov = doc_slug.clone();
                          let active_exp = exporting_format();
                          let asvg_loading = active_exp == Some(StudioExportFormat::AnimatedSvg);
                          let apng_loading = active_exp == Some(StudioExportFormat::VideoApng);
                          let seq_loading = active_exp == Some(StudioExportFormat::VideoPngSeq);
                          let webm_loading = active_exp == Some(StudioExportFormat::VideoWebmAlpha);
                          let mov_loading = active_exp == Some(StudioExportFormat::VideoProresAlpha);
                          rsx! {
                            Button {
                              variant: ButtonVariant::Outline,
                              size: ButtonSize::Sm,
                              loading: asvg_loading,
                              disabled: active_exp.is_some() && !asvg_loading,
                              onclick: move |_| {
                                if let Some(target) = rfd::FileDialog::new()
                                  .set_file_name(StudioExportFormat::AnimatedSvg.default_filename(&slug_asvg))
                                  .add_filter("Animated SVG", &["svg"])
                                  .save_file()
                                {
                                  start_async_export(StudioExportFormat::AnimatedSvg, target);
                                }
                              },
                              "{loc.export_format_label(StudioExportFormat::AnimatedSvg)}"
                            }
                            Button {
                              variant: ButtonVariant::Outline,
                              size: ButtonSize::Sm,
                              loading: apng_loading,
                              disabled: active_exp.is_some() && !apng_loading,
                              onclick: move |_| {
                                if let Some(target) = rfd::FileDialog::new()
                                  .set_file_name(StudioExportFormat::VideoApng.default_filename(&slug_apng))
                                  .add_filter("Transparent APNG", &["apng", "png"])
                                  .save_file()
                                {
                                  start_async_export(StudioExportFormat::VideoApng, target);
                                }
                              },
                              "{loc.export_format_label(StudioExportFormat::VideoApng)}"
                            }
                            Button {
                              variant: ButtonVariant::Outline,
                              size: ButtonSize::Sm,
                              loading: seq_loading,
                              disabled: active_exp.is_some() && !seq_loading,
                              onclick: move |_| {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                  let out_dir = dir.join(StudioExportFormat::VideoPngSeq.default_filename(&slug_seq));
                                  start_async_export(StudioExportFormat::VideoPngSeq, out_dir);
                                }
                              },
                              "{loc.export_format_label(StudioExportFormat::VideoPngSeq)}"
                            }
                            Button {
                              variant: ButtonVariant::Outline,
                              size: ButtonSize::Sm,
                              loading: webm_loading,
                              disabled: !has_ffmpeg || (active_exp.is_some() && !webm_loading),
                              onclick: move |_| {
                                if let Some(target) = rfd::FileDialog::new()
                                  .set_file_name(StudioExportFormat::VideoWebmAlpha.default_filename(&slug_webm))
                                  .add_filter("WebM VP9 Alpha", &["webm"])
                                  .save_file()
                                {
                                  start_async_export(StudioExportFormat::VideoWebmAlpha, target);
                                }
                              },
                              if has_ffmpeg {
                                "{loc.export_format_label(StudioExportFormat::VideoWebmAlpha)}"
                              } else {
                                {loc.t("WebM Alpha (requires ffmpeg)", "WebM Alpha（需安装 ffmpeg）")}
                              }
                            }
                            Button {
                              variant: ButtonVariant::Outline,
                              size: ButtonSize::Sm,
                              loading: mov_loading,
                              disabled: !has_ffmpeg || (active_exp.is_some() && !mov_loading),
                              onclick: move |_| {
                                if let Some(target) = rfd::FileDialog::new()
                                  .set_file_name(StudioExportFormat::VideoProresAlpha.default_filename(&slug_mov))
                                  .add_filter("ProRes 4444 Alpha", &["mov"])
                                  .save_file()
                                {
                                  start_async_export(StudioExportFormat::VideoProresAlpha, target);
                                }
                              },
                              if has_ffmpeg {
                                "{loc.export_format_label(StudioExportFormat::VideoProresAlpha)}"
                              } else {
                                {loc.t("ProRes 4444 (requires ffmpeg)", "ProRes 4444（需安装 ffmpeg）")}
                              }
                            }
                          }
                        }
                      }

                      div {
                        class: "studio-section",
                        div {
                          class: "studio-section-title",
                          {loc.t("Narration & Subtitles (Zero-Dep)", "旁白字幕与 TTS 清单（纯 Rust）")}
                        }
                        if !is_sequence_card || narration_count == 0 {
                          span {
                            class: "text-xs text-muted-foreground",
                            if !is_sequence_card {
                              {loc.t("Available on multi-step 'sequence' cards with step narration scripts.", "仅支持多步分镜（sequence）卡片导出旁白字幕与配音清单。")}
                            } else {
                              {loc.t("Add narration text to any step in the Visual editor to export .srt subtitles and TTS JSON.", "在左侧可视化编辑器为任意步骤填写旁白后，即可零依赖导出 .srt 字幕与 TTS 清单。")}
                            }
                          }
                        }
                        {
                          let slug_srt = doc_slug.clone();
                          let slug_tts = doc_slug.clone();
                          let active_exp = exporting_format();
                          let srt_loading = active_exp == Some(StudioExportFormat::SubtitlesSrt);
                          let tts_loading = active_exp == Some(StudioExportFormat::TtsManifestJson);
                          let can_export_vo = is_sequence_card && narration_count > 0;
                          rsx! {
                            Button {
                              variant: ButtonVariant::Outline,
                              size: ButtonSize::Sm,
                              loading: srt_loading,
                              disabled: !can_export_vo || (active_exp.is_some() && !srt_loading),
                              onclick: move |_| {
                                if let Some(target) = rfd::FileDialog::new()
                                  .set_file_name(StudioExportFormat::SubtitlesSrt.default_filename(&slug_srt))
                                  .add_filter("SubRip Subtitles", &["srt"])
                                  .save_file()
                                {
                                  start_async_export(StudioExportFormat::SubtitlesSrt, target);
                                }
                              },
                              "{loc.export_format_label(StudioExportFormat::SubtitlesSrt)}"
                            }
                            Button {
                              variant: ButtonVariant::Outline,
                              size: ButtonSize::Sm,
                              loading: tts_loading,
                              disabled: !can_export_vo || (active_exp.is_some() && !tts_loading),
                              onclick: move |_| {
                                if let Some(target) = rfd::FileDialog::new()
                                  .set_file_name(StudioExportFormat::TtsManifestJson.default_filename(&slug_tts))
                                  .add_filter("TTS Manifest JSON", &["json"])
                                  .save_file()
                                {
                                  start_async_export(StudioExportFormat::TtsManifestJson, target);
                                }
                              },
                              "{loc.export_format_label(StudioExportFormat::TtsManifestJson)}"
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
          class: "studio-status-group min-w-0",
          span { class: "studio-status-path", title: "{file_path_str}", "{file_path_str}" }
          span { {format!("{}: {overrides_count}", loc.t("overrides", "覆盖"))} }
        }
        div {
          class: "studio-status-group shrink-0",
          span { {format!("{}: {active_code_font}", loc.t("font", "字体"))} }
          span {
            {format!("{}: {}  {}: {}", loc.t("errors", "错误"), report.error_count, loc.t("warnings", "警告"), report.warning_count)}
          }
          span {
            if watcher_active() {
              {loc.t("watcher: event-driven", "监听: 事件驱动")}
            } else {
              {loc.t("watcher: idle", "监听: 空闲")}
            }
          }
        }
      }
    }

    // Drag-and-drop visual banner mounted outside ResizablePanelGroup (`overflow-hidden`).
    if is_file_drag_over() {
      div {
        class: "studio-drop-overlay",
        "data-testid": "studio-drop-overlay",
        div {
          class: "studio-drop-overlay-card",
          span {
            class: "studio-drop-overlay-title",
            {loc.t("Drop file to open or import", "拖放文件以打开或导入")}
          }
          span {
            class: "studio-drop-overlay-hint",
            {loc.t("Supports .codecard.yaml / .json IR or any source file (.rs, .ts, .py, .go, ...)", "支持 .codecard.yaml / .json 文件或任意源码文件 (.rs, .ts, .py, .go, ...)")}
          }
        }
      }
    }

    // Floating Context Menu mounted strictly OUTSIDE ResizablePanelGroup (`overflow-hidden`)
    // and OUTSIDE the CSS Transform canvas container!
    if let Some(ref menu) = cur_ctx_menu {
      {
        let left_px = menu.client_x.max(8.0);
        let top_px = menu.client_y.max(8.0);
        let menu_target = menu.target.clone();
        rsx! {
          div {
            class: "studio-context-backdrop",
            onclick: move |_| context_menu.set(None),
            oncontextmenu: move |e: MouseEvent| {
              e.prevent_default();
              context_menu.set(None);
            },
          }
          div {
            class: "studio-context-menu",
            "data-testid": "studio-context-menu",
            style: "left: {left_px:.0}px; top: {top_px:.0}px;",
            if let Some(ref target) = menu_target {
              {
                let t_kind = target.kind;
                let t_id = target.id.clone();
                let t_id_below = t_id.clone();
                let t_id_right = t_id.clone();
                let t_id_reset = t_id.clone();
                let t_id_delete = t_id.clone();
                rsx! {
                  div { class: "studio-context-label", {format!("{}: {t_id}", loc.t("Callout", "气泡"))} }
                  if t_kind == CalloutEntityKind::Annotation {
                    button {
                      r#type: "button",
                      class: "studio-context-item",
                      onclick: move |_| {
                        let _ = workspace.write().set_annotation_placement(&t_id_below, Some(AnnotationPlacement::Below));
                        context_menu.set(None);
                      },
                      {loc.t("Place Below Line", "置于代码行下方")}
                    }
                    button {
                      r#type: "button",
                      class: "studio-context-item",
                      onclick: move |_| {
                        let _ = workspace.write().set_annotation_placement(&t_id_right, Some(AnnotationPlacement::Right));
                        context_menu.set(None);
                      },
                      {loc.t("Place in Right Margin", "置于右侧留白")}
                    }
                    button {
                      r#type: "button",
                      class: "studio-context-item",
                      "data-testid": "studio-ctx-delete-ann",
                      onclick: move |_| {
                        let _ = workspace.write().remove_annotation_by_id(&t_id_delete);
                        selected_callout.set(None);
                        context_menu.set(None);
                      },
                      {loc.t("Delete Annotation", "删除此标注")}
                    }
                  }
                  button {
                    r#type: "button",
                    class: "studio-context-item",
                    onclick: move |_| {
                      let _ = workspace.write().reset_callout_override(t_kind, &t_id_reset);
                      context_menu.set(None);
                    },
                    {loc.t("Reset Callout Offset", "重置气泡偏移")}
                  }
                  div { class: "studio-context-sep" }
                }
              }
            }
            button {
              r#type: "button",
              class: "studio-context-item",
              onclick: move |_| {
                fit_stage_camera();
                context_menu.set(None);
              },
              {loc.t("Fit Canvas to Stage", "画布适配窗口")}
            }
            button {
              r#type: "button",
              class: "studio-context-item",
              onclick: move |_| {
                center_100_camera();
                context_menu.set(None);
              },
              {loc.t("Zoom to 100%", "缩放到 100%")}
            }
            if overrides_count > 0 {
              div { class: "studio-context-sep" }
              button {
                r#type: "button",
                class: "studio-context-item",
                onclick: move |_| {
                  let _ = workspace.write().reset_overrides();
                  context_menu.set(None);
                },
                {loc.t("Reset All Overrides", "重置全部微调")}
              }
            }
          }
        }
      }
    }

    // Preferences modal mounted strictly OUTSIDE ResizablePanelGroup (`overflow-hidden`)
    // and OUTSIDE the CSS Transform canvas container!
    if settings_open() {
      {
        let follow_card_label = if loc == UiLocale::Zh {
          format!("跟随卡片字体 ({active_code_font})")
        } else {
          format!("Follow Card Font ({active_code_font})")
        };
        let editor_font_selected = cur_editor_font_override.clone().unwrap_or_default();
        let preview_sample = if loc == UiLocale::Zh {
          "fn render_card(size: u16) -> Result<Svg> {\n  // 中英文等宽对齐预览 · 可视化 & IR 源码\n  Ok(layout_and_paint(size)?)\n}"
        } else {
          "fn render_card(size: u16) -> Result<Svg> {\n  // Live Visual & IR font · 中英对齐预览\n  Ok(layout_and_paint(size)?)\n}"
        };
        let preview_code_html = highlight::highlight_code_html(
          preview_sample,
          "rust",
          theme_preset_enum,
          dark_chrome(),
          2,
          &[(1, 1)],
        );
        let preview_gutter_html = highlight::code_gutter_html(preview_sample, 1, &[(1, 1)]);
        let config_path_hint = UserConfig::default_path()
          .map(|p| p.display().to_string())
          .unwrap_or_else(|| "~/.config/codecard/config.yaml".to_owned());
        let editor_is_custom = cur_editor_font_override.is_some()
          || cur_editor_font_size != DEFAULT_EDITOR_FONT_SIZE;
        rsx! {
          div {
            class: "studio-modal-backdrop",
            style: "{editor_typography_vars}",
            "data-testid": "studio-settings-backdrop",
            onclick: move |_| settings_open.set(false),
            div {
              class: "studio-modal-card",
              role: "dialog",
              "aria-modal": "true",
              "aria-label": loc.t("Studio Settings", "设置"),
              "data-testid": "studio-settings-modal",
              onclick: move |ev: MouseEvent| ev.stop_propagation(),

              div {
                class: "studio-modal-header",
                div {
                  class: "studio-modal-heading",
                  span { class: "studio-modal-title", {loc.t("Preferences", "偏好设置")} }
                  span {
                    class: "studio-modal-subtitle",
                    {loc.t(
                      "Customize Visual & IR code editor typography and interface defaults.",
                      "自定义可视化代码区与 IR 源码编辑器的字体、字号及界面默认项。",
                    )}
                  }
                }
                button {
                  r#type: "button",
                  class: "studio-icon-btn",
                  "data-testid": "studio-settings-close",
                  "aria-label": loc.t("Close settings", "关闭设置"),
                  onclick: move |_| settings_open.set(false),
                  svg {
                    width: "15",
                    height: "15",
                    view_box: "0 0 24 24",
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "2",
                    stroke_linecap: "round",
                    stroke_linejoin: "round",
                    "aria-hidden": "true",
                    path { d: "M18 6 6 18" }
                    path { d: "m6 6 12 12" }
                  }
                }
              }

              div {
                class: "studio-modal-body",
                div {
                  class: "studio-section",
                  div {
                    class: "studio-section-title",
                    {loc.t("Code Editors (Visual & IR Source)", "代码编辑器（可视化代码 & IR 源码）")}
                  }
                  div {
                    class: "studio-kv",
                    span { class: "studio-kv-key", {loc.t("Editor Font", "编辑器字体")} }
                    div {
                      class: "studio-kv-control",
                      NativeSelect {
                        size: NativeSelectSize::Sm,
                        "data-testid": "studio-editor-font-select",
                        "aria-label": loc.t("Editor code font family", "编辑器代码字体"),
                        on_value_change: move |val: String| {
                          let next = if val.is_empty() { None } else { Some(val) };
                          update_editor_font_family(next);
                        },
                        NativeSelectOption {
                          value: "".to_owned(),
                          selected: editor_font_selected.is_empty(),
                          "{follow_card_label}"
                        }
                        for font_name in &available_code_fonts {
                          NativeSelectOption {
                            key: "ed-font-{font_name}",
                            value: font_name.clone(),
                            selected: !editor_font_selected.is_empty()
                              && editor_font_selected.eq_ignore_ascii_case(font_name),
                            "{font_name}"
                          }
                        }
                      }
                    }
                  }
                  div {
                    class: "studio-font-actions",
                    Button {
                      variant: ButtonVariant::Outline,
                      size: ButtonSize::Xs,
                      "data-testid": "studio-load-editor-font-btn",
                      onclick: move |_| {
                        if let Some(path) = rfd::FileDialog::new()
                          .add_filter("Monospace Fonts", &["ttf", "otf", "ttc", "otc"])
                          .pick_file()
                        {
                          match workspace.write().load_font_file_for_editor(&path) {
                            Ok(family) => {
                              editor_font_family.set(Some(family.clone()));
                              if !cfg!(test) {
                                let mut cfg = UserConfig::load_default().unwrap_or_default();
                                cfg.editor_font_family = Some(family.clone());
                                if !cfg.font_files.contains(&path) {
                                  cfg.font_files.push(path.clone());
                                }
                                let _ = cfg.save_default();
                              }
                              push_notice(
                                loc.t("Editor Font Loaded", "已加载编辑器字体"),
                                if loc == UiLocale::Zh {
                                  format!("已为编辑器应用「{family}」（不影响当前卡片 IR）。")
                                } else {
                                  format!("Applied '{family}' to editors (card IR unchanged).")
                                },
                                NoticeLevel::Success,
                              );
                            }
                            Err(err) => push_notice(
                              loc.t("Font Load Failed", "字体加载失败"),
                              err,
                              NoticeLevel::Error,
                            ),
                          }
                        }
                      },
                      {loc.t("+ Load .ttf/.otf for Editor", "+ 加载编辑器字体文件")}
                    }
                    if editor_is_custom {
                      Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Xs,
                        "data-testid": "studio-reset-editor-font-btn",
                        onclick: move |_| reset_editor_typography(),
                        {loc.t("Reset Editor Defaults", "恢复编辑器默认")}
                      }
                    }
                  }

                  div {
                    class: "studio-slider-row",
                    "data-testid": "studio-editor-font-size-control",
                    span { class: "studio-kv-key", {loc.t("Font Size", "字体大小")} }
                    input {
                      r#type: "range",
                      min: "{MIN_EDITOR_FONT_SIZE}",
                      max: "{MAX_EDITOR_FONT_SIZE}",
                      step: "1",
                      value: "{cur_editor_font_size}",
                      "aria-label": loc.t("Editor font size", "编辑器字体大小"),
                      oninput: move |ev: FormEvent| {
                        if let Ok(sz) = ev.value().parse::<u16>() {
                          update_editor_font_size(sz);
                        }
                      },
                    }
                    div {
                      class: "studio-size-stepper",
                      Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Xs,
                        disabled: cur_editor_font_size <= MIN_EDITOR_FONT_SIZE,
                        "aria-label": loc.t("Decrease editor font size", "减小编辑器字号"),
                        onclick: move |_| {
                          update_editor_font_size(cur_editor_font_size.saturating_sub(1));
                        },
                        "−"
                      }
                      span {
                        class: "studio-size-readout",
                        "data-testid": "studio-editor-font-size-readout",
                        "{cur_editor_font_size} px"
                      }
                      Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Xs,
                        disabled: cur_editor_font_size >= MAX_EDITOR_FONT_SIZE,
                        "aria-label": loc.t("Increase editor font size", "增大编辑器字号"),
                        onclick: move |_| {
                          update_editor_font_size(cur_editor_font_size.saturating_add(1));
                        },
                        "+"
                      }
                    }
                  }

                  div {
                    class: "studio-settings-preview",
                    "data-testid": "studio-editor-font-preview",
                    div {
                      class: "studio-settings-preview-inner",
                      pre {
                        class: "studio-settings-preview-gutter",
                        "aria-hidden": "true",
                        dangerous_inner_html: "{preview_gutter_html}",
                      }
                      pre {
                        class: "studio-settings-preview-code",
                        code { dangerous_inner_html: "{preview_code_html}" }
                      }
                    }
                  }
                }

                div {
                  class: "studio-section",
                  div {
                    class: "studio-section-title",
                    {loc.t("Interface & Card Defaults", "界面与卡片全局默认")}
                  }
                  div {
                    class: "studio-kv",
                    span { class: "studio-kv-key", {loc.t("Default Card Font", "默认卡片字体")} }
                    div {
                      class: "studio-kv-control",
                      NativeSelect {
                        size: NativeSelectSize::Sm,
                        "data-testid": "studio-default-card-font-select",
                        "aria-label": loc.t("Default card code font", "全局默认卡片代码字体"),
                        on_value_change: move |val: String| {
                          let next = if val.is_empty() { None } else { Some(val) };
                          match workspace.write().set_default_card_font_family(next) {
                            Ok((family, _)) => push_notice(
                              loc.t("Default Card Font Updated", "已更新默认卡片字体"),
                              if loc == UiLocale::Zh {
                                format!("全局默认卡片字体已设为「{family}」。")
                              } else {
                                format!("Global default card font set to '{family}'.")
                              },
                              NoticeLevel::Success,
                            ),
                            Err(err) => push_notice(
                              loc.t("Font Update Failed", "更新字体失败"),
                              err,
                              NoticeLevel::Error,
                            ),
                          }
                        },
                        NativeSelectOption {
                          value: "".to_owned(),
                          selected: user_default_card_font.is_empty(),
                          {loc.t("Built-in (JetBrains Mono)", "内置默认 (JetBrains Mono)")}
                        }
                        for font_name in &available_code_fonts {
                          NativeSelectOption {
                            key: "def-card-font-{font_name}",
                            value: font_name.clone(),
                            selected: !user_default_card_font.is_empty()
                              && user_default_card_font.eq_ignore_ascii_case(font_name),
                            "{font_name}"
                          }
                        }
                      }
                    }
                  }
                  div {
                    class: "studio-kv",
                    span { class: "studio-kv-key", {loc.t("UI Language", "界面语言")} }
                    div {
                      class: "studio-seg-group",
                      button {
                        r#type: "button",
                        class: "studio-seg-btn",
                        "data-active": if loc == UiLocale::Zh { "true" } else { "false" },
                        onclick: move |_| {
                          locale.set(UiLocale::Zh);
                          if !cfg!(test) {
                            let mut cfg = UserConfig::load_default().unwrap_or_default();
                            cfg.locale = Some(UiLocale::Zh.id().to_owned());
                            let _ = cfg.save_default();
                          }
                        },
                        "简体中文"
                      }
                      button {
                        r#type: "button",
                        class: "studio-seg-btn",
                        "data-active": if loc == UiLocale::En { "true" } else { "false" },
                        onclick: move |_| {
                          locale.set(UiLocale::En);
                          if !cfg!(test) {
                            let mut cfg = UserConfig::load_default().unwrap_or_default();
                            cfg.locale = Some(UiLocale::En.id().to_owned());
                            let _ = cfg.save_default();
                          }
                        },
                        "English"
                      }
                    }
                  }
                  div {
                    class: "studio-kv",
                    span { class: "studio-kv-key", {loc.t("Appearance", "界面外观")} }
                    div {
                      class: "studio-seg-group",
                      button {
                        r#type: "button",
                        class: "studio-seg-btn",
                        "data-active": if dark_chrome() { "true" } else { "false" },
                        onclick: move |_| dark_chrome.set(true),
                        {loc.t("Dark", "深色")}
                      }
                      button {
                        r#type: "button",
                        class: "studio-seg-btn",
                        "data-active": if !dark_chrome() { "true" } else { "false" },
                        onclick: move |_| dark_chrome.set(false),
                        {loc.t("Light", "浅色")}
                      }
                    }
                  }
                  p {
                    class: "text-xs text-muted-foreground",
                    style: "margin: 0; line-height: 1.45;",
                    {loc.t(
                      "Changes apply live and save automatically. Per-card font overrides remain in the right-hand Design panel.",
                      "修改实时生效并自动保存；单张卡片的独立导出字体仍可在右侧「设计」面板中调整。",
                    )}
                  }
                }
              }

              div {
                class: "studio-modal-footer",
                span {
                  class: "studio-modal-path",
                  title: "{config_path_hint}",
                  "{config_path_hint}"
                }
                div {
                  class: "studio-modal-actions",
                  Button {
                    variant: ButtonVariant::Primary,
                    size: ButtonSize::Xs,
                    onclick: move |_| settings_open.set(false),
                    {loc.t("Done", "完成")}
                  }
                }
              }
            }
          }
        }
      }
    }

    // Git Commit / PR Storyboard Import modal mounted strictly OUTSIDE ResizablePanelGroup
    // (`overflow-hidden`) and OUTSIDE the CSS Transform canvas container (zero backdrop-filter).
    if git_import_open() {
      {
        let cur_git_path = git_import_path();
        let cur_git_range = git_import_range();
        let cur_multi_file = git_import_multi_file();
        let cur_max_steps = git_import_max_steps();
        rsx! {
          div {
            class: "studio-modal-backdrop",
            "data-testid": "studio-git-import-backdrop",
            onclick: move |_| git_import_open.set(false),
            div {
              class: "studio-modal-card",
              role: "dialog",
              "aria-modal": "true",
              "aria-label": loc.t("Import Git Commit / PR Storyboard", "导入 Git 提交 / PR 故事板"),
              "data-testid": "studio-git-import-modal",
              onclick: move |ev: MouseEvent| ev.stop_propagation(),

              div {
                class: "studio-modal-header",
                div {
                  class: "studio-modal-heading",
                  span {
                    class: "studio-modal-title",
                    {loc.t("Import Git Commit / Diff", "导入 Git 提交 / Diff")}
                  }
                  span {
                    class: "studio-modal-subtitle",
                    {loc.t(
                      "Extract a real Git diff or multi-file PR storyboard (Cover + IDE Tabs + focused hunks). Supports atomic Undo.",
                      "从本地仓库提取真实 Git Diff 或跨文件 PR 故事板（封面 + IDE 多标签 + 聚焦变更），支持一键撤销。",
                    )}
                  }
                }
                button {
                  r#type: "button",
                  class: "studio-icon-btn",
                  "data-testid": "studio-git-import-close",
                  "aria-label": loc.t("Close Git import dialog", "关闭 Git 导入弹窗"),
                  onclick: move |_| git_import_open.set(false),
                  svg {
                    width: "15",
                    height: "15",
                    view_box: "0 0 24 24",
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "2",
                    stroke_linecap: "round",
                    stroke_linejoin: "round",
                    "aria-hidden": "true",
                    path { d: "M18 6 6 18" }
                    path { d: "m6 6 12 12" }
                  }
                }
              }

              div {
                class: "studio-modal-body",
                div {
                  class: "studio-section",
                  div {
                    class: "studio-section-title",
                    {loc.t("Repository or File", "仓库目录或单文件路径")}
                  }
                  label {
                    class: "studio-form-field",
                    span {
                      class: "studio-form-label",
                      {loc.t("Local Path", "本地路径")}
                    }
                    input {
                      class: "studio-form-input",
                      "data-testid": "studio-git-path-input",
                      r#type: "text",
                      placeholder: loc.t("/path/to/git/repo", "/path/to/git/repo"),
                      value: "{cur_git_path}",
                      oninput: move |ev: FormEvent| git_import_path.set(ev.value()),
                    }
                  }
                  div {
                    class: "studio-font-actions",
                    Button {
                      variant: ButtonVariant::Outline,
                      size: ButtonSize::Xs,
                      onclick: move |_| {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                          git_import_path.set(dir.display().to_string());
                        }
                      },
                      {loc.t("Choose Repo Folder…", "选择仓库目录…")}
                    }
                    Button {
                      variant: ButtonVariant::Ghost,
                      size: ButtonSize::Xs,
                      onclick: move |_| {
                        if let Some(file) = rfd::FileDialog::new().pick_file() {
                          git_import_path.set(file.display().to_string());
                        }
                      },
                      {loc.t("Choose Single File…", "选择单个文件…")}
                    }
                  }
                }

                div {
                  class: "studio-section",
                  div {
                    class: "studio-section-title",
                    {loc.t("Commit Range & Storyboard Mode", "提交范围与故事板模式")}
                  }
                  label {
                    class: "studio-form-field",
                    span {
                      class: "studio-form-label",
                      {loc.t("Git Range / Ref", "Git 范围或提交引用")}
                    }
                    input {
                      class: "studio-form-input",
                      "data-testid": "studio-git-range-input",
                      r#type: "text",
                      placeholder: "HEAD~1..HEAD / HEAD / STAGED / WORKTREE",
                      value: "{cur_git_range}",
                      oninput: move |ev: FormEvent| git_import_range.set(ev.value()),
                    }
                  }
                  div {
                    class: "studio-font-actions",
                    for preset_ref in ["HEAD~1..HEAD", "HEAD", "STAGED", "WORKTREE"] {
                      Button {
                        key: "git-ref-{preset_ref}",
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Xs,
                        onclick: move |_| git_import_range.set(preset_ref.to_owned()),
                        "{preset_ref}"
                      }
                    }
                  }
                  div {
                    class: "studio-kv",
                    span { class: "studio-kv-key", {loc.t("Mode", "模式")} }
                    div {
                      class: "studio-seg-group",
                      "data-testid": "studio-git-mode-toggle",
                      button {
                        r#type: "button",
                        class: "studio-seg-btn",
                        "data-active": if cur_multi_file { "true" } else { "false" },
                        onclick: move |_| git_import_multi_file.set(true),
                        {loc.t("Multi-File Storyboard", "跨文件故事板")}
                      }
                      button {
                        r#type: "button",
                        class: "studio-seg-btn",
                        "data-active": if !cur_multi_file { "true" } else { "false" },
                        onclick: move |_| git_import_multi_file.set(false),
                        {loc.t("Single Diff", "单文件 Diff")}
                      }
                    }
                  }
                  if cur_multi_file {
                    div {
                      class: "studio-kv",
                      span { class: "studio-kv-key", {loc.t("Max Steps", "最大步数")} }
                      div {
                        class: "studio-size-stepper",
                        Button {
                          variant: ButtonVariant::Outline,
                          size: ButtonSize::Xs,
                          disabled: cur_max_steps <= 2,
                          onclick: move |_| {
                            git_import_max_steps.set(cur_max_steps.saturating_sub(1).max(2));
                          },
                          "−"
                        }
                        span {
                          class: "studio-size-readout",
                          "{cur_max_steps}"
                        }
                        Button {
                          variant: ButtonVariant::Outline,
                          size: ButtonSize::Xs,
                          disabled: cur_max_steps >= 12,
                          onclick: move |_| {
                            git_import_max_steps.set((cur_max_steps + 1).min(12));
                          },
                          "+"
                        }
                      }
                    }
                  }
                  p {
                    class: "text-xs text-muted-foreground",
                    style: "margin: 0; line-height: 1.45;",
                    {loc.t(
                      "Lockfiles and binaries are skipped automatically. Press Cmd/Ctrl+Z anytime to restore your previous card.",
                      "自动跳过锁文件与二进制资源；导入后可随时按 ⌘Z / Ctrl+Z 撤销恢复原卡片。",
                    )}
                  }
                }
              }

              div {
                class: "studio-modal-footer",
                span {
                  class: "studio-modal-path",
                  title: "{cur_git_path}",
                  "{cur_git_path}"
                }
                div {
                  class: "studio-modal-actions",
                  Button {
                    variant: ButtonVariant::Outline,
                    size: ButtonSize::Xs,
                    onclick: move |_| git_import_open.set(false),
                    {loc.t("Cancel", "取消")}
                  }
                  Button {
                    variant: ButtonVariant::Primary,
                    size: ButtonSize::Xs,
                    "data-testid": "studio-git-submit-btn",
                    onclick: move |_| {
                      let raw_path = git_import_path();
                      let target = raw_path.trim();
                      if target.is_empty() {
                        push_notice(
                          loc.t("Git Import Failed", "Git 导入失败"),
                          loc
                            .t("Please select a Git repository or file path.", "请先选择 Git 仓库目录或文件路径。")
                            .to_owned(),
                          NoticeLevel::Warning,
                        );
                        return;
                      }
                      let range = git_import_range();
                      let multi = git_import_multi_file();
                      let max_s = git_import_max_steps();
                      let res = workspace.write().import_git_in_place(
                        Path::new(target),
                        &range,
                        multi,
                        max_s,
                      );
                      match res {
                        Ok(summary) => {
                          is_playing.set(false);
                          git_import_open.set(false);
                          focus_source_line.set(None);
                          selected_callout.set(None);
                          context_menu.set(None);
                          fit_stage_camera();
                          let detail = if loc == UiLocale::Zh {
                            format!(
                              "已从 {} 提取 {}（{} 个文件，{} 步）。支持 ⌘Z 撤销。",
                              summary.range_label,
                              summary.card_kind,
                              summary.file_count,
                              summary.step_count
                            )
                          } else {
                            format!(
                              "Extracted {} from {} ({} file(s), {} step(s)). Press Cmd/Ctrl+Z to undo.",
                              summary.card_kind,
                              summary.range_label,
                              summary.file_count,
                              summary.step_count
                            )
                          };
                          push_notice(
                            loc.t("Imported Git Storyboard", "已导入 Git 故事板"),
                            detail,
                            NoticeLevel::Success,
                          );
                        }
                        Err(err) => push_notice(
                          loc.t("Git Import Failed", "Git 导入失败"),
                          err,
                          NoticeLevel::Error,
                        ),
                      }
                    },
                    {loc.t("Import", "立即导入")}
                  }
                }
              }
            }
          }
        }
      }
    }

    // Toast viewport strictly mounted OUTSIDE ResizablePanelGroup (`overflow-hidden`).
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

const CHROME_STYLE_OPTIONS: [(&str, &str, ChromeStyle); 5] = [
  ("macos", "macOS Dots", ChromeStyle::Macos),
  ("tabs", "IDE File Tabs", ChromeStyle::Tabs),
  ("minimal", "Minimal Bar", ChromeStyle::Minimal),
  ("terminal", "Terminal >_", ChromeStyle::Terminal),
  ("none", "Frameless", ChromeStyle::None),
];

const SHADOW_STYLE_OPTIONS: [(&str, &str, ShadowStyle); 3] = [
  ("layered", "Layered (PDF-Safe)", ShadowStyle::Layered),
  ("blur", "Blur (Raster)", ShadowStyle::Blur),
  ("none", "None", ShadowStyle::None),
];

const CANVAS_PRESET_OPTIONS: [(&str, &str, CanvasPreset); 8] = [
  ("auto", "Auto Fit", CanvasPreset::Auto),
  ("ppt-16x9", "PPT 16:9 (1280×720)", CanvasPreset::Ppt16x9),
  ("ppt-half", "PPT Half (640×720)", CanvasPreset::PptHalf),
  (
    "video-16x9",
    "Video 16:9 (1920×1080)",
    CanvasPreset::Video16x9,
  ),
  (
    "video-9x16",
    "Video 9:16 (1080×1920)",
    CanvasPreset::Video9x16,
  ),
  (
    "social-3x4",
    "Social 3:4 (1080×1440)",
    CanvasPreset::Social3x4,
  ),
  ("square", "Square (1080×1080)", CanvasPreset::Square),
  ("a4-print", "A4 Print (794w)", CanvasPreset::A4Print),
];

const WRAP_MODE_OPTIONS: [(&str, &str, WrapMode); 3] = [
  ("auto", "Auto Wrap", WrapMode::Auto),
  ("hard", "Hard Wrap", WrapMode::Hard),
  ("none", "No Wrap", WrapMode::None),
];

fn parse_chrome_style(raw: &str) -> Option<ChromeStyle> {
  CHROME_STYLE_OPTIONS
    .iter()
    .find(|(id, _, _)| *id == raw)
    .map(|(_, _, v)| *v)
}

fn parse_shadow_style(raw: &str) -> Option<ShadowStyle> {
  SHADOW_STYLE_OPTIONS
    .iter()
    .find(|(id, _, _)| *id == raw)
    .map(|(_, _, v)| *v)
}

fn parse_canvas_preset(raw: &str) -> Option<CanvasPreset> {
  CANVAS_PRESET_OPTIONS
    .iter()
    .find(|(id, _, _)| *id == raw)
    .map(|(_, _, v)| *v)
}

fn parse_wrap_mode(raw: &str) -> Option<WrapMode> {
  WRAP_MODE_OPTIONS
    .iter()
    .find(|(id, _, _)| *id == raw)
    .map(|(_, _, v)| *v)
}

fn nudge_callout(
  ws: &mut StudioWorkspace,
  kind: CalloutEntityKind,
  id: &str,
  dx: f32,
  dy: f32,
) -> Result<(), String> {
  match kind {
    CalloutEntityKind::Annotation => ws.nudge_annotation_override(id, dx, dy),
    CalloutEntityKind::FocusLabel => ws.nudge_focus_label_override(id, dx, dy),
  }
}

fn init_workspace(config: &StudioLaunchConfig) -> StudioWorkspace {
  let mut font_opts = config.font_options.clone();
  if let Some(ref explicit_ed) = config.initial_editor_font_family {
    let trimmed = explicit_ed.trim();
    if !trimmed.is_empty() {
      font_opts.editor_font_family = Some(trimmed.to_owned());
    }
  }
  if let Some(ref path) = config.initial_file
    && let Ok((ws, _)) = StudioWorkspace::open_or_import_path_with_fonts(path, font_opts.clone())
  {
    return ws;
  }
  if let Some(queued_path) = config.open_queue.try_pop()
    && let Ok((ws, _)) =
      StudioWorkspace::open_or_import_path_with_fonts(&queued_path, font_opts.clone())
  {
    return ws;
  }
  if let Some(ref raw) = config.initial_source
    && let Ok(ws) =
      StudioWorkspace::from_raw_source_with_fonts(raw.clone(), None, font_opts.clone())
  {
    return ws;
  }
  match StudioWorkspace::from_sample_with_fonts(config.initial_sample, font_opts.clone()) {
    Ok(ws) => ws,
    Err(_) => match StudioWorkspace::from_sample_with_fonts(BuiltInSample::PptSingle, font_opts) {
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

fn sanitize_css_font_family(raw: &str) -> String {
  let mut out = String::with_capacity(raw.len());
  for ch in raw.trim().chars() {
    if ch.is_control() || matches!(ch, ';' | '{' | '}' | '<' | '>') {
      continue;
    }
    if ch == '\\' || ch == '\'' {
      out.push('\\');
    }
    out.push(ch);
  }
  out
}

/// Computes an integer CSS line-height (px) paired with `font_size` so `<pre>`,
/// `<textarea>`, and sticky line-number gutters stay pixel-locked without subpixel drift.
#[must_use]
fn editor_line_height_px(font_size: u16) -> u16 {
  let clamped = clamp_editor_font_size(font_size);
  let scaled = (f32::from(clamped) * 1.58).round() as u16;
  scaled.max(clamped.saturating_add(5))
}

/// Builds inline CSS custom property declarations driving `--studio-editor-font`,
/// `--studio-editor-size`, and `--studio-editor-line-height` across Visual & IR editors.
#[must_use]
fn build_editor_typography_vars(font_family: &str, font_size: u16) -> String {
  let clamped = clamp_editor_font_size(font_size);
  let lh = editor_line_height_px(clamped);
  let safe = sanitize_css_font_family(font_family);
  let stack = if safe.is_empty() || safe.eq_ignore_ascii_case("JetBrains Mono") {
    "'JetBrains Mono', 'Noto Sans SC', ui-monospace, monospace".to_owned()
  } else {
    format!("'{safe}', 'JetBrains Mono', 'Noto Sans SC', ui-monospace, monospace")
  };
  format!(
    "--studio-editor-font: {stack}; --studio-editor-size: {clamped}px; --studio-editor-line-height: {lh}px;"
  )
}

/// Builds the tiny `:root` CSS override stylesheet driving `--studio-editor-font`,
/// `--studio-editor-size`, and `--studio-editor-line-height` across Visual & IR editors.
#[must_use]
fn build_editor_typography_css(font_family: &str, font_size: u16) -> String {
  let vars = build_editor_typography_vars(font_family, font_size);
  format!(":root {{ {vars} }}")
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
  fn studio_stylesheet_inherits_editor_font_into_code_elements() {
    assert!(
      STUDIO_CSS.contains(".studio-editor-pre code")
        && STUDIO_CSS.contains(".studio-code-editor-pre code")
        && STUDIO_CSS.contains(".studio-settings-preview-code code"),
      "Studio CSS must explicitly inherit editor typography onto <code> inside highlighted <pre> editors so WebKit UA `code {{ font-family: monospace }}` never overrides custom fonts"
    );
    assert!(
      STUDIO_CSS.contains("code, pre, kbd, samp"),
      "Studio CSS must reset browser UA monospace override on inline/block code elements"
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
      assert!(html.contains(r#"data-testid="studio-left-mode-tabs""#));
      assert!(html.contains(r#"data-testid="studio-visual-editor""#));
      assert!(html.contains(r#"data-testid="studio-visual-meta""#));
      assert!(html.contains(r#"data-testid="studio-visual-content""#));
      if sample == BuiltInSample::SocialCarousel {
        assert!(html.contains(r#"data-testid="studio-cover-editor""#));
        assert!(html.contains(r#"data-testid="studio-seq-progress-badge""#));
        assert!(html.contains(r#"data-testid="studio-step-cover-toggle""#));
      } else {
        assert!(html.contains(r#"data-testid="studio-code-editor-wrap""#));
        assert!(html.contains(r#"data-testid="studio-code-editor-gutter""#));
        assert!(html.contains(r#"data-testid="studio-line-range-badge""#));
        assert!(html.contains(r#"data-testid="studio-line-picker""#));
        assert!(html.contains(r#"data-testid="studio-focus-range-picker""#));
        assert!(html.contains(r#"data-testid="studio-focus-start-input""#));
        assert!(html.contains(r#"data-testid="studio-focus-end-input""#));
        assert!(html.contains(r#"data-testid="studio-add-focus-btn""#));
        assert!(html.contains(r#"data-testid="studio-add-ann-btn""#));
      }
      assert!(html.contains(r#"data-testid="studio-visual-focus""#));
      assert!(html.contains(r#"data-testid="studio-visual-annotations""#));
      assert!(html.contains(r#"data-testid="studio-visual-terminal""#));
      assert!(html.contains(r#"data-testid="studio-center-panel""#));
      assert!(html.contains(r#"data-testid="studio-right-panel""#));
      assert!(html.contains(r#"data-testid="studio-viewport-toolbar""#));
      assert!(html.contains(r#"data-testid="studio-copy-png-btn""#));
      assert!(html.contains(r#"data-testid="studio-theme-inspector""#));
      assert!(html.contains(r#"data-testid="studio-font-select""#));
      assert!(html.contains(r#"data-testid="studio-theme-swatch-picker""#));
      assert!(html.contains(r#"data-testid="studio-set-default-theme-btn""#));
      assert!(html.contains(r#"data-testid="studio-theme-swatch-dracula""#));
      assert!(html.contains(r#"data-testid="studio-theme-swatch-catppuccin-latte""#));
      assert!(html.contains(r#"data-testid="studio-backdrop-inspector""#));
      assert!(html.contains(r#"data-testid="studio-backdrop-sunset""#));
      assert!(html.contains(r#"data-testid="studio-backdrop-custom""#));
      assert!(html.contains(r#"data-testid="studio-padding-slider""#));
      assert!(html.contains(r#"data-testid="studio-font-size-control""#));
      assert!(html.contains(r#"data-testid="studio-canvas-inspector""#));
      if sample != BuiltInSample::DiffAuth && sample != BuiltInSample::SocialCarousel {
        assert!(html.contains(r#"data-testid="studio-visual-values""#));
        assert!(html.contains(r#"data-testid="studio-visual-folds""#));
        assert!(html.contains(r#"data-testid="studio-visual-diff-marks""#));
      }
      assert!(html.contains(r#"data-testid="studio-svg-preview""#));
      assert!(html.contains(r#"data-studio-overlays="true""#));
      assert!(html.contains("<svg "));
      assert!(!html.contains("foreignObject"));
      let stage_start = html
        .find(r#"data-studio-stage="codecard-stage-main""#)
        .expect("stage start present");
      let toolbar_pos = html
        .find(r#"data-testid="studio-viewport-toolbar""#)
        .expect("viewport toolbar present");
      assert!(
        toolbar_pos > stage_start,
        "viewport toolbar must be rendered after stage"
      );
      let toolbar_div_start = html[..toolbar_pos]
        .rfind("<div")
        .expect("toolbar div start");
      let between = &html[stage_start..toolbar_div_start];
      // Count `<div` openings (starting from the stage div itself = 1) vs `</div>` closings
      // to guarantee `[data-studio-stage]` closed completely before the viewport toolbar begins.
      let opened_divs = 1 + between.matches("<div").count();
      let closed_divs = between.matches("</div>").count();
      assert_eq!(
        opened_divs, closed_divs,
        "viewport toolbar MUST be mounted outside [data-studio-stage] so stage pointer capture never hijacks zoom clicks"
      );
      assert!(html.contains(r#"data-testid="studio-new-card-select""#));
      assert!(html.contains(r#"data-testid="studio-import-source-btn""#));
      assert!(html.contains(r#"data-testid="studio-import-git-btn""#));
      assert!(html.contains(r#"data-testid="studio-save-as-btn""#));
      assert!(html.contains(r#"data-testid="studio-input-watermark""#));
      if sample == BuiltInSample::VideoSequence {
        assert!(html.contains(r#"data-testid="studio-sequence-timeline""#));
        assert!(html.contains(r#"data-testid="studio-timeline-play""#));
        assert!(html.contains(r#"data-testid="studio-timeline-loop""#));
        assert!(html.contains(r#"data-testid="studio-sequence-steps""#));
        assert!(html.contains(r#"data-testid="studio-seq-add-step-btn""#));
        assert!(html.contains(r#"data-testid="studio-seq-step-controls""#));
      }
    }

    // Verify IR Source mode also renders syntax-highlighted YAML/JSON editor cleanly.
    let src_cfg = StudioLaunchConfig {
      initial_sample: BuiltInSample::PptSingle,
      initial_left_mode: Some("source".to_owned()),
      ..StudioLaunchConfig::default()
    };
    let mut src_dom = VirtualDom::new_with_props(StudioApp, StudioAppProps { config: src_cfg });
    src_dom.rebuild_in_place();
    let src_html = dioxus_ssr::render(&src_dom);
    assert!(src_html.contains(r#"data-testid="studio-ir-editor""#));
  }

  #[test]
  fn context_menu_mounts_outside_resizable_panel_group_and_transform() {
    let cfg = StudioLaunchConfig {
      initial_sample: BuiltInSample::PptSingle,
      initial_selected_callout: Some(SelectedCallout {
        kind: CalloutEntityKind::Annotation,
        id: "snapshot_copy".to_owned(),
      }),
      initial_context_menu: Some(CanvasContextMenuState {
        client_x: 320.0,
        client_y: 240.0,
        target: Some(SelectedCallout {
          kind: CalloutEntityKind::Annotation,
          id: "snapshot_copy".to_owned(),
        }),
      }),
      ..StudioLaunchConfig::default()
    };
    let mut dom = VirtualDom::new_with_props(StudioApp, StudioAppProps { config: cfg });
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);

    assert!(html.contains(r#"data-testid="studio-selected-callout""#));
    assert!(html.contains(r#"data-testid="studio-context-menu""#));
    assert!(html.contains(r#"data-testid="studio-ctx-delete-ann""#));
    let main_end = html.find("</main>").expect("</main> present");
    let ctx_pos = html
      .find(r#"data-testid="studio-context-menu""#)
      .expect("context menu present");
    assert!(
      ctx_pos > main_end,
      "context menu MUST be mounted outside ResizablePanelGroup (<main>) and CSS transform"
    );
  }

  #[test]
  fn every_rendered_ssr_class_is_defined_in_studio_css() {
    use std::collections::BTreeSet;

    fn extract_defined_classes(css: &str) -> BTreeSet<String> {
      let mut out = BTreeSet::new();
      let bytes = css.as_bytes();
      let mut i = 0usize;
      while i < bytes.len() {
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
          i += 2;
          while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
            i += 1;
          }
          i += 2;
          continue;
        }
        if bytes[i] == b'@' && css[i..].starts_with("@media") {
          // Enter media block body rather than skipping its nested selectors.
          while i < bytes.len() && bytes[i] != b'{' {
            i += 1;
          }
          if i < bytes.len() {
            i += 1;
          }
          continue;
        }
        if bytes[i] == b'@'
          && (css[i..].starts_with("@keyframes") || css[i..].starts_with("@property"))
        {
          while i < bytes.len() && bytes[i] != b'{' {
            i += 1;
          }
          if i < bytes.len() {
            let mut depth = 1usize;
            i += 1;
            while i < bytes.len() && depth > 0 {
              if bytes[i] == b'{' {
                depth += 1;
              } else if bytes[i] == b'}' {
                depth -= 1;
              }
              i += 1;
            }
          }
          continue;
        }
        if bytes[i] == b'{' {
          let mut depth = 1usize;
          i += 1;
          while i < bytes.len() && depth > 0 {
            if bytes[i] == b'{' {
              depth += 1;
            } else if bytes[i] == b'}' {
              depth -= 1;
            }
            i += 1;
          }
          continue;
        }
        if bytes[i] == b'.' {
          i += 1;
          let mut name = String::new();
          while i < bytes.len() {
            let b = bytes[i];
            if b == b'\\' && i + 1 < bytes.len() {
              name.push(bytes[i + 1] as char);
              i += 2;
            } else if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
              name.push(b as char);
              i += 1;
            } else {
              break;
            }
          }
          if !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) {
            out.insert(name);
          }
          continue;
        }
        i += 1;
      }
      out
    }

    fn extract_html_classes(html: &str) -> BTreeSet<String> {
      let mut out = BTreeSet::new();
      let mut stripped = html.to_owned();
      for (open_tag, close_tag) in [("<style", "</style>"), ("<svg", "</svg>")] {
        while let Some(start) = stripped.find(open_tag) {
          let Some(rel_end) = stripped[start..].find(close_tag) else {
            break;
          };
          let end = start + rel_end + close_tag.len();
          stripped.replace_range(start..end, "");
        }
      }
      let mut rest = stripped.as_str();
      while let Some(idx) = rest.find(r#"class=""#) {
        rest = &rest[idx + 7..];
        let Some(end) = rest.find('"') else {
          break;
        };
        for tok in rest[..end].split_whitespace() {
          if !tok.is_empty() {
            out.insert(tok.to_owned());
          }
        }
        rest = &rest[end + 1..];
      }
      out
    }

    let defined = extract_defined_classes(STUDIO_CSS);
    let configs = vec![
      StudioLaunchConfig {
        initial_sample: BuiltInSample::PptSingle,
        initial_selected_callout: Some(SelectedCallout {
          kind: CalloutEntityKind::Annotation,
          id: "snapshot_copy".to_owned(),
        }),
        initial_context_menu: Some(CanvasContextMenuState {
          client_x: 320.0,
          client_y: 240.0,
          target: Some(SelectedCallout {
            kind: CalloutEntityKind::Annotation,
            id: "snapshot_copy".to_owned(),
          }),
        }),
        initial_notices: vec![
          StudioNotice {
            id: 1,
            title: "Info".to_owned(),
            description: "Info notice".to_owned(),
            level: NoticeLevel::Info,
          },
          StudioNotice {
            id: 2,
            title: "Success".to_owned(),
            description: "Success notice".to_owned(),
            level: NoticeLevel::Success,
          },
          StudioNotice {
            id: 3,
            title: "Warning".to_owned(),
            description: "Warning notice".to_owned(),
            level: NoticeLevel::Warning,
          },
          StudioNotice {
            id: 4,
            title: "Error".to_owned(),
            description: "Error notice".to_owned(),
            level: NoticeLevel::Error,
          },
        ],
        initial_recent_files: vec![PathBuf::from("/tmp/demo.codecard.yaml")],
        initial_pending_discard: Some(PendingDiscardAction::OpenDialog),
        ..StudioLaunchConfig::default()
      },
      StudioLaunchConfig {
        initial_sample: BuiltInSample::VideoSequence,
        ..StudioLaunchConfig::default()
      },
      StudioLaunchConfig {
        initial_sample: BuiltInSample::PptSingle,
        initial_left_mode: Some("source".to_owned()),
        ..StudioLaunchConfig::default()
      },
      StudioLaunchConfig {
        initial_sample: BuiltInSample::PptSingle,
        initial_locale: Some(UiLocale::Zh),
        initial_settings_open: true,
        initial_editor_font_family: Some("Monaco".to_owned()),
        initial_editor_font_size: Some(15),
        ..StudioLaunchConfig::default()
      },
      StudioLaunchConfig {
        initial_sample: BuiltInSample::PptSingle,
        initial_locale: Some(UiLocale::Zh),
        initial_git_import_open: true,
        ..StudioLaunchConfig::default()
      },
    ];

    let mut missing = BTreeSet::new();
    for cfg in configs {
      let mut dom = VirtualDom::new_with_props(StudioApp, StudioAppProps { config: cfg });
      dom.rebuild_in_place();
      let html = dioxus_ssr::render(&dom);
      assert!(html.contains("studio-svg-frame"));
      for cls in extract_html_classes(&html) {
        if !defined.contains(&cls) {
          missing.insert(cls);
        }
      }
    }

    assert!(
      missing.is_empty(),
      "studio.css is missing CSS rules for rendered SSR classes: {missing:?}"
    );

    // Verify Settings modal mounts strictly OUTSIDE ResizablePanelGroup (`</main>`),
    // injects custom editor typography CSS variables, and translates cleanly in zh/en.
    let settings_cfg = StudioLaunchConfig {
      initial_sample: BuiltInSample::PptSingle,
      initial_locale: Some(UiLocale::Zh),
      initial_settings_open: true,
      initial_editor_font_family: Some("Monaco".to_owned()),
      initial_editor_font_size: Some(15),
      ..StudioLaunchConfig::default()
    };
    let mut settings_dom = VirtualDom::new_with_props(
      StudioApp,
      StudioAppProps {
        config: settings_cfg,
      },
    );
    settings_dom.rebuild_in_place();
    let settings_html = dioxus_ssr::render(&settings_dom);
    assert!(settings_html.contains(r#"data-testid="studio-settings-btn""#));
    assert!(settings_html.contains(r#"data-testid="studio-settings-modal""#));
    assert!(settings_html.contains(r#"data-testid="studio-editor-font-select""#));
    assert!(settings_html.contains(r#"data-testid="studio-editor-font-size-control""#));
    assert!(settings_html.contains(r#"data-testid="studio-editor-font-preview""#));
    assert!(settings_html.contains("偏好设置"));
    assert!(settings_html.contains("编辑器字体"));
    assert!(settings_html.contains("字体大小"));
    assert!(settings_html.contains("15 px"));
    let expected_vars = "--studio-editor-font: 'Monaco', 'JetBrains Mono', 'Noto Sans SC', ui-monospace, monospace; --studio-editor-size: 15px; --studio-editor-line-height: 24px;";
    assert!(settings_html.contains(expected_vars));
    assert!(
      settings_html
        .matches("--studio-editor-size: 15px; --studio-editor-line-height: 24px;")
        .count()
        >= 3,
      "expected editor typography vars on :root, .studio-shell, and .studio-modal-backdrop"
    );
    let settings_main_end = settings_html.find("</main>").expect("</main> present");
    let settings_modal_pos = settings_html
      .find(r#"data-testid="studio-settings-modal""#)
      .expect("settings modal present");
    assert!(
      settings_modal_pos > settings_main_end,
      "settings modal MUST be mounted outside ResizablePanelGroup (<main>) and CSS transform"
    );

    // Verify Git Import modal mounts strictly OUTSIDE ResizablePanelGroup (`</main>`)
    // and renders clean bilingual Chinese controls.
    let git_cfg = StudioLaunchConfig {
      initial_sample: BuiltInSample::PptSingle,
      initial_locale: Some(UiLocale::Zh),
      initial_git_import_open: true,
      ..StudioLaunchConfig::default()
    };
    let mut git_dom = VirtualDom::new_with_props(StudioApp, StudioAppProps { config: git_cfg });
    git_dom.rebuild_in_place();
    let git_html = dioxus_ssr::render(&git_dom);
    assert!(git_html.contains(r#"data-testid="studio-import-git-btn""#));
    assert!(git_html.contains(r#"data-testid="studio-git-import-modal""#));
    assert!(git_html.contains(r#"data-testid="studio-git-path-input""#));
    assert!(git_html.contains(r#"data-testid="studio-git-range-input""#));
    assert!(git_html.contains(r#"data-testid="studio-git-mode-toggle""#));
    assert!(git_html.contains(r#"data-testid="studio-git-submit-btn""#));
    assert!(git_html.contains("导入 Git 提交 / Diff"));
    assert!(git_html.contains("跨文件故事板"));
    let git_main_end = git_html.find("</main>").expect("</main> present");
    let git_modal_pos = git_html
      .find(r#"data-testid="studio-git-import-modal""#)
      .expect("git import modal present");
    assert!(
      git_modal_pos > git_main_end,
      "git import modal MUST be mounted outside ResizablePanelGroup (<main>) and CSS transform"
    );

    // Verify CSS helper sanitizes unsafe characters and clamps out-of-range sizes.
    assert_eq!(editor_line_height_px(12), 19);
    assert_eq!(editor_line_height_px(15), 24);
    let sanitized = build_editor_typography_css("Monaco'; } body { color: red", 99);
    assert!(!sanitized.contains("body {"));
    assert!(sanitized.contains("--studio-editor-size: 24px;"));

    // Verify bilingual Chinese SSR mode translates core topbar, editor, focus, and inspector copy.
    let zh_cfg = StudioLaunchConfig {
      initial_sample: BuiltInSample::PptSingle,
      initial_locale: Some(UiLocale::Zh),
      ..StudioLaunchConfig::default()
    };
    let mut zh_dom = VirtualDom::new_with_props(StudioApp, StudioAppProps { config: zh_cfg });
    zh_dom.rebuild_in_place();
    let zh_html = dioxus_ssr::render(&zh_dom);
    assert!(zh_html.contains(r#"data-testid="studio-lang-toggle""#));
    assert!(zh_html.contains("卡片元信息"));
    assert!(zh_html.contains("显著高亮（语义锚点）"));
    assert!(zh_html.contains("开始行"));
    assert!(zh_html.contains("结束行"));
    assert!(zh_html.contains("复制 PNG"));
    assert!(zh_html.contains("代码字体"));
    assert!(zh_html.contains("L18–L26 · 9 行"));

    // Verify transparent canvas frame suppresses heavy outer shadow via `.is-transparent`.
    let ppt_cfg = StudioLaunchConfig {
      initial_sample: BuiltInSample::PptSingle,
      ..StudioLaunchConfig::default()
    };
    let mut ppt_dom = VirtualDom::new_with_props(StudioApp, StudioAppProps { config: ppt_cfg });
    ppt_dom.rebuild_in_place();
    let ppt_html = dioxus_ssr::render(&ppt_dom);
    assert!(ppt_html.contains("studio-svg-frame is-transparent"));
    assert!(ppt_html.contains("data-dxui-roving-item"));

    if let Ok(dump_dir) = std::env::var("CODECARD_SSR_DUMP_DIR")
      && !dump_dir.is_empty()
    {
      let dir = PathBuf::from(dump_dir);
      let _ = std::fs::create_dir_all(&dir);
      let wrap = |body: &str, dark: bool| {
        let cls = if dark { "dark" } else { "" };
        format!(
          "<!doctype html><html class=\"{cls}\"><head><meta charset=\"utf-8\"></head><body>{body}</body></html>"
        )
      };
      let _ = std::fs::write(dir.join("studio-en-dark.html"), wrap(&ppt_html, true));
      let _ = std::fs::write(dir.join("studio-zh-dark.html"), wrap(&zh_html, true));
      let _ = std::fs::write(
        dir.join("studio-settings-zh-dark.html"),
        wrap(&settings_html, true),
      );
    }

    // Verify unsaved confirmation banner and recent files dropdown render cleanly.
    let guard_cfg = StudioLaunchConfig {
      initial_recent_files: vec![PathBuf::from("/tmp/demo.codecard.yaml")],
      initial_pending_discard: Some(PendingDiscardAction::OpenDialog),
      ..StudioLaunchConfig::default()
    };
    let mut guard_dom = VirtualDom::new_with_props(StudioApp, StudioAppProps { config: guard_cfg });
    guard_dom.rebuild_in_place();
    let guard_html = dioxus_ssr::render(&guard_dom);
    assert!(guard_html.contains(r#"data-testid="studio-unsaved-banner""#));
    assert!(guard_html.contains(r#"data-testid="studio-recent-select""#));

    // Reverse verification: verify the audit catches a deliberately omitted class.
    let without_sonner = STUDIO_CSS.replace(".bg-popover", ".bg-popover-removed");
    let broken_defined = extract_defined_classes(&without_sonner);
    assert!(
      !broken_defined.contains("bg-popover"),
      "reverse check: removing .bg-popover must be caught"
    );
  }
}
