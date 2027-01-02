//! Visual form editor pane for `codecard-studio` (`S5.4` + future `S5.5`/`S5.6`).
//!
//! Allows editing card metadata, filenames, languages, code bodies (Single / Split /
//! Diff / Sequence), and terminal output docks without hand-writing YAML/JSON while
//! keeping the canonical [`StudioWorkspace`] `Document` + `raw_source` in lockstep
//! with full `overrides` isolation and atomic Undo/Redo.

use codecard_core::animate::estimate_narration_duration_ms;
use codecard_core::ir::{
  Anchor, AnnotationPlacement, CameraMode, Card, DiffMarkKind, DiffView, FocusMode, GraphEdge,
  GraphLayoutMode, GraphNode, GraphPointer, MapEntry, MatrixCoord, PointerPosition, SplitLayout,
  ThemePreset, Tone, TransitionKind, VisualPlacement, VisualPointer, VisualRange, VisualWidget,
};
use dioxus::prelude::*;
use dioxus_shadcn::{
  Badge, BadgeSize, BadgeVariant, Button, ButtonSize, ButtonVariant, NativeSelect,
  NativeSelectOption, NativeSelectSize, Switch, SwitchSize,
};

use crate::highlight;
use crate::i18n::UiLocale;
use crate::state::{
  EditorPaneScope, StudioWorkspace, VisualWidgetKind, extract_line_tokens, format_anchor_summary,
  resolve_anchor_badge, resolve_anchor_line_bounds,
};
use crate::viewport::CalloutEntityKind;

/// Popular syntax tokens offered in the Visual language dropdown (any custom language
/// already present in the IR is preserved and added dynamically so all 199 syntaxes stay intact).
const COMMON_LANGUAGES: &[(&str, &str)] = &[
  ("rust", "Rust"),
  ("ts", "TypeScript"),
  ("tsx", "TSX"),
  ("js", "JavaScript"),
  ("jsx", "JSX"),
  ("python", "Python"),
  ("go", "Go"),
  ("sql", "SQL"),
  ("bash", "Bash / Shell"),
  ("json", "JSON"),
  ("yaml", "YAML"),
  ("toml", "TOML"),
  ("c", "C"),
  ("cpp", "C++"),
  ("java", "Java"),
  ("kotlin", "Kotlin"),
  ("swift", "Swift"),
  ("html", "HTML"),
  ("css", "CSS"),
  ("dockerfile", "Dockerfile"),
  ("diff", "Diff"),
  ("markdown", "Markdown"),
  ("text", "Plain Text"),
];

fn language_options_for(current: &str) -> Vec<(String, String)> {
  let mut list: Vec<(String, String)> = COMMON_LANGUAGES
    .iter()
    .map(|(id, label)| ((*id).to_owned(), (*label).to_owned()))
    .collect();
  let trimmed = current.trim();
  if !trimmed.is_empty() && !list.iter().any(|(id, _)| id.eq_ignore_ascii_case(trimmed)) {
    list.insert(0, (trimmed.to_owned(), format!("{trimmed} (custom)")));
  }
  list
}

/// Reusable pure-Rust syntax-highlighted code editor with a sticky synchronized line-number
/// gutter starting at `line_start` (pixel-locked CSS Grid `<pre>` + transparent `<textarea>`).
#[component]
fn HighlightedCodeEditor(
  value: String,
  language: String,
  line_start: u32,
  theme_preset: ThemePreset,
  dark_chrome: bool,
  tab_size: u8,
  #[props(default)] focused_lines: Vec<(usize, usize)>,
  #[props(default)] compact: bool,
  testid: String,
  on_input: EventHandler<String>,
) -> Element {
  let code_html = highlight::highlight_code_html(
    &value,
    &language,
    theme_preset,
    dark_chrome,
    tab_size,
    &focused_lines,
  );
  let gutter_html = highlight::code_gutter_html(&value, line_start, &focused_lines);
  let wrap_class = if compact {
    "studio-code-editor is-compact"
  } else {
    "studio-code-editor"
  };
  let tab_style = format!("tab-size: {};", tab_size.clamp(1, 8));

  rsx! {
    div {
      class: "{wrap_class}",
      "data-testid": "studio-code-editor-wrap",
      div {
        class: "studio-code-editor-inner",
        pre {
          class: "studio-code-editor-gutter",
          "data-testid": "studio-code-editor-gutter",
          "aria-hidden": "true",
          dangerous_inner_html: "{gutter_html}",
        }
        div {
          class: "studio-code-editor-surface",
          pre {
            class: "studio-code-editor-pre",
            style: "{tab_style}",
            "aria-hidden": "true",
            code { dangerous_inner_html: "{code_html}" }
          }
          textarea {
            class: "studio-code-editor-textarea",
            style: "{tab_style}",
            "data-testid": "{testid}",
            spellcheck: "false",
            autocomplete: "off",
            autocapitalize: "off",
            value: "{value}",
            oninput: move |ev: FormEvent| on_input.call(ev.value()),
          }
        }
      }
    }
  }
}

/// Visual content form bound reactively to `workspace` (the single source of truth).
#[component]
pub fn VisualCardEditor(
  mut workspace: Signal<StudioWorkspace>,
  #[props(default = true)] dark_chrome: bool,
  #[props(default)] locale: UiLocale,
) -> Element {
  let loc = locale;
  let mut split_pane_tab = use_signal(|| "left".to_owned());
  let mut picker_anchor = use_signal(|| Option::<usize>::None);
  let mut picker_end = use_signal(|| Option::<usize>::None);
  let mut new_focus_tone = use_signal(|| Tone::Accent);
  let mut custom_token_input = use_signal(String::new);

  let ws = workspace.read();
  let title = ws.doc.meta.title.clone();
  let subtitle = ws.doc.meta.subtitle.clone().unwrap_or_default();
  let caption = ws.doc.meta.caption.clone().unwrap_or_default();
  let watermark = ws.doc.meta.watermark.clone().unwrap_or_default();
  let slug = ws.doc.meta.slug.clone();
  let allow_placeholders = ws.doc.meta.allow_placeholders;
  let theme_preset = ws.doc.theme.preset;
  let tab_size = ws.doc.canvas.tab_size;
  let meta_badges = ws.doc.meta.badges.clone();
  let card = ws.doc.card.clone();
  let active_step = ws.active_step;
  let terminal = ws.active_terminal().cloned();
  let active_scope = match &card {
    Card::Split(_) if split_pane_tab() == "right" => EditorPaneScope::SplitRight,
    Card::Split(_) => EditorPaneScope::SplitLeft,
    _ => EditorPaneScope::Primary,
  };
  let active_language = match &card {
    Card::Single(c) => c.language.clone(),
    Card::Split(s) => {
      if active_scope == EditorPaneScope::SplitRight {
        s.right.language.clone()
      } else {
        s.left.language.clone()
      }
    }
    Card::Diff(d) => d.language.clone(),
    Card::Sequence(seq) => seq.language.clone(),
  };
  let pane_snap = ws.pane_authoring_snapshot(active_scope);
  let focus_line_map = ws.resolved_focus_line_map(active_scope);
  let focused_ranges: Vec<(usize, usize)> =
    focus_line_map.iter().map(|(s, e, _, _)| (*s, *e)).collect();
  let picker_line_html = highlight::highlight_code_line_fragments(
    &pane_snap.lines,
    &active_language,
    theme_preset,
    dark_chrome,
    tab_size,
  );
  let ann_overrides: Vec<(f32, f32)> = pane_snap
    .annotations
    .iter()
    .map(|a| ws.callout_override_offset(CalloutEntityKind::Annotation, &a.id))
    .collect();
  drop(ws);

  let total_lines = pane_snap.lines.len();
  let sel_range = match (picker_anchor(), picker_end()) {
    (Some(a), Some(b)) if a < total_lines && b < total_lines => Some((a.min(b), a.max(b))),
    (Some(a), None) if a < total_lines => Some((a, a)),
    _ => None,
  };
  let selected_line_tokens: Vec<String> = sel_range
    .and_then(|(a, _)| pane_snap.lines.get(a))
    .map(|line| extract_line_tokens(line))
    .unwrap_or_default();

  rsx! {
    div {
      class: "studio-pane-scroll studio-visual-form",
      "data-testid": "studio-visual-editor",

      // 1. Metadata section (shared across all 4 card kinds).
      div {
        class: "studio-section",
        "data-testid": "studio-visual-meta",
        div { class: "studio-section-title", {loc.t("Card Metadata", "卡片元信息")} }
        label {
          class: "studio-form-field",
          span { class: "studio-form-label", {loc.t("Title", "标题")} }
          input {
            class: "studio-form-input",
            "data-testid": "studio-input-title",
            r#type: "text",
            placeholder: loc.t("Card heading...", "输入卡片标题..."),
            value: "{title}",
            oninput: move |ev: FormEvent| {
              let _ = workspace.write().set_meta_title(ev.value());
            },
          }
        }
        label {
          class: "studio-form-field",
          span { class: "studio-form-label", {loc.t("Subtitle", "副标题")} }
          input {
            class: "studio-form-input",
            "data-testid": "studio-input-subtitle",
            r#type: "text",
            placeholder: loc.t("Optional subtitle...", "可选副标题说明..."),
            value: "{subtitle}",
            oninput: move |ev: FormEvent| {
              let _ = workspace.write().set_meta_subtitle(ev.value());
            },
          }
        }
        div {
          class: "studio-form-row-2",
          label {
            class: "studio-form-field",
            span { class: "studio-form-label", {loc.t("Footer Caption", "页脚说明")} }
            input {
              class: "studio-form-input",
              "data-testid": "studio-input-caption",
              r#type: "text",
              placeholder: loc.t("Figure caption...", "图注或页脚说明..."),
              value: "{caption}",
              oninput: move |ev: FormEvent| {
                let _ = workspace.write().set_meta_caption(ev.value());
              },
            }
          }
          label {
            class: "studio-form-field",
            span { class: "studio-form-label", {loc.t("Export Slug", "导出文件名")} }
            input {
              class: "studio-form-input studio-form-mono",
              "data-testid": "studio-input-slug",
              r#type: "text",
              placeholder: "code-card",
              value: "{slug}",
              oninput: move |ev: FormEvent| {
                let _ = workspace.write().set_meta_slug(ev.value());
              },
            }
          }
        }
        label {
          class: "studio-form-field",
          span { class: "studio-form-label", {loc.t("Creator Watermark", "创作者署名角标")} }
          input {
            class: "studio-form-input",
            "data-testid": "studio-input-watermark",
            r#type: "text",
            placeholder: loc.t(
              "@handle · project.dev (optional footer signature)",
              "@handle · project.dev（可选右下角署名）",
            ),
            value: "{watermark}",
            oninput: move |ev: FormEvent| {
              let _ = workspace.write().set_meta_watermark(ev.value());
            },
          }
        }
        div {
          class: "studio-kv",
          span {
            class: "studio-kv-key",
            {loc.t("Allow Placeholders", "允许占位注释")}
          }
          Switch {
            size: SwitchSize::Sm,
            checked: allow_placeholders,
            on_checked_change: move |checked| {
              let _ = workspace.write().set_meta_allow_placeholders(checked);
            },
          }
        }
        div {
          class: "studio-form-field",
          "data-testid": "studio-meta-badges",
          span {
            class: "studio-form-label",
            {format!("{} ({})", loc.t("Complexity & Topic Badges", "复杂度与算法标签徽章"), meta_badges.len())}
          }
          div {
            class: "studio-token-chips",
            for (preset_text, preset_tone) in [
              ("Time O(n)", Tone::Success),
              ("Time O(log n)", Tone::Success),
              ("Space O(1)", Tone::Info),
              ("Two Pointers", Tone::Accent),
            ] {
              button {
                key: "bp-{preset_text}",
                r#type: "button",
                class: "studio-token-chip",
                onclick: move |_| {
                  let _ = workspace
                    .write()
                    .add_meta_badge(preset_text.to_owned(), preset_tone);
                },
                "+ {preset_text}"
              }
            }
          }
          if !meta_badges.is_empty() {
            div {
              class: "studio-item-list",
              for (b_idx, badge) in meta_badges.iter().enumerate() {
                {
                  let b_text = badge.text.clone();
                  let b_tone = badge.tone;
                  rsx! {
                    div {
                      key: "meta-badge-{b_idx}",
                      class: "studio-form-row-3",
                      input {
                        class: "studio-form-input studio-form-mono",
                        r#type: "text",
                        value: "{b_text}",
                        oninput: move |ev: FormEvent| {
                          let val = ev.value();
                          let key = format!("meta.badge.{b_idx}");
                          let _ = workspace.write().update_meta_badge(
                            b_idx,
                            Some(&key),
                            "Edit Badge Text",
                            |b| b.text = val,
                          );
                        },
                      }
                      NativeSelect {
                        size: NativeSelectSize::Sm,
                        "aria-label": loc.t("Badge tone", "徽章色系"),
                        on_value_change: move |val: String| {
                          if let Some(t) = parse_tone(&val) {
                            let _ = workspace.write().update_meta_badge(
                              b_idx,
                              None,
                              "Change Badge Tone",
                              |b| b.tone = t,
                            );
                          }
                        },
                        for (id, _, t) in TONE_OPTIONS {
                          NativeSelectOption {
                            key: "bt-{b_idx}-{id}",
                            value: id.to_owned(),
                            selected: b_tone == t,
                            "{loc.tone_label(t)}"
                          }
                        }
                      }
                      Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Xs,
                        onclick: move |_| {
                          let _ = workspace.write().remove_meta_badge(b_idx);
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
      }

      // 2. Kind-specific code content editor.
      match card {
        Card::Single(c) => {
          let filename = c.filename.unwrap_or_default();
          let lang_opts = language_options_for(&c.language);
          let line_start_str = c.line_start.to_string();
          let (range_start, range_end, range_count) =
            highlight::compute_line_range(&c.code, c.line_start);
          let line_range_text = loc.line_range_badge(range_start, range_end, range_count);
          let code_lang = c.language.clone();
          let code_val = c.code;
          let focused_for_editor = focused_ranges.clone();
          rsx! {
            div {
              class: "studio-section",
              "data-testid": "studio-visual-content",
              div { class: "studio-section-title", {loc.t("Code Content (Single)", "代码内容（单卡）")} }
              div {
                class: "studio-form-row-3",
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Filename", "文件名")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    "data-testid": "studio-input-filename",
                    r#type: "text",
                    placeholder: "src/main.rs",
                    value: "{filename}",
                    oninput: move |ev: FormEvent| {
                      let _ = workspace.write().set_single_filename(ev.value());
                    },
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Language", "语言")} }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": loc.t("Code language", "代码语言"),
                    "data-testid": "studio-select-language",
                    on_value_change: move |val: String| {
                      let _ = workspace.write().set_single_language(val);
                    },
                    for (id, lbl) in lang_opts {
                      NativeSelectOption {
                        key: "{id}",
                        value: id.clone(),
                        selected: c.language.eq_ignore_ascii_case(&id),
                        "{lbl}"
                      }
                    }
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Start Line", "起始行号")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "number",
                    min: "1",
                    value: "{line_start_str}",
                    oninput: move |ev: FormEvent| {
                      if let Ok(n) = ev.value().trim().parse::<u32>() {
                        let _ = workspace.write().set_single_line_start(n);
                      }
                    },
                  }
                }
              }
              div {
                class: "studio-form-field",
                div {
                  class: "studio-form-label-row",
                  span { class: "studio-form-label", {loc.t("Code", "代码正文")} }
                  span {
                    class: "studio-line-range-badge",
                    "data-testid": "studio-line-range-badge",
                    "{line_range_text}"
                  }
                }
                HighlightedCodeEditor {
                  value: code_val,
                  language: code_lang,
                  line_start: c.line_start,
                  theme_preset,
                  dark_chrome,
                  tab_size,
                  focused_lines: focused_for_editor,
                  testid: "studio-input-code".to_owned(),
                  on_input: move |val: String| {
                    let _ = workspace.write().set_single_code(val);
                  },
                }
              }
            }
          }
        }
        Card::Split(split) => {
          let editing_right = split_pane_tab() == "right";
          let pane = if editing_right { &split.right } else { &split.left };
          let pane_label = pane.label.clone();
          let pane_filename = pane.filename.clone().unwrap_or_default();
          let pane_lang = pane.language.clone();
          let lang_opts = language_options_for(&pane_lang);
          let pane_line_start_num = pane.line_start;
          let pane_line_start = pane.line_start.to_string();
          let pane_code = pane.code.clone();
          let (range_start, range_end, range_count) =
            highlight::compute_line_range(&pane_code, pane_line_start_num);
          let line_range_text = loc.line_range_badge(range_start, range_end, range_count);
          let focused_for_editor = focused_ranges.clone();
          let split_dir = split.layout;
          rsx! {
            div {
              class: "studio-section",
              "data-testid": "studio-visual-content",
              div {
                class: "flex items-center justify-between gap-2",
                div { class: "studio-section-title", {loc.t("Split Comparison", "双栏对比")} }
                div {
                  class: "flex items-center gap-1",
                  Button {
                    variant: if split_dir == SplitLayout::Horizontal { ButtonVariant::Secondary } else { ButtonVariant::Ghost },
                    size: ButtonSize::Xs,
                    onclick: move |_| { let _ = workspace.write().set_split_layout(SplitLayout::Horizontal); },
                    {loc.t("Side-by-Side", "左右并排")}
                  }
                  Button {
                    variant: if split_dir == SplitLayout::Vertical { ButtonVariant::Secondary } else { ButtonVariant::Ghost },
                    size: ButtonSize::Xs,
                    onclick: move |_| { let _ = workspace.write().set_split_layout(SplitLayout::Vertical); },
                    {loc.t("Stacked", "上下堆叠")}
                  }
                }
              }
              div {
                class: "studio-mode-tabs",
                "data-testid": "studio-split-pane-tabs",
                button {
                  r#type: "button",
                  class: "studio-mode-btn",
                  "data-active": if !editing_right { "true" } else { "false" },
                  onclick: move |_| split_pane_tab.set("left".to_owned()),
                  {format!("{}: {}", loc.t("Left", "左侧"), split.left.label)}
                }
                button {
                  r#type: "button",
                  class: "studio-mode-btn",
                  "data-active": if editing_right { "true" } else { "false" },
                  onclick: move |_| split_pane_tab.set("right".to_owned()),
                  {format!("{}: {}", loc.t("Right", "右侧"), split.right.label)}
                }
              }
              label {
                class: "studio-form-field",
                span { class: "studio-form-label", {loc.t("Pane Heading", "分栏标题")} }
                input {
                  class: "studio-form-input",
                  "data-testid": "studio-input-pane-label",
                  r#type: "text",
                  value: "{pane_label}",
                  oninput: move |ev: FormEvent| {
                    let val = ev.value();
                    let key = if editing_right { "split.r.label" } else { "split.l.label" };
                    let _ = workspace.write().update_split_pane(editing_right, Some(key), "Edit Pane Label", |p| {
                      p.label = val;
                    });
                  },
                }
              }
              div {
                class: "studio-form-row-3",
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Filename", "文件名")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "text",
                    value: "{pane_filename}",
                    oninput: move |ev: FormEvent| {
                      let val = ev.value();
                      let key = if editing_right { "split.r.file" } else { "split.l.file" };
                      let _ = workspace.write().update_split_pane(editing_right, Some(key), "Edit Pane Filename", |p| {
                        p.filename = if val.trim().is_empty() { None } else { Some(val) };
                      });
                    },
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Language", "语言")} }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": loc.t("Pane language", "分栏语言"),
                    on_value_change: move |val: String| {
                      let _ = workspace.write().update_split_pane(editing_right, None, "Change Pane Language", |p| {
                        if !val.trim().is_empty() {
                          p.language = val;
                        }
                      });
                    },
                    for (id, lbl) in lang_opts {
                      NativeSelectOption {
                        key: "{id}",
                        value: id.clone(),
                        selected: pane_lang.eq_ignore_ascii_case(&id),
                        "{lbl}"
                      }
                    }
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Start Line", "起始行号")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "number",
                    min: "1",
                    value: "{pane_line_start}",
                    oninput: move |ev: FormEvent| {
                      if let Ok(n) = ev.value().trim().parse::<u32>() {
                        let _ = workspace.write().update_split_pane(editing_right, None, "Change Start Line", |p| {
                          p.line_start = n.max(1);
                        });
                      }
                    },
                  }
                }
              }
              div {
                class: "studio-form-field",
                div {
                  class: "studio-form-label-row",
                  span { class: "studio-form-label", {loc.t("Pane Code", "分栏代码")} }
                  span {
                    class: "studio-line-range-badge",
                    "data-testid": "studio-line-range-badge",
                    "{line_range_text}"
                  }
                }
                HighlightedCodeEditor {
                  value: pane_code,
                  language: pane_lang.clone(),
                  line_start: pane_line_start_num,
                  theme_preset,
                  dark_chrome,
                  tab_size,
                  focused_lines: focused_for_editor,
                  testid: "studio-input-code".to_owned(),
                  on_input: move |val: String| {
                    let key = if editing_right { "split.r.code" } else { "split.l.code" };
                    let _ = workspace.write().update_split_pane(editing_right, Some(key), "Edit Pane Code", |p| {
                      p.code = val;
                    });
                  },
                }
              }
            }
          }
        }
        Card::Diff(diff) => {
          let filename = diff.filename.unwrap_or_default();
          let lang_opts = language_options_for(&diff.language);
          let diff_line_start = diff.line_start;
          let line_start_str = diff.line_start.to_string();
          let diff_lang = diff.language.clone();
          let is_patch_mode = diff.patch.is_some();
          let before_code = diff.before.unwrap_or_default();
          let after_code = diff.after.unwrap_or_default();
          let patch_code = diff.patch.unwrap_or_default();
          let (before_s, before_e, before_n) =
            highlight::compute_line_range(&before_code, diff_line_start);
          let (after_s, after_e, after_n) =
            highlight::compute_line_range(&after_code, diff_line_start);
          let (patch_s, patch_e, patch_n) = highlight::compute_line_range(&patch_code, 1);
          let before_range_text = loc.line_range_badge(before_s, before_e, before_n);
          let after_range_text = loc.line_range_badge(after_s, after_e, after_n);
          let patch_range_text = loc.line_range_badge(patch_s, patch_e, patch_n);
          let focused_for_editor = focused_ranges.clone();
          rsx! {
            div {
              class: "studio-section",
              "data-testid": "studio-visual-content",
              div {
                class: "flex items-center justify-between gap-2",
                div { class: "studio-section-title", {loc.t("Diff Comparison", "差异对比")} }
                div {
                  class: "flex items-center gap-1",
                  Button {
                    variant: if diff.view == DiffView::WordInline { ButtonVariant::Secondary } else { ButtonVariant::Ghost },
                    size: ButtonSize::Xs,
                    onclick: move |_| { let _ = workspace.write().set_diff_view(DiffView::WordInline); },
                    {loc.t("Word Inline", "词级行内")}
                  }
                  Button {
                    variant: if diff.view == DiffView::Unified { ButtonVariant::Secondary } else { ButtonVariant::Ghost },
                    size: ButtonSize::Xs,
                    onclick: move |_| { let _ = workspace.write().set_diff_view(DiffView::Unified); },
                    {loc.t("Unified", "统一视图")}
                  }
                }
              }
              div {
                class: "studio-form-row-3",
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Filename", "文件名")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "text",
                    value: "{filename}",
                    oninput: move |ev: FormEvent| {
                      let _ = workspace.write().set_diff_filename(ev.value());
                    },
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Language", "语言")} }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": loc.t("Diff language", "差异语言"),
                    on_value_change: move |val: String| {
                      let _ = workspace.write().set_diff_language(val);
                    },
                    for (id, lbl) in lang_opts {
                      NativeSelectOption {
                        key: "{id}",
                        value: id.clone(),
                        selected: diff.language.eq_ignore_ascii_case(&id),
                        "{lbl}"
                      }
                    }
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Start Line", "起始行号")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "number",
                    min: "1",
                    value: "{line_start_str}",
                    oninput: move |ev: FormEvent| {
                      if let Ok(n) = ev.value().trim().parse::<u32>() {
                        let _ = workspace.write().set_diff_line_start(n);
                      }
                    },
                  }
                }
              }
              if is_patch_mode {
                div {
                  class: "studio-form-field",
                  div {
                    class: "studio-form-label-row",
                    span { class: "studio-form-label", {loc.t("Unified Patch", "Unified 补丁")} }
                    span {
                      class: "studio-line-range-badge",
                      "data-testid": "studio-line-range-badge",
                      "{patch_range_text}"
                    }
                  }
                  HighlightedCodeEditor {
                    value: patch_code,
                    language: "diff".to_owned(),
                    line_start: 1,
                    theme_preset,
                    dark_chrome,
                    tab_size,
                    testid: "studio-input-diff-patch".to_owned(),
                    on_input: move |val: String| {
                      let _ = workspace.write().set_diff_patch(val);
                    },
                  }
                }
              } else {
                div {
                  class: "studio-form-field",
                  div {
                    class: "studio-form-label-row",
                    span { class: "studio-form-label", {loc.t("Before (Removed)", "修改前（删除）")} }
                    span {
                      class: "studio-line-range-badge",
                      "{before_range_text}"
                    }
                  }
                  HighlightedCodeEditor {
                    value: before_code,
                    language: diff_lang.clone(),
                    line_start: diff_line_start,
                    theme_preset,
                    dark_chrome,
                    tab_size,
                    compact: true,
                    testid: "studio-input-diff-before".to_owned(),
                    on_input: move |val: String| {
                      let _ = workspace.write().set_diff_before(val);
                    },
                  }
                }
                div {
                  class: "studio-form-field",
                  div {
                    class: "studio-form-label-row",
                    span { class: "studio-form-label", {loc.t("After (Added)", "修改后（新增）")} }
                    span {
                      class: "studio-line-range-badge",
                      "data-testid": "studio-line-range-badge",
                      "{after_range_text}"
                    }
                  }
                  HighlightedCodeEditor {
                    value: after_code,
                    language: diff_lang,
                    line_start: diff_line_start,
                    theme_preset,
                    dark_chrome,
                    tab_size,
                    focused_lines: focused_for_editor,
                    compact: true,
                    testid: "studio-input-diff-after".to_owned(),
                    on_input: move |val: String| {
                      let _ = workspace.write().set_diff_after(val);
                    },
                  }
                }
              }
            }
          }
        }
        Card::Sequence(seq) => {
          let filename = seq.filename.clone().unwrap_or_default();
          let lang_opts = language_options_for(&seq.language);
          let line_start_str = seq.line_start.to_string();
          let seq_fps = seq.fps;
          let seq_progress_badge = seq.progress_badge;
          let total_steps = seq.steps.len();
          let step = seq.steps.get(active_step);
          let step_id = step.map(|s| s.id.clone()).unwrap_or_default();
          let step_title = step.and_then(|s| s.title.clone()).unwrap_or_default();
          let step_narration = step.and_then(|s| s.narration.clone()).unwrap_or_default();
          let step_narration_est_ms = if step_narration.trim().is_empty() {
            None
          } else {
            Some(estimate_narration_duration_ms(&step_narration))
          };
          let narrated_steps_count = seq
            .steps
            .iter()
            .filter(|s| s.narration.as_deref().is_some_and(|n| !n.trim().is_empty()))
            .count();
          let step_filename = step.and_then(|s| s.filename.clone()).unwrap_or_default();
          let step_lang_override = step.and_then(|s| s.language.clone()).unwrap_or_default();
          let step_lang_opts = language_options_for(if step_lang_override.is_empty() {
            &seq.language
          } else {
            &step_lang_override
          });
          let step_cover = step.and_then(|s| s.cover.clone());
          let step_is_cover = step_cover.is_some();
          let step_duration = step.and_then(|s| s.duration_ms).unwrap_or(3000);
          let step_transition = step.map_or(TransitionKind::MagicMove, |s| s.transition);
          let step_transition_ms = step.map_or(650, |s| s.transition_ms);
          let step_cam_mode = step
            .and_then(|s| s.camera.as_ref())
            .map_or(CameraMode::Fit, |c| c.mode);
          let step_cam_zoom = step
            .and_then(|s| s.camera.as_ref())
            .and_then(|c| c.zoom)
            .unwrap_or(1.15);
          let inherits_code = step.is_some_and(|s| s.code.is_none() && s.cover.is_none());
          let effective_code = if step_is_cover {
            String::new()
          } else {
            seq
              .steps
              .iter()
              .take(active_step + 1)
              .rev()
              .find_map(|s| s.code.as_deref())
              .unwrap_or("")
              .to_owned()
          };
          let seq_line_start = seq.line_start;
          let seq_lang = seq.resolved_language(active_step).to_owned();
          let (seq_s, seq_e, seq_n) =
            highlight::compute_line_range(&effective_code, seq_line_start);
          let seq_range_text = loc.line_range_badge(seq_s, seq_e, seq_n);
          let focused_for_editor = focused_ranges.clone();
          let step_summaries: Vec<(usize, String, String, bool)> = seq
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
              let heading = s
                .cover
                .as_ref()
                .map(|c| c.title.clone())
                .or_else(|| {
                  s.title
                    .as_deref()
                    .filter(|t| !t.trim().is_empty())
                    .map(ToOwned::to_owned)
                })
                .unwrap_or_else(|| s.id.clone());
              let dur_s = f64::from(s.duration_ms.unwrap_or(3000)) / 1000.0;
              let cam_tag = if s
                .camera
                .as_ref()
                .is_some_and(|c| c.mode == CameraMode::FocusZoom)
              {
                loc.t(" · zoom", " · 推镜")
              } else {
                ""
              };
              let kind_tag = if s.cover.is_some() {
                loc.t(" · cover", " · 封面")
              } else if s.code.is_none() {
                loc.t(" · inherit", " · 继承")
              } else {
                ""
              };
              let narr_tag = if s.narration.as_deref().is_some_and(|n| !n.trim().is_empty()) {
                loc.t(" · VO", " · 旁白")
              } else {
                ""
              };
              let meta = format!(
                "{} · {dur_s:.1}s{cam_tag}{kind_tag}{narr_tag}",
                transition_id(s.transition)
              );
              (i, heading, meta, i == active_step)
            })
            .collect();
          rsx! {
            div {
              class: "studio-section",
              "data-testid": "studio-sequence-steps",
              div {
                class: "flex items-center justify-between gap-2",
                div {
                  class: "studio-section-title",
                  {format!("{} ({total_steps})", loc.t("Storyboard Steps", "分镜步骤"))}
                }
                div {
                  class: "flex items-center gap-1.5",
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": loc.t("Sequence FPS", "分镜帧率"),
                    on_value_change: move |val: String| {
                      if let Ok(fps) = val.parse::<u16>() {
                        let _ = workspace.write().set_sequence_fps(fps);
                      }
                    },
                    for fps_opt in [15_u16, 24, 30, 60] {
                      NativeSelectOption {
                        key: "fps-{fps_opt}",
                        value: fps_opt.to_string(),
                        selected: seq_fps == fps_opt,
                        "{fps_opt} fps"
                      }
                    }
                  }
                  Button {
                    variant: ButtonVariant::Primary,
                    size: ButtonSize::Xs,
                    "data-testid": "studio-seq-add-step-btn",
                    onclick: move |_| {
                      let _ = workspace.write().add_sequence_step(active_step);
                    },
                    {loc.t("+ Step", "+ 步骤")}
                  }
                }
              }

              div {
                class: "studio-kv",
                span { class: "studio-kv-key", {loc.t("Carousel Progress Badge (01 / 0N)", "连载页码进度徽章 (01 / 0N)")} }
                Switch {
                  checked: seq_progress_badge,
                  size: SwitchSize::Sm,
                  "data-testid": "studio-seq-progress-badge",
                  on_checked_change: move |checked: bool| {
                    let _ = workspace.write().set_sequence_progress_badge(checked);
                  },
                }
              }

              div {
                class: "studio-kv",
                span {
                  class: "studio-kv-key",
                  {if loc == UiLocale::Zh {
                    format!("旁白驱动步长 ({narrated_steps_count}/{total_steps} 步)")
                  } else {
                    format!("Narration Timing ({narrated_steps_count}/{total_steps} steps)")
                  }}
                }
                Button {
                  variant: ButtonVariant::Outline,
                  size: ButtonSize::Xs,
                  disabled: narrated_steps_count == 0,
                  "data-testid": "studio-seq-auto-time-narration",
                  onclick: move |_| {
                    let _ = workspace.write().apply_narration_auto_timing();
                  },
                  {loc.t("Auto-Time from Narration", "按旁白自动排定步长")}
                }
              }

              div {
                class: "studio-step-list",
                for (idx, heading, meta, is_active) in step_summaries {
                  div {
                    key: "seq-step-row-{idx}",
                    class: "studio-step-row",
                    "data-testid": "studio-seq-step-{idx}",
                    "data-active": if is_active { "true" } else { "false" },
                    button {
                      r#type: "button",
                      class: "studio-step-select",
                      onclick: move |_| {
                        let _ = workspace.write().select_step(idx);
                      },
                      span { class: "studio-step-num", "{idx + 1}" }
                      div {
                        class: "studio-step-text",
                        span { class: "studio-step-title", "{heading}" }
                        span { class: "studio-step-meta", "{meta}" }
                      }
                    }
                    div {
                      class: "studio-step-actions",
                      Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Xs,
                        disabled: idx == 0,
                        title: loc.t("Move step up", "上移步骤"),
                        onclick: move |_| {
                          let _ = workspace.write().move_sequence_step(idx, -1);
                        },
                        "↑"
                      }
                      Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Xs,
                        disabled: idx + 1 >= total_steps,
                        title: loc.t("Move step down", "下移步骤"),
                        onclick: move |_| {
                          let _ = workspace.write().move_sequence_step(idx, 1);
                        },
                        "↓"
                      }
                      Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Xs,
                        title: loc.t("Duplicate step", "复制步骤"),
                        onclick: move |_| {
                          let _ = workspace.write().duplicate_sequence_step(idx);
                        },
                        {loc.t("Copy", "复制")}
                      }
                      Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Xs,
                        disabled: total_steps <= 2,
                        title: loc.t("Delete step (minimum 2 steps)", "删除步骤（至少保留 2 步）"),
                        onclick: move |_| {
                          let _ = workspace.write().remove_sequence_step(idx);
                        },
                        "×"
                      }
                    }
                  }
                }
              }
            }

            div {
              class: "studio-section",
              "data-testid": "studio-visual-content",
              div {
                class: "flex items-center justify-between gap-2",
                div {
                  class: "studio-section-title",
                  {format!("{} {} / {}", loc.t("Active Step", "当前步骤"), active_step + 1, total_steps)}
                }
                Badge {
                  variant: BadgeVariant::Secondary,
                  size: BadgeSize::Sm,
                  "{step_id}"
                }
              }
              div {
                class: "studio-form-row-3",
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Shared File", "共享文件名")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "text",
                    value: "{filename}",
                    oninput: move |ev: FormEvent| {
                      let _ = workspace.write().set_sequence_filename(ev.value());
                    },
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Language", "语言")} }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": loc.t("Sequence language", "分镜语言"),
                    on_value_change: move |val: String| {
                      let _ = workspace.write().set_sequence_language(val);
                    },
                    for (id, lbl) in lang_opts {
                      NativeSelectOption {
                        key: "{id}",
                        value: id.clone(),
                        selected: seq.language.eq_ignore_ascii_case(&id),
                        "{lbl}"
                      }
                    }
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Start Line", "起始行号")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "number",
                    min: "1",
                    value: "{line_start_str}",
                    oninput: move |ev: FormEvent| {
                      if let Ok(n) = ev.value().trim().parse::<u32>() {
                        let _ = workspace.write().set_sequence_line_start(n);
                      }
                    },
                  }
                }
              }
              div {
                class: "studio-form-row-2",
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Step File Override", "单步文件名（多文件 Tab）")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "text",
                    placeholder: loc.t("Inherit shared file", "默认继承共享文件名"),
                    value: "{step_filename}",
                    oninput: move |ev: FormEvent| {
                      let _ = workspace.write().set_active_step_filename(ev.value());
                    },
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Step Language", "单步语法高亮")} }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "data-testid": "studio-step-lang-select",
                    "aria-label": loc.t("Step language override", "单步语法高亮覆盖"),
                    on_value_change: move |val: String| {
                      let _ = workspace.write().set_active_step_language(val);
                    },
                    NativeSelectOption {
                      value: String::new(),
                      selected: step_lang_override.is_empty(),
                      {format!("{} ({})", loc.t("Inherit", "继承"), seq_lang)}
                    }
                    for (id, lbl) in step_lang_opts {
                      NativeSelectOption {
                        key: "step-lang-{id}",
                        value: id.clone(),
                        selected: !step_lang_override.is_empty()
                          && step_lang_override.eq_ignore_ascii_case(&id),
                        "{lbl}"
                      }
                    }
                  }
                }
              }
              div {
                class: "studio-form-row-2",
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Step Subtitle", "步骤副标题")} }
                  input {
                    class: "studio-form-input",
                    "data-testid": "studio-input-step-title",
                    r#type: "text",
                    placeholder: loc.t("Step heading...", "步骤说明标题..."),
                    value: "{step_title}",
                    oninput: move |ev: FormEvent| {
                      let _ = workspace.write().set_active_step_title(ev.value());
                    },
                  }
                }
                div {
                  class: "studio-kv",
                  span { class: "studio-form-label", {loc.t("Cover Slide Step", "排版封面页步骤")} }
                  Switch {
                    checked: step_is_cover,
                    size: SwitchSize::Sm,
                    "data-testid": "studio-step-cover-toggle",
                    on_checked_change: move |checked: bool| {
                      let _ = workspace.write().set_active_step_cover_enabled(checked);
                    },
                  }
                }
              }

              // Narration script authoring + live speaking duration estimate.
              div {
                class: "studio-form-field",
                div {
                  class: "studio-form-label-row",
                  span { class: "studio-form-label", {loc.t("Narration Script (VO / Subtitles)", "分镜旁白脚本（字幕 / 配音）")} }
                  if let Some(est_ms) = step_narration_est_ms {
                    span {
                      class: "studio-line-range-badge",
                      "data-testid": "studio-narration-est-badge",
                      {format!("~{:.1}s", est_ms as f64 / 1000.0)}
                    }
                  }
                }
                textarea {
                  class: "studio-form-textarea",
                  rows: "3",
                  "data-testid": "studio-input-step-narration",
                  placeholder: loc.t(
                    "Optional spoken script for this step (auto-estimates duration & exports .srt / TTS manifest)...",
                    "输入本步骤旁白口播文案（自动估算朗读时长，可一键排定步长并导出 .srt 字幕与 TTS 清单）...",
                  ),
                  value: "{step_narration}",
                  oninput: move |ev: FormEvent| {
                    let _ = workspace.write().set_active_step_narration(ev.value());
                  },
                }
              }

              // Timing, Transition & Camera controls for the active storyboard step.
              div {
                class: "studio-form-row-3",
                "data-testid": "studio-seq-step-controls",
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Transition", "过渡动效")} }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": loc.t("Step transition", "步骤过渡动效"),
                    on_value_change: move |val: String| {
                      if let Some(tr) = parse_transition(&val) {
                        let _ = workspace.write().set_active_step_timing(None, Some(tr), None);
                      }
                    },
                    for (id, _, tr) in TRANSITION_OPTIONS {
                      NativeSelectOption {
                        key: "tr-{id}",
                        value: id.to_owned(),
                        selected: step_transition == tr,
                        "{loc.transition_label(tr)}"
                      }
                    }
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Duration (ms)", "停留时长 (ms)")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "number",
                    min: "600",
                    step: "200",
                    value: "{step_duration}",
                    oninput: move |ev: FormEvent| {
                      if let Ok(ms) = ev.value().trim().parse::<u32>() {
                        let _ = workspace.write().set_active_step_timing(Some(ms), None, None);
                      }
                    },
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Morph (ms)", "过渡耗时 (ms)")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "number",
                    min: "0",
                    step: "50",
                    value: "{step_transition_ms}",
                    oninput: move |ev: FormEvent| {
                      if let Ok(ms) = ev.value().trim().parse::<u32>() {
                        let _ = workspace.write().set_active_step_timing(None, None, Some(ms));
                      }
                    },
                  }
                }
              }

              div {
                class: "studio-form-row-2",
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Camera Mode", "镜头模式")} }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": loc.t("Step camera mode", "步骤镜头模式"),
                    on_value_change: move |val: String| {
                      let next_mode = if val == "focus-zoom" {
                        CameraMode::FocusZoom
                      } else {
                        CameraMode::Fit
                      };
                      let _ = workspace.write().set_active_step_camera(next_mode, Some(step_cam_zoom));
                    },
                    NativeSelectOption {
                      value: "fit".to_owned(),
                      selected: step_cam_mode == CameraMode::Fit,
                      {loc.t("Fit Canvas", "适配画布")}
                    }
                    NativeSelectOption {
                      value: "focus-zoom".to_owned(),
                      selected: step_cam_mode == CameraMode::FocusZoom,
                      {loc.t("Focus Zoom (Push-in)", "聚焦推镜头")}
                    }
                  }
                }
                if step_cam_mode == CameraMode::FocusZoom {
                  label {
                    class: "studio-form-field",
                    span { class: "studio-form-label", {loc.t("Zoom Factor (1.0–2.0)", "推镜倍率 (1.0–2.0)")} }
                    input {
                      class: "studio-form-input studio-form-mono",
                      r#type: "number",
                      min: "1.0",
                      max: "2.0",
                      step: "0.05",
                      value: "{step_cam_zoom:.2}",
                      oninput: move |ev: FormEvent| {
                        if let Ok(z) = ev.value().trim().parse::<f32>() {
                          let _ = workspace
                            .write()
                            .set_active_step_camera(CameraMode::FocusZoom, Some(z));
                        }
                      },
                    }
                  }
                } else if active_step > 0 {
                  div {
                    class: "studio-kv",
                    span { class: "studio-form-label", {loc.t("Inherit Code", "继承前步代码")} }
                    Switch {
                      checked: inherits_code,
                      size: SwitchSize::Sm,
                      on_checked_change: move |checked: bool| {
                        let _ = workspace.write().set_active_step_inherit_code(checked);
                      },
                    }
                  }
                }
              }

              if let Some(cover) = step_cover {
                {
                  let cov_eyebrow = cover.eyebrow.unwrap_or_default();
                  let cov_title = cover.title;
                  let cov_sub = cover.subtitle.unwrap_or_default();
                  let cov_tags = cover.tags.join(", ");
                  let cov_tone = cover.tone;
                  rsx! {
                    div {
                      class: "studio-item-list",
                      "data-testid": "studio-cover-editor",
                      div {
                        class: "studio-form-row-2",
                        label {
                          class: "studio-form-field",
                          span { class: "studio-form-label", {loc.t("Cover Eyebrow", "顶部标签眉题")} }
                          input {
                            class: "studio-form-input",
                            r#type: "text",
                            placeholder: loc.t("RUST PLAYBOOK · #01", "RUST 避坑指南 · #01"),
                            value: "{cov_eyebrow}",
                            oninput: move |ev: FormEvent| {
                              let val = ev.value();
                              let _ = workspace.write().update_active_step_cover(
                                Some("cover.eyebrow"),
                                "Edit Cover Eyebrow",
                                |c| {
                                  c.eyebrow = if val.trim().is_empty() { None } else { Some(val) };
                                },
                              );
                            },
                          }
                        }
                        label {
                          class: "studio-form-field",
                          span { class: "studio-form-label", {loc.t("Cover Tone", "封面主题色")} }
                          NativeSelect {
                            size: NativeSelectSize::Sm,
                            "aria-label": loc.t("Cover tone", "封面主题色"),
                            on_value_change: move |val: String| {
                              if let Some(t) = parse_tone(&val) {
                                let _ = workspace.write().update_active_step_cover(
                                  None,
                                  "Change Cover Tone",
                                  |c| c.tone = t,
                                );
                              }
                            },
                            for (id, _, t) in TONE_OPTIONS {
                              NativeSelectOption {
                                key: "cov-tone-{id}",
                                value: id.to_owned(),
                                selected: cov_tone == t,
                                "{loc.tone_label(t)}"
                              }
                            }
                          }
                        }
                      }
                      label {
                        class: "studio-form-field",
                        span { class: "studio-form-label", {loc.t("Cover Headline", "封面大标题")} }
                        input {
                          class: "studio-form-input",
                          "data-testid": "studio-cover-title-input",
                          r#type: "text",
                          value: "{cov_title}",
                          oninput: move |ev: FormEvent| {
                            let val = ev.value();
                            let _ = workspace.write().update_active_step_cover(
                              Some("cover.title"),
                              "Edit Cover Headline",
                              |c| c.title = val,
                            );
                          },
                        }
                      }
                      label {
                        class: "studio-form-field",
                        span { class: "studio-form-label", {loc.t("Cover Subtitle", "封面副标题")} }
                        input {
                          class: "studio-form-input",
                          r#type: "text",
                          value: "{cov_sub}",
                          oninput: move |ev: FormEvent| {
                            let val = ev.value();
                            let _ = workspace.write().update_active_step_cover(
                              Some("cover.subtitle"),
                              "Edit Cover Subtitle",
                              |c| {
                                c.subtitle = if val.trim().is_empty() { None } else { Some(val) };
                              },
                            );
                          },
                        }
                      }
                      label {
                        class: "studio-form-field",
                        span { class: "studio-form-label", {loc.t("Cover Tags (comma-separated)", "封面标签（逗号分隔）")} }
                        input {
                          class: "studio-form-input",
                          r#type: "text",
                          placeholder: "Rust, Tokio, Async",
                          value: "{cov_tags}",
                          oninput: move |ev: FormEvent| {
                            let tags: Vec<String> = ev
                              .value()
                              .split([',', '，'])
                              .map(|s| s.trim().to_owned())
                              .filter(|s| !s.is_empty())
                              .collect();
                            let _ = workspace.write().update_active_step_cover(
                              Some("cover.tags"),
                              "Edit Cover Tags",
                              |c| c.tags = tags,
                            );
                          },
                        }
                      }
                    }
                  }
                }
              } else {
                div {
                  class: "studio-form-label-row",
                  span {
                    class: "studio-form-label",
                    if inherits_code {
                      {loc.t("Step Code (Inherited — edit to customize)", "步骤代码（已继承前步 — 直接编辑即可自定义）")}
                    } else {
                      {loc.t("Step Code", "步骤代码")}
                    }
                  }
                  div {
                    class: "flex items-center gap-1.5",
                    span {
                      class: "studio-line-range-badge",
                      "data-testid": "studio-line-range-badge",
                      "{seq_range_text}"
                    }
                    if !inherits_code && active_step > 0 {
                      Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Xs,
                        onclick: move |_| {
                          let _ = workspace.write().set_active_step_inherit_code(true);
                        },
                        {loc.t("Inherit Prev", "恢复继承")}
                      }
                    }
                  }
                }
                HighlightedCodeEditor {
                  value: effective_code,
                  language: seq_lang,
                  line_start: seq_line_start,
                  theme_preset,
                  dark_chrome,
                  tab_size,
                  focused_lines: focused_for_editor,
                  compact: true,
                  testid: "studio-input-code".to_owned(),
                  on_input: move |val: String| {
                    let _ = workspace.write().set_active_step_code(Some(val));
                  },
                }
              }
            }
          }
        }
      }

      // 3. WYSIWYG Focus Highlighting (`focus`) with semantic match/range line picker.
      div {
        class: "studio-section",
        "data-testid": "studio-visual-focus",
        div {
          class: "flex items-center justify-between gap-2",
          div {
            class: "studio-section-title",
            {loc.t("Focus Highlights (Semantic Anchors)", "显著高亮（语义锚点）")}
          }
          if pane_snap.focus.is_some() {
            Button {
              variant: ButtonVariant::Ghost,
              size: ButtonSize::Xs,
              onclick: move |_| {
                let _ = workspace.write().clear_focus(active_scope);
              },
              {loc.t("Clear", "清空")}
            }
          }
        }

        if let Some(ref fspec) = pane_snap.focus {
          {
            let cur_mode = fspec.mode;
            let ctx_val = fspec
              .context_lines
              .map_or_else(String::new, |n| n.to_string());
            rsx! {
              div {
                class: "studio-form-row-2",
                div {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Emphasis Mode", "强调模式")} }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": loc.t("Focus mode", "强调模式"),
                    "data-testid": "studio-focus-mode-select",
                    on_value_change: move |val: String| {
                      if let Some(m) = parse_focus_mode(&val) {
                        let _ = workspace.write().set_focus_mode(active_scope, m);
                      }
                    },
                    for (id, _, m) in FOCUS_MODE_OPTIONS {
                      NativeSelectOption {
                        key: "{id}",
                        value: id.to_owned(),
                        selected: cur_mode == m,
                        "{loc.focus_mode_label(m)}"
                      }
                    }
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Auto-Fold Context", "上下文自动折叠")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "number",
                    min: "0",
                    max: "20",
                    placeholder: loc.t("Off", "关闭"),
                    value: "{ctx_val}",
                    oninput: move |ev: FormEvent| {
                      let raw = ev.value();
                      if raw.trim().is_empty() {
                        let _ = workspace.write().set_focus_context_lines(active_scope, None);
                      } else if let Ok(n) = raw.trim().parse::<u16>() {
                        let _ = workspace.write().set_focus_context_lines(active_scope, Some(n));
                      }
                    },
                  }
                }
              }
            }
          }
        }

        // Clickable line picker + explicit start/end line range inputs for semantic focus / annotation / fold.
        if !pane_snap.lines.is_empty() {
          {
            let min_line = pane_snap.line_start.max(1);
            let max_line = min_line.saturating_add(total_lines.saturating_sub(1) as u32);
            let sel_start_str = sel_range
              .map(|(a, _)| min_line.saturating_add(a as u32).to_string())
              .unwrap_or_default();
            let sel_end_str = sel_range
              .map(|(_, b)| min_line.saturating_add(b as u32).to_string())
              .unwrap_or_default();
            rsx! {
              div {
                class: "studio-line-picker",
                "data-testid": "studio-line-picker",
                for idx in 0..pane_snap.lines.len() {
                  {
                    let display_no = pane_snap.line_start.saturating_add(idx as u32);
                    let in_sel = sel_range.is_some_and(|(a, b)| idx >= a && idx <= b);
                    let focus_hit = focus_line_map
                      .iter()
                      .find(|(s, e, _, _)| idx >= *s && idx <= *e);
                    let hit_badge = focus_hit.and_then(|(_, _, _, b)| b.clone());
                    let hit_tone = focus_hit.map(|(_, _, t, _)| tone_id(*t));
                    let preview_html = picker_line_html
                      .get(idx)
                      .map_or(" ", String::as_str);
                    rsx! {
                      button {
                        key: "pick-line-{idx}",
                        r#type: "button",
                        class: "studio-pick-row",
                        "data-selected": if in_sel { "true" } else { "false" },
                        "data-focused": if focus_hit.is_some() { "true" } else { "false" },
                        "data-tone": hit_tone.unwrap_or("none"),
                        title: loc.t(
                          "Click to select line; Shift+click or type Start/End below for a range",
                          "点击选择单行；Shift+点击或在下方输入开始/结束行号选择多行范围",
                        ),
                        onclick: move |ev: MouseEvent| {
                          if ev.modifiers().shift() && picker_anchor().is_some() {
                            picker_end.set(Some(idx));
                          } else if picker_anchor() == Some(idx) && picker_end().is_none() {
                            picker_anchor.set(None);
                          } else {
                            picker_anchor.set(Some(idx));
                            picker_end.set(None);
                          }
                        },
                        span { class: "studio-pick-ln", "{display_no}" }
                        span {
                          class: "studio-pick-code",
                          dangerous_inner_html: "{preview_html}",
                        }
                        if let Some(b) = hit_badge {
                          span { class: "studio-pick-badge", "{b}" }
                        }
                      }
                    }
                  }
                }
              }
              div {
                class: "studio-range-bar",
                "data-testid": "studio-focus-range-picker",
                label {
                  class: "studio-range-input-group",
                  span { class: "studio-form-label", {loc.t("Start", "开始行")} }
                  input {
                    class: "studio-form-input studio-form-mono studio-range-num",
                    "data-testid": "studio-focus-start-input",
                    r#type: "number",
                    min: "{min_line}",
                    max: "{max_line}",
                    placeholder: "{min_line}",
                    value: "{sel_start_str}",
                    oninput: move |ev: FormEvent| {
                      let raw = ev.value();
                      if raw.trim().is_empty() {
                        picker_anchor.set(None);
                        picker_end.set(None);
                      } else if let Ok(n) = raw.trim().parse::<u32>()
                        && n >= min_line
                        && n <= max_line
                      {
                        let start_idx = n.saturating_sub(min_line) as usize;
                        picker_anchor.set(Some(start_idx));
                        if let Some(e) = picker_end()
                          && e < start_idx
                        {
                          picker_end.set(Some(start_idx));
                        }
                      }
                    },
                    onchange: move |ev: FormEvent| {
                      if let Ok(n) = ev.value().trim().parse::<u32>() {
                        let clamped = n.clamp(min_line, max_line);
                        let start_idx = clamped.saturating_sub(min_line) as usize;
                        picker_anchor.set(Some(start_idx));
                        if let Some(e) = picker_end()
                          && e < start_idx
                        {
                          picker_end.set(Some(start_idx));
                        }
                      }
                    },
                  }
                }
                span { class: "studio-range-dash", "–" }
                label {
                  class: "studio-range-input-group",
                  span { class: "studio-form-label", {loc.t("End", "结束行")} }
                  input {
                    class: "studio-form-input studio-form-mono studio-range-num",
                    "data-testid": "studio-focus-end-input",
                    r#type: "number",
                    min: "{min_line}",
                    max: "{max_line}",
                    placeholder: "{max_line}",
                    value: "{sel_end_str}",
                    oninput: move |ev: FormEvent| {
                      let raw = ev.value();
                      if raw.trim().is_empty() {
                        picker_end.set(None);
                      } else if let Ok(n) = raw.trim().parse::<u32>()
                        && n >= min_line
                        && n <= max_line
                      {
                        let end_idx = n.saturating_sub(min_line) as usize;
                        if picker_anchor().is_none() {
                          picker_anchor.set(Some(0));
                        }
                        picker_end.set(Some(end_idx));
                      }
                    },
                    onchange: move |ev: FormEvent| {
                      if let Ok(n) = ev.value().trim().parse::<u32>() {
                        let clamped = n.clamp(min_line, max_line);
                        let end_idx = clamped.saturating_sub(min_line) as usize;
                        if picker_anchor().is_none() {
                          picker_anchor.set(Some(0));
                        }
                        picker_end.set(Some(end_idx));
                      }
                    },
                  }
                }
                div {
                  class: "studio-inline-select",
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": loc.t("New highlight tone", "高亮色系"),
                    on_value_change: move |val: String| {
                      if let Some(t) = parse_tone(&val) {
                        new_focus_tone.set(t);
                      }
                    },
                    for (id, _, t) in TONE_OPTIONS {
                      NativeSelectOption {
                        key: "new-tone-{id}",
                        value: id.to_owned(),
                        selected: new_focus_tone() == t,
                        "{loc.tone_label(t)}"
                      }
                    }
                  }
                }
              }
              div {
                class: "studio-focus-actions",
                Button {
                  variant: ButtonVariant::Primary,
                  size: ButtonSize::Xs,
                  "data-testid": "studio-add-focus-btn",
                  onclick: move |_| {
                    let (s, e) = sel_range.unwrap_or((0, 0));
                    let _ = workspace
                      .write()
                      .add_focus_group_for_lines(active_scope, s, e, new_focus_tone());
                    picker_anchor.set(None);
                    picker_end.set(None);
                  },
                  if let Some((a, b)) = sel_range {
                    if a == b {
                      {format!("{} L{}", loc.t("+ Highlight", "+ 高亮"), pane_snap.line_start + a as u32)}
                    } else {
                      {format!("{} L{}–{}", loc.t("+ Highlight", "+ 高亮"), pane_snap.line_start + a as u32, pane_snap.line_start + b as u32)}
                    }
                  } else {
                    {loc.t("+ Highlight Line", "+ 高亮行")}
                  }
                }
                Button {
                  variant: ButtonVariant::Outline,
                  size: ButtonSize::Xs,
                  "data-testid": "studio-add-ann-btn",
                  onclick: move |_| {
                    let target_line = sel_range.map_or(0, |(a, _)| a);
                    let _ = workspace
                      .write()
                      .add_annotation_for_line(active_scope, target_line, new_focus_tone());
                  },
                  {loc.t("+ Annotate", "+ 标注")}
                }
                if pane_snap.supports_fold {
                  Button {
                    variant: ButtonVariant::Ghost,
                    size: ButtonSize::Xs,
                    "data-testid": "studio-add-fold-btn",
                    title: loc.t(
                      "Collapse selected line(s) behind a semantic fold placeholder",
                      "将选定代码行折叠为语义省略占位条",
                    ),
                    onclick: move |_| {
                      let (s, e) = sel_range.unwrap_or((0, 0));
                      let _ = workspace.write().add_fold_for_lines(active_scope, s, e, None);
                      picker_anchor.set(None);
                      picker_end.set(None);
                    },
                    {loc.t("+ Fold", "+ 折叠")}
                  }
                }
                if pane_snap.supports_values {
                  Button {
                    variant: ButtonVariant::Ghost,
                    size: ButtonSize::Xs,
                    "data-testid": "studio-add-value-btn",
                    title: loc.t(
                      "Attach a Live Value Lens pill (e.g. sum = 9) to the selected line",
                      "在所选代码行尾挂载实时变量追踪气泡（例如 sum = 9）",
                    ),
                    onclick: move |_| {
                      let target_line = sel_range.map_or(0, |(a, _)| a);
                      let _ = workspace.write().add_value_lens_for_line(
                        active_scope,
                        target_line,
                        new_focus_tone(),
                      );
                    },
                    {loc.t("+ Value", "+ 变量值")}
                  }
                }
                if pane_snap.supports_cursor {
                  Button {
                    variant: ButtonVariant::Ghost,
                    size: ButtonSize::Xs,
                    "data-testid": "studio-set-cursor-btn",
                    title: loc.t(
                      "Place the debugger ▶ execution pointer on the selected line",
                      "在所选代码行号槽放置 ▶ 执行指针",
                    ),
                    onclick: move |_| {
                      let target_line = sel_range.map_or(0, |(a, _)| a);
                      let _ = workspace
                        .write()
                        .set_cursor_for_line(active_scope, target_line);
                    },
                    {loc.t("+ Cursor ▶", "+ 指针 ▶")}
                  }
                }
              }
            }
          }

          if let Some(ref cur_anchor) = pane_snap.cursor {
            {
              let cur_desc = format_anchor_summary(cur_anchor);
              let cur_status =
                resolve_anchor_badge(cur_anchor, &pane_snap.lines, pane_snap.line_start);
              rsx! {
                div {
                  class: "flex items-center justify-between gap-2",
                  "data-testid": "studio-active-cursor",
                  div {
                    class: "flex items-center gap-1 min-w-0",
                    span { class: "studio-form-label", {loc.t("▶ Cursor:", "▶ 执行指针:")} }
                    span { class: "studio-anchor-chip", "{cur_desc}" }
                    match &cur_status {
                      Ok(loc_str) => rsx! {
                        span { class: "studio-anchor-status is-ok", "✓ {loc_str}" }
                      },
                      Err(_) => rsx! {
                        span { class: "studio-anchor-status is-err", {loc.t("! No match", "! 未匹配")} }
                      },
                    }
                  }
                  Button {
                    variant: ButtonVariant::Ghost,
                    size: ButtonSize::Xs,
                    onclick: move |_| {
                      let _ = workspace.write().clear_cursor(active_scope);
                    },
                    {loc.t("Clear", "清除")}
                  }
                }
              }
            }
          }

          if !selected_line_tokens.is_empty() || !custom_token_input().is_empty() {
            div {
              class: "studio-token-bar",
              "data-testid": "studio-token-quickbar",
              if !selected_line_tokens.is_empty() {
                div {
                  class: "studio-token-chips",
                  for (tok_idx, tok) in selected_line_tokens.iter().enumerate() {
                    {
                      let tok_val = tok.clone();
                      let hint_line = sel_range.map(|(a, _)| a);
                      rsx! {
                        button {
                          key: "tok-{tok_idx}",
                          r#type: "button",
                          class: "studio-token-chip",
                          "data-testid": "studio-token-chip-{tok_idx}",
                          title: format!("{}: `{tok_val}`", loc.t("Attach semantic token callout to", "为该词元添加语义气泡标注")),
                          onclick: move |_| {
                            let _ = workspace.write().add_annotation_for_token(
                              active_scope,
                              &tok_val,
                              hint_line,
                              new_focus_tone(),
                            );
                          },
                          "+ {tok}"
                        }
                      }
                    }
                  }
                }
              }
              div {
                class: "flex items-center gap-1.5",
                input {
                  class: "studio-form-input studio-form-mono",
                  "data-testid": "studio-custom-token-input",
                  r#type: "text",
                  placeholder: loc.t("Exact substring token to annotate...", "输入要标注的精确代码子串..."),
                  value: "{custom_token_input}",
                  oninput: move |ev: FormEvent| custom_token_input.set(ev.value()),
                }
                Button {
                  variant: ButtonVariant::Outline,
                  size: ButtonSize::Xs,
                  disabled: custom_token_input().trim().is_empty(),
                  onclick: move |_| {
                    let tok = custom_token_input();
                    let hint_line = sel_range.map(|(a, _)| a);
                    if workspace
                      .write()
                      .add_annotation_for_token(active_scope, &tok, hint_line, new_focus_tone())
                      .is_ok()
                    {
                      custom_token_input.set(String::new());
                    }
                  },
                  {loc.t("+ Token Note", "+ 词元标注")}
                }
              }
            }
          }
        }

        if let Some(ref fspec) = pane_snap.focus {
          div {
            class: "studio-item-list",
            for (item_idx, item) in fspec.items.iter().enumerate() {
              {
                let anchor_desc = format_anchor_summary(&item.target);
                let cur_tone = item.tone;
                let cur_badge = item.badge.clone().unwrap_or_default();
                let cur_label = item.label.clone().unwrap_or_default();
                let focus_status =
                  resolve_anchor_badge(&item.target, &pane_snap.lines, pane_snap.line_start);
                let min_line = pane_snap.line_start.max(1);
                let max_line = min_line.saturating_add(total_lines.saturating_sub(1) as u32);
                let (cur_start, cur_end) =
                  resolve_anchor_line_bounds(&item.target, &pane_snap.lines, pane_snap.line_start)
                    .unwrap_or((min_line, min_line));
                let cur_start_str = cur_start.to_string();
                let cur_end_str = cur_end.to_string();
                rsx! {
                  div {
                    key: "focus-item-{item_idx}",
                    class: "studio-author-card",
                    "data-testid": "studio-focus-item-{item_idx}",
                    div {
                      class: "flex items-center justify-between gap-1",
                      div {
                        class: "flex items-center gap-1 min-w-0",
                        span { class: "studio-anchor-chip", "{anchor_desc}" }
                        match &focus_status {
                          Ok(loc_str) => rsx! {
                            span { class: "studio-anchor-status is-ok", "✓ {loc_str}" }
                          },
                          Err(_) => rsx! {
                            span { class: "studio-anchor-status is-err", {loc.t("! No match", "! 未匹配")} }
                          },
                        }
                      }
                      Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Xs,
                        onclick: move |_| {
                          let _ = workspace.write().remove_focus_item(active_scope, item_idx);
                        },
                        "×"
                      }
                    }
                    if total_lines > 0 {
                      div {
                        class: "studio-range-bar",
                        "data-testid": "studio-focus-item-range-{item_idx}",
                        label {
                          class: "studio-range-input-group",
                          span { class: "studio-form-label", {loc.t("Start", "开始行")} }
                          input {
                            class: "studio-form-input studio-form-mono studio-range-num",
                            r#type: "number",
                            min: "{min_line}",
                            max: "{max_line}",
                            value: "{cur_start_str}",
                            oninput: move |ev: FormEvent| {
                              if let Ok(n) = ev.value().trim().parse::<u32>()
                                && n >= min_line
                                && n <= max_line
                              {
                                let _ = workspace.write().set_focus_item_line_range(
                                  active_scope,
                                  item_idx,
                                  n,
                                  cur_end.max(n),
                                );
                              }
                            },
                            onchange: move |ev: FormEvent| {
                              if let Ok(n) = ev.value().trim().parse::<u32>() {
                                let clamped = n.clamp(min_line, max_line);
                                let _ = workspace.write().set_focus_item_line_range(
                                  active_scope,
                                  item_idx,
                                  clamped,
                                  cur_end.max(clamped),
                                );
                              }
                            },
                          }
                        }
                        span { class: "studio-range-dash", "–" }
                        label {
                          class: "studio-range-input-group",
                          span { class: "studio-form-label", {loc.t("End", "结束行")} }
                          input {
                            class: "studio-form-input studio-form-mono studio-range-num",
                            r#type: "number",
                            min: "{min_line}",
                            max: "{max_line}",
                            value: "{cur_end_str}",
                            oninput: move |ev: FormEvent| {
                              if let Ok(n) = ev.value().trim().parse::<u32>()
                                && n >= min_line
                                && n <= max_line
                              {
                                let _ = workspace.write().set_focus_item_line_range(
                                  active_scope,
                                  item_idx,
                                  cur_start.min(n),
                                  n,
                                );
                              }
                            },
                            onchange: move |ev: FormEvent| {
                              if let Ok(n) = ev.value().trim().parse::<u32>() {
                                let clamped = n.clamp(min_line, max_line);
                                let _ = workspace.write().set_focus_item_line_range(
                                  active_scope,
                                  item_idx,
                                  cur_start.min(clamped),
                                  clamped,
                                );
                              }
                            },
                          }
                        }
                      }
                    }
                    div {
                      class: "studio-form-row-2",
                      NativeSelect {
                        size: NativeSelectSize::Sm,
                        "aria-label": loc.t("Focus item tone", "高亮项色系"),
                        on_value_change: move |val: String| {
                          if let Some(t) = parse_tone(&val) {
                            let _ = workspace.write().update_focus_item(
                              active_scope,
                              item_idx,
                              None,
                              "Change Focus Tone",
                              |it| it.tone = t,
                            );
                          }
                        },
                        for (id, _, t) in TONE_OPTIONS {
                          NativeSelectOption {
                            key: "fi-{item_idx}-{id}",
                            value: id.to_owned(),
                            selected: cur_tone == t,
                            "{loc.tone_label(t)}"
                          }
                        }
                      }
                      input {
                        class: "studio-form-input studio-form-mono",
                        r#type: "text",
                        placeholder: loc.t("Badge (1, !, ✓)", "徽标 (1, !, ✓)"),
                        value: "{cur_badge}",
                        oninput: move |ev: FormEvent| {
                          let val = ev.value();
                          let key = format!("focus.{item_idx}.badge");
                          let _ = workspace.write().update_focus_item(
                            active_scope,
                            item_idx,
                            Some(&key),
                            "Edit Focus Badge",
                            |it| {
                              it.badge = if val.trim().is_empty() { None } else { Some(val) };
                            },
                          );
                        },
                      }
                    }
                    input {
                      class: "studio-form-input",
                      r#type: "text",
                      placeholder: loc.t("Optional explanation callout...", "可选说明气泡文案..."),
                      value: "{cur_label}",
                      oninput: move |ev: FormEvent| {
                        let val = ev.value();
                        let key = format!("focus.{item_idx}.label");
                        let _ = workspace.write().update_focus_item(
                          active_scope,
                          item_idx,
                          Some(&key),
                          "Edit Focus Label",
                          |it| {
                            it.label = if val.trim().is_empty() { None } else { Some(val) };
                          },
                        );
                      },
                    }
                  }
                }
              }
            }
          }
        }
      }

      // 4. Token Annotations (`annotations`) interactive list.
      div {
        class: "studio-section",
        "data-testid": "studio-visual-annotations",
        div {
          class: "flex items-center justify-between gap-2",
          div {
            class: "studio-section-title",
            {format!("{} ({})", loc.t("Token Annotations", "词元标注"), pane_snap.annotations.len())}
          }
          Button {
            variant: ButtonVariant::Outline,
            size: ButtonSize::Xs,
            onclick: move |_| {
              let target_line = sel_range.map_or(0, |(a, _)| a);
              let _ = workspace
                .write()
                .add_annotation_for_line(active_scope, target_line, new_focus_tone());
            },
            {loc.t("+ Add", "+ 添加")}
          }
        }
        if pane_snap.annotations.is_empty() {
          span {
            class: "text-xs text-muted-foreground",
            {loc.t("Click any line above and press + Annotate to attach a semantic token callout.", "点击上方任意代码行后点「+ 标注」即可挂载行内词元气泡说明。")}
          }
        } else {
          div {
            class: "studio-item-list",
            for (ann_idx, ann) in pane_snap.annotations.iter().enumerate() {
              {
                let ann_id = ann.id.clone();
                let ann_id_reset = ann_id.clone();
                let cur_tone = ann.tone;
                let cur_placement = ann.placement;
                let cur_label = ann.label.clone();
                let match_pattern = match &ann.target {
                  Anchor::Match { pattern, .. } => pattern.clone(),
                  other => format_anchor_summary(other),
                };
                let (dx, dy) = ann_overrides.get(ann_idx).copied().unwrap_or((0.0, 0.0));
                let has_offset = dx.abs() > 0.1 || dy.abs() > 0.1;
                let anchor_status =
                  resolve_anchor_badge(&ann.target, &pane_snap.lines, pane_snap.line_start);
                rsx! {
                  div {
                    key: "ann-item-{ann_id}",
                    class: "studio-author-card",
                    "data-testid": "studio-ann-item-{ann_id}",
                    div {
                      class: "flex items-center justify-between gap-1",
                      div {
                        class: "flex items-center gap-1",
                        span { class: "studio-anchor-chip", "#{ann_id}" }
                        match &anchor_status {
                          Ok(loc_str) => rsx! {
                            span { class: "studio-anchor-status is-ok", "✓ {loc_str}" }
                          },
                          Err(_) => rsx! {
                            span { class: "studio-anchor-status is-err", {loc.t("! No match", "! 未匹配")} }
                          },
                        }
                      }
                      div {
                        class: "flex items-center gap-1",
                        if has_offset {
                          Button {
                            variant: ButtonVariant::Ghost,
                            size: ButtonSize::Xs,
                            title: format!("{} ({dx:+.0}, {dy:+.0})", loc.t("Reset manual drag offset", "重置手工拖拽偏移")),
                            onclick: move |_| {
                              let _ = workspace.write().reset_callout_override(
                                CalloutEntityKind::Annotation,
                                &ann_id_reset,
                              );
                            },
                            {format!("dx {dx:+.0} · {}", loc.t("Reset", "重置"))}
                          }
                        }
                        Button {
                          variant: ButtonVariant::Ghost,
                          size: ButtonSize::Xs,
                          onclick: move |_| {
                            let _ = workspace.write().remove_annotation(active_scope, ann_idx);
                          },
                          "×"
                        }
                      }
                    }
                    label {
                      class: "studio-form-field",
                      span { class: "studio-form-label", {loc.t("Match Token", "匹配词元")} }
                      input {
                        class: "studio-form-input studio-form-mono",
                        r#type: "text",
                        value: "{match_pattern}",
                        oninput: move |ev: FormEvent| {
                          let val = ev.value();
                          if !val.is_empty() {
                            let key = format!("ann.{ann_idx}.match");
                            let _ = workspace.write().update_annotation(
                              active_scope,
                              ann_idx,
                              Some(&key),
                              "Edit Annotation Anchor",
                              |a| {
                                a.target = Anchor::Match {
                                  pattern: val,
                                  occurrence: None,
                                };
                              },
                            );
                          }
                        },
                      }
                    }
                    div {
                      class: "studio-form-row-2",
                      NativeSelect {
                        size: NativeSelectSize::Sm,
                        "aria-label": loc.t("Annotation tone", "标注色系"),
                        on_value_change: move |val: String| {
                          if let Some(t) = parse_tone(&val) {
                            let _ = workspace.write().update_annotation(
                              active_scope,
                              ann_idx,
                              None,
                              "Change Annotation Tone",
                              |a| a.tone = t,
                            );
                          }
                        },
                        for (id, _, t) in TONE_OPTIONS {
                          NativeSelectOption {
                            key: "at-{ann_idx}-{id}",
                            value: id.to_owned(),
                            selected: cur_tone == t,
                            "{loc.tone_label(t)}"
                          }
                        }
                      }
                      NativeSelect {
                        size: NativeSelectSize::Sm,
                        "aria-label": loc.t("Annotation placement", "标注位置"),
                        on_value_change: move |val: String| {
                          if let Some(p) = parse_placement(&val) {
                            let _ = workspace.write().update_annotation(
                              active_scope,
                              ann_idx,
                              None,
                              "Change Annotation Placement",
                              |a| a.placement = p,
                            );
                          }
                        },
                        for (id, _, p) in PLACEMENT_OPTIONS {
                          NativeSelectOption {
                            key: "ap-{ann_idx}-{id}",
                            value: id.to_owned(),
                            selected: cur_placement == p,
                            "{loc.placement_label(p)}"
                          }
                        }
                      }
                    }
                    input {
                      class: "studio-form-input",
                      r#type: "text",
                      placeholder: loc.t("Annotation text...", "标注说明文字..."),
                      value: "{cur_label}",
                      oninput: move |ev: FormEvent| {
                        let val = ev.value();
                        let key = format!("ann.{ann_idx}.label");
                        let _ = workspace.write().update_annotation(
                          active_scope,
                          ann_idx,
                          Some(&key),
                          "Edit Annotation Label",
                          |a| a.label = val,
                        );
                      },
                    }
                  }
                }
              }
            }
          }
        }
      }

      // 4.2. Live Value Lenses (`values`) interactive list.
      if pane_snap.supports_values {
        div {
          class: "studio-section",
          "data-testid": "studio-visual-values",
          div {
            class: "flex items-center justify-between gap-2",
            div {
              class: "studio-section-title",
              {format!("{} ({})", loc.t("Live Value Lenses", "执行追踪气泡"), pane_snap.values.len())}
            }
            Button {
              variant: ButtonVariant::Outline,
              size: ButtonSize::Xs,
              onclick: move |_| {
                let target_line = sel_range.map_or(0, |(a, _)| a);
                let _ = workspace.write().add_value_lens_for_line(
                  active_scope,
                  target_line,
                  new_focus_tone(),
                );
              },
              {loc.t("+ Add", "+ 添加")}
            }
          }
          if pane_snap.values.is_empty() {
            span {
              class: "text-xs text-muted-foreground",
              {loc.t("Attach debugger-style runtime state pills (e.g. left=1, sum=6) to any line end.", "选中任意代码行后点击「+ 变量值」，即可在行尾显示调试器风格的实时变量气泡。")}
            }
          } else {
            div {
              class: "studio-item-list",
              for (val_idx, lens) in pane_snap.values.iter().enumerate() {
                {
                  let anchor_desc = format_anchor_summary(&lens.target);
                  let val_status =
                    resolve_anchor_badge(&lens.target, &pane_snap.lines, pane_snap.line_start);
                  let cur_text = lens.text.clone();
                  let cur_tone = lens.tone;
                  let cur_changed = lens.changed;
                  rsx! {
                    div {
                      key: "val-item-{val_idx}",
                      class: "studio-author-card",
                      "data-testid": "studio-value-item-{val_idx}",
                      div {
                        class: "flex items-center justify-between gap-1",
                        div {
                          class: "flex items-center gap-1 min-w-0",
                          span { class: "studio-anchor-chip", "{anchor_desc}" }
                          match &val_status {
                            Ok(loc_str) => rsx! {
                              span { class: "studio-anchor-status is-ok", "✓ {loc_str}" }
                            },
                            Err(_) => rsx! {
                              span { class: "studio-anchor-status is-err", {loc.t("! No match", "! 未匹配")} }
                            },
                          }
                        }
                        Button {
                          variant: ButtonVariant::Ghost,
                          size: ButtonSize::Xs,
                          onclick: move |_| {
                            let _ = workspace.write().remove_value_lens(active_scope, val_idx);
                          },
                          "×"
                        }
                      }
                      input {
                        class: "studio-form-input studio-form-mono",
                        r#type: "text",
                        placeholder: "sum = 9 (> 7)",
                        value: "{cur_text}",
                        oninput: move |ev: FormEvent| {
                          let val = ev.value();
                          let key = format!("val.{val_idx}.text");
                          let _ = workspace.write().update_value_lens(
                            active_scope,
                            val_idx,
                            Some(&key),
                            "Edit Value Lens Text",
                            |v| v.text = val,
                          );
                        },
                      }
                      div {
                        class: "studio-form-row-2",
                        NativeSelect {
                          size: NativeSelectSize::Sm,
                          "aria-label": loc.t("Value lens tone", "变量气泡色系"),
                          on_value_change: move |val: String| {
                            if let Some(t) = parse_tone(&val) {
                              let _ = workspace.write().update_value_lens(
                                active_scope,
                                val_idx,
                                None,
                                "Change Value Lens Tone",
                                |v| v.tone = t,
                              );
                            }
                          },
                          for (id, _, t) in TONE_OPTIONS {
                            NativeSelectOption {
                              key: "vt-{val_idx}-{id}",
                              value: id.to_owned(),
                              selected: cur_tone == t,
                              "{loc.tone_label(t)}"
                            }
                          }
                        }
                        div {
                          class: "studio-kv",
                          span { class: "studio-form-label", {loc.t("Changed Pulse", "变更脉冲")} }
                          Switch {
                            checked: cur_changed,
                            size: SwitchSize::Sm,
                            on_checked_change: move |checked: bool| {
                              let _ = workspace.write().update_value_lens(
                                active_scope,
                                val_idx,
                                None,
                                "Toggle Value Changed Pulse",
                                |v| v.changed = checked,
                              );
                            },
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

      // 4.3. Algorithm Visual Data-Structure Dock (`visual`) editor.
      if pane_snap.supports_visual {
        {
          let vis_panel = pane_snap.visual.clone();
          let vis_count = vis_panel.as_ref().map_or(0, |p| p.items.len());
          rsx! {
            div {
              class: "studio-section",
              "data-testid": "studio-visual-dock",
              div {
                class: "flex items-center justify-between gap-2",
                div {
                  class: "studio-section-title",
                  {format!("{} ({vis_count})", loc.t("Algorithm Visual Dock", "算法数据结构面板"))}
                }
                if vis_panel.is_some() {
                  Button {
                    variant: ButtonVariant::Ghost,
                    size: ButtonSize::Xs,
                    onclick: move |_| {
                      let _ = workspace.write().clear_visual_panel();
                    },
                    {loc.t("Clear", "清空")}
                  }
                }
              }
              div {
                class: "studio-token-chips",
                for kind in VisualWidgetKind::ALL {
                  button {
                    key: "add-vw-{kind:?}",
                    r#type: "button",
                    class: "studio-token-chip",
                    onclick: move |_| {
                      let _ = workspace.write().add_visual_widget(kind);
                    },
                    "+ {loc.visual_widget_label(kind)}"
                  }
                }
              }
              if let Some(panel) = vis_panel {
                {
                  let cur_place = panel.placement;
                  let cur_title = panel.title.unwrap_or_default();
                  let cur_note = panel.note.unwrap_or_default();
                  rsx! {
                    div {
                      class: "studio-form-row-2",
                      label {
                        class: "studio-form-field",
                        span { class: "studio-form-label", {loc.t("Dock Placement", "停靠方位")} }
                        NativeSelect {
                          size: NativeSelectSize::Sm,
                          "aria-label": loc.t("Visual dock placement", "数据结构面板停靠方位"),
                          on_value_change: move |val: String| {
                            if let Some(p) = parse_visual_placement(&val) {
                              let _ = workspace.write().set_visual_placement(p);
                            }
                          },
                          for (id, p) in VISUAL_PLACEMENT_OPTIONS {
                            NativeSelectOption {
                              key: "vp-{id}",
                              value: id.to_owned(),
                              selected: cur_place == p,
                              "{loc.visual_placement_label(p)}"
                            }
                          }
                        }
                      }
                      label {
                        class: "studio-form-field",
                        span { class: "studio-form-label", {loc.t("Dock Title", "面板标题")} }
                        input {
                          class: "studio-form-input",
                          r#type: "text",
                          placeholder: loc.t("Algorithm State", "算法数据结构状态"),
                          value: "{cur_title}",
                          oninput: move |ev: FormEvent| {
                            let _ = workspace.write().set_visual_title(ev.value());
                          },
                        }
                      }
                    }
                    label {
                      class: "studio-form-field",
                      span { class: "studio-form-label", {loc.t("Invariant Note", "算法不变量说明")} }
                      input {
                        class: "studio-form-input",
                        r#type: "text",
                        placeholder: loc.t("e.g. Target always stays inside [lo..=hi]", "例如：不变量 target 必然位于闭区间 [lo..=hi]"),
                        value: "{cur_note}",
                        oninput: move |ev: FormEvent| {
                          let _ = workspace.write().set_visual_note(ev.value());
                        },
                      }
                    }
                    div {
                      class: "studio-item-list",
                      for (w_idx, widget) in panel.items.iter().enumerate() {
                        {
                          let w_kind_label = match widget {
                            VisualWidget::Array(_) => loc.visual_widget_label(VisualWidgetKind::Array),
                            VisualWidget::Matrix(_) => loc.visual_widget_label(VisualWidgetKind::Matrix),
                            VisualWidget::Stack(_) => loc.visual_widget_label(VisualWidgetKind::Stack),
                            VisualWidget::Queue(_) => loc.visual_widget_label(VisualWidgetKind::Queue),
                            VisualWidget::Map(_) => loc.visual_widget_label(VisualWidgetKind::Map),
                            VisualWidget::List(_) => loc.visual_widget_label(VisualWidgetKind::List),
                            VisualWidget::Tree(_) => loc.visual_widget_label(VisualWidgetKind::Tree),
                            VisualWidget::Graph(_) => loc.visual_widget_label(VisualWidgetKind::Graph),
                          };
                          rsx! {
                            div {
                              key: "vw-item-{w_idx}",
                              class: "studio-author-card",
                              "data-testid": "studio-visual-widget-{w_idx}",
                              div {
                                class: "flex items-center justify-between gap-1",
                                span { class: "studio-anchor-chip", "{w_kind_label}" }
                                Button {
                                  variant: ButtonVariant::Ghost,
                                  size: ButtonSize::Xs,
                                  onclick: move |_| {
                                    let _ = workspace.write().remove_visual_widget(w_idx);
                                  },
                                  "×"
                                }
                              }
                              match widget {
                                VisualWidget::Array(arr) => {
                                  let lbl = arr.label.clone().unwrap_or_default();
                                  let vals_csv = arr.values.join(", ");
                                  let show_idx = arr.show_indices;
                                  let ptrs = arr.pointers.clone();
                                  let ranges = arr.ranges.clone();
                                  let max_idx = arr.values.len().saturating_sub(1);
                                  rsx! {
                                    div {
                                      class: "studio-form-row-2",
                                      input {
                                        class: "studio-form-input studio-form-mono",
                                        r#type: "text",
                                        placeholder: "nums",
                                        value: "{lbl}",
                                        oninput: move |ev: FormEvent| {
                                          let v = ev.value();
                                          let key = format!("vw.{w_idx}.label");
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            Some(&key),
                                            "Edit Array Label",
                                            |w| {
                                              if let VisualWidget::Array(a) = w {
                                                a.label = non_empty_opt(v);
                                              }
                                            },
                                          );
                                        },
                                      }
                                      div {
                                        class: "studio-kv",
                                        span { class: "studio-form-label", {loc.t("Indices", "下标")} }
                                        Switch {
                                          checked: show_idx,
                                          size: SwitchSize::Sm,
                                          on_checked_change: move |checked: bool| {
                                            let _ = workspace.write().update_visual_widget(
                                              w_idx,
                                              None,
                                              "Toggle Array Indices",
                                              |w| {
                                                if let VisualWidget::Array(a) = w {
                                                  a.show_indices = checked;
                                                }
                                              },
                                            );
                                          },
                                        }
                                      }
                                    }
                                    label {
                                      class: "studio-form-field",
                                      span { class: "studio-form-label", {loc.t("Values (comma-separated)", "元素列表（逗号分隔）")} }
                                      input {
                                        class: "studio-form-input studio-form-mono",
                                        r#type: "text",
                                        value: "{vals_csv}",
                                        oninput: move |ev: FormEvent| {
                                          let parsed = parse_csv_items(&ev.value());
                                          if parsed.is_empty() {
                                            return;
                                          }
                                          let key = format!("vw.{w_idx}.vals");
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            Some(&key),
                                            "Edit Array Values",
                                            |w| {
                                              if let VisualWidget::Array(a) = w {
                                                let max_i = parsed.len().saturating_sub(1);
                                                a.values = parsed;
                                                for p in &mut a.pointers {
                                                  p.index = p.index.min(max_i);
                                                }
                                                for r in &mut a.ranges {
                                                  r.start = r.start.min(max_i);
                                                  r.end = r.end.min(max_i).max(r.start);
                                                }
                                                a.highlights.retain(|h| h.index <= max_i);
                                              }
                                            },
                                          );
                                        },
                                      }
                                    }
                                    div {
                                      class: "flex items-center justify-between gap-1",
                                      span { class: "studio-form-label", {format!("{} ({})", loc.t("Pointers", "指针"), ptrs.len())} }
                                      div {
                                        class: "flex items-center gap-1",
                                        Button {
                                          variant: ButtonVariant::Ghost,
                                          size: ButtonSize::Xs,
                                          onclick: move |_| {
                                            let _ = workspace.write().update_visual_widget(
                                              w_idx,
                                              None,
                                              "Add Array Pointer",
                                              |w| {
                                                if let VisualWidget::Array(a) = w {
                                                  a.pointers.push(VisualPointer {
                                                    name: format!("p{}", a.pointers.len()),
                                                    index: 0,
                                                    tone: Tone::Accent,
                                                    position: PointerPosition::Top,
                                                  });
                                                }
                                              },
                                            );
                                          },
                                          {loc.t("+ Ptr", "+ 指针")}
                                        }
                                        Button {
                                          variant: ButtonVariant::Ghost,
                                          size: ButtonSize::Xs,
                                          onclick: move |_| {
                                            let _ = workspace.write().update_visual_widget(
                                              w_idx,
                                              None,
                                              "Add Array Range",
                                              |w| {
                                                if let VisualWidget::Array(a) = w {
                                                  a.ranges.push(VisualRange {
                                                    start: 0,
                                                    end: max_idx,
                                                    label: Some("window".to_owned()),
                                                    tone: Tone::Info,
                                                  });
                                                }
                                              },
                                            );
                                          },
                                          {loc.t("+ Range", "+ 区间")}
                                        }
                                      }
                                    }
                                    for (p_idx, ptr) in ptrs.iter().enumerate() {
                                      {
                                        let p_name = ptr.name.clone();
                                        let p_i = ptr.index.to_string();
                                        rsx! {
                                          div {
                                            key: "ap-{w_idx}-{p_idx}",
                                            class: "studio-form-row-3",
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "text",
                                              value: "{p_name}",
                                              oninput: move |ev: FormEvent| {
                                                let nv = ev.value();
                                                let key = format!("vw.{w_idx}.p.{p_idx}.name");
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  Some(&key),
                                                  "Edit Pointer Name",
                                                  |w| {
                                                    if let VisualWidget::Array(a) = w
                                                      && let Some(p) = a.pointers.get_mut(p_idx)
                                                    {
                                                      p.name = nv;
                                                    }
                                                  },
                                                );
                                              },
                                            }
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "number",
                                              min: "0",
                                              max: "{max_idx}",
                                              value: "{p_i}",
                                              oninput: move |ev: FormEvent| {
                                                if let Ok(n) = ev.value().trim().parse::<usize>() {
                                                  let clamped = n.min(max_idx);
                                                  let _ = workspace.write().update_visual_widget(
                                                    w_idx,
                                                    None,
                                                    "Move Array Pointer",
                                                    |w| {
                                                      if let VisualWidget::Array(a) = w
                                                        && let Some(p) = a.pointers.get_mut(p_idx)
                                                      {
                                                        p.index = clamped;
                                                      }
                                                    },
                                                  );
                                                }
                                              },
                                            }
                                            Button {
                                              variant: ButtonVariant::Ghost,
                                              size: ButtonSize::Xs,
                                              onclick: move |_| {
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  None,
                                                  "Remove Array Pointer",
                                                  |w| {
                                                    if let VisualWidget::Array(a) = w
                                                      && p_idx < a.pointers.len()
                                                    {
                                                      a.pointers.remove(p_idx);
                                                    }
                                                  },
                                                );
                                              },
                                              "×"
                                            }
                                          }
                                        }
                                      }
                                    }
                                    for (r_idx, rng) in ranges.iter().enumerate() {
                                      {
                                        let r_s = rng.start.to_string();
                                        let r_e = rng.end.to_string();
                                        let r_lbl = rng.label.clone().unwrap_or_default();
                                        rsx! {
                                          div {
                                            key: "ar-{w_idx}-{r_idx}",
                                            class: "studio-form-row-3",
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "number",
                                              min: "0",
                                              max: "{max_idx}",
                                              value: "{r_s}",
                                              oninput: move |ev: FormEvent| {
                                                if let Ok(n) = ev.value().trim().parse::<usize>() {
                                                  let _ = workspace.write().update_visual_widget(
                                                    w_idx,
                                                    None,
                                                    "Edit Range Start",
                                                    |w| {
                                                      if let VisualWidget::Array(a) = w
                                                        && let Some(r) = a.ranges.get_mut(r_idx)
                                                      {
                                                        r.start = n.min(max_idx);
                                                        if r.end < r.start {
                                                          r.end = r.start;
                                                        }
                                                      }
                                                    },
                                                  );
                                                }
                                              },
                                            }
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "number",
                                              min: "0",
                                              max: "{max_idx}",
                                              value: "{r_e}",
                                              oninput: move |ev: FormEvent| {
                                                if let Ok(n) = ev.value().trim().parse::<usize>() {
                                                  let _ = workspace.write().update_visual_widget(
                                                    w_idx,
                                                    None,
                                                    "Edit Range End",
                                                    |w| {
                                                      if let VisualWidget::Array(a) = w
                                                        && let Some(r) = a.ranges.get_mut(r_idx)
                                                      {
                                                        r.end = n.min(max_idx).max(r.start);
                                                      }
                                                    },
                                                  );
                                                }
                                              },
                                            }
                                            Button {
                                              variant: ButtonVariant::Ghost,
                                              size: ButtonSize::Xs,
                                              onclick: move |_| {
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  None,
                                                  "Remove Array Range",
                                                  |w| {
                                                    if let VisualWidget::Array(a) = w
                                                      && r_idx < a.ranges.len()
                                                    {
                                                      a.ranges.remove(r_idx);
                                                    }
                                                  },
                                                );
                                              },
                                              "×"
                                            }
                                          }
                                          input {
                                            class: "studio-form-input",
                                            r#type: "text",
                                            placeholder: loc.t("Range label...", "区间说明..."),
                                            value: "{r_lbl}",
                                            oninput: move |ev: FormEvent| {
                                              let nv = ev.value();
                                              let key = format!("vw.{w_idx}.r.{r_idx}.lbl");
                                              let _ = workspace.write().update_visual_widget(
                                                w_idx,
                                                Some(&key),
                                                "Edit Range Label",
                                                |w| {
                                                  if let VisualWidget::Array(a) = w
                                                    && let Some(r) = a.ranges.get_mut(r_idx)
                                                  {
                                                    r.label = non_empty_opt(nv);
                                                  }
                                                },
                                              );
                                            },
                                          }
                                        }
                                      }
                                    }
                                  }
                                }
                                VisualWidget::Matrix(mat) => {
                                  let lbl = mat.label.clone().unwrap_or_default();
                                  let rows_text = mat
                                    .rows
                                    .iter()
                                    .map(|r| r.join(", "))
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                  let active_r =
                                    mat.active.map_or_else(String::new, |c| c.row.to_string());
                                  let active_c =
                                    mat.active.map_or_else(String::new, |c| c.col.to_string());
                                  let max_r = mat.rows.len().saturating_sub(1);
                                  let max_c = mat.rows.first().map_or(0, |r| r.len().saturating_sub(1));
                                  rsx! {
                                    input {
                                      class: "studio-form-input studio-form-mono",
                                      r#type: "text",
                                      placeholder: "dp",
                                      value: "{lbl}",
                                      oninput: move |ev: FormEvent| {
                                        let v = ev.value();
                                        let key = format!("vw.{w_idx}.mlbl");
                                        let _ = workspace.write().update_visual_widget(
                                          w_idx,
                                          Some(&key),
                                          "Edit Matrix Label",
                                          |w| {
                                            if let VisualWidget::Matrix(m) = w {
                                              m.label = non_empty_opt(v);
                                            }
                                          },
                                        );
                                      },
                                    }
                                    label {
                                      class: "studio-form-field",
                                      span { class: "studio-form-label", {loc.t("Rows (comma-separated per line)", "矩阵行（每行逗号分隔）")} }
                                      textarea {
                                        class: "studio-form-textarea studio-form-mono",
                                        rows: "3",
                                        value: "{rows_text}",
                                        oninput: move |ev: FormEvent| {
                                          let rows: Vec<Vec<String>> = ev
                                            .value()
                                            .lines()
                                            .map(parse_csv_items)
                                            .filter(|r| !r.is_empty())
                                            .collect();
                                          if rows.is_empty() {
                                            return;
                                          }
                                          let cols = rows[0].len();
                                          if rows.iter().any(|r| r.len() != cols) {
                                            return;
                                          }
                                          let key = format!("vw.{w_idx}.mrows");
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            Some(&key),
                                            "Edit Matrix Rows",
                                            |w| {
                                              if let VisualWidget::Matrix(m) = w {
                                                let mr = rows.len().saturating_sub(1);
                                                let mc = cols.saturating_sub(1);
                                                m.rows = rows;
                                                if let Some(ref mut a) = m.active {
                                                  a.row = a.row.min(mr);
                                                  a.col = a.col.min(mc);
                                                }
                                                m.sources.retain(|s| s.row <= mr && s.col <= mc);
                                                m.highlights.retain(|h| h.row <= mr && h.col <= mc);
                                              }
                                            },
                                          );
                                        },
                                      }
                                    }
                                    div {
                                      class: "studio-form-row-2",
                                      label {
                                        class: "studio-form-field",
                                        span { class: "studio-form-label", {loc.t("Active Row", "活跃行")} }
                                        input {
                                          class: "studio-form-input studio-form-mono",
                                          r#type: "number",
                                          min: "0",
                                          max: "{max_r}",
                                          value: "{active_r}",
                                          oninput: move |ev: FormEvent| {
                                            if let Ok(r) = ev.value().trim().parse::<usize>() {
                                              let _ = workspace.write().update_visual_widget(
                                                w_idx,
                                                None,
                                                "Move Active Matrix Cell",
                                                |w| {
                                                  if let VisualWidget::Matrix(m) = w {
                                                    let c = m.active.map_or(0, |a| a.col).min(max_c);
                                                    m.active = Some(MatrixCoord {
                                                      row: r.min(max_r),
                                                      col: c,
                                                    });
                                                  }
                                                },
                                              );
                                            }
                                          },
                                        }
                                      }
                                      label {
                                        class: "studio-form-field",
                                        span { class: "studio-form-label", {loc.t("Active Col", "活跃列")} }
                                        input {
                                          class: "studio-form-input studio-form-mono",
                                          r#type: "number",
                                          min: "0",
                                          max: "{max_c}",
                                          value: "{active_c}",
                                          oninput: move |ev: FormEvent| {
                                            if let Ok(c) = ev.value().trim().parse::<usize>() {
                                              let _ = workspace.write().update_visual_widget(
                                                w_idx,
                                                None,
                                                "Move Active Matrix Cell",
                                                |w| {
                                                  if let VisualWidget::Matrix(m) = w {
                                                    let r = m.active.map_or(0, |a| a.row).min(max_r);
                                                    m.active = Some(MatrixCoord {
                                                      row: r,
                                                      col: c.min(max_c),
                                                    });
                                                  }
                                                },
                                              );
                                            }
                                          },
                                        }
                                      }
                                    }
                                  }
                                }
                                VisualWidget::Stack(st) => {
                                  let lbl = st.label.clone().unwrap_or_default();
                                  let items_csv = st.items.join(", ");
                                  let ch_top = st.changed_top;
                                  rsx! {
                                    div {
                                      class: "studio-form-row-2",
                                      input {
                                        class: "studio-form-input studio-form-mono",
                                        r#type: "text",
                                        placeholder: "st",
                                        value: "{lbl}",
                                        oninput: move |ev: FormEvent| {
                                          let v = ev.value();
                                          let key = format!("vw.{w_idx}.slbl");
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            Some(&key),
                                            "Edit Stack Label",
                                            |w| {
                                              if let VisualWidget::Stack(s) = w {
                                                s.label = non_empty_opt(v);
                                              }
                                            },
                                          );
                                        },
                                      }
                                      div {
                                        class: "studio-kv",
                                        span { class: "studio-form-label", {loc.t("Top Pulse", "栈顶脉冲")} }
                                        Switch {
                                          checked: ch_top,
                                          size: SwitchSize::Sm,
                                          on_checked_change: move |checked: bool| {
                                            let _ = workspace.write().update_visual_widget(
                                              w_idx,
                                              None,
                                              "Toggle Stack Top Pulse",
                                              |w| {
                                                if let VisualWidget::Stack(s) = w {
                                                  s.changed_top = checked;
                                                }
                                              },
                                            );
                                          },
                                        }
                                      }
                                    }
                                    input {
                                      class: "studio-form-input studio-form-mono",
                                      r#type: "text",
                                      placeholder: "73, 71, 69",
                                      value: "{items_csv}",
                                      oninput: move |ev: FormEvent| {
                                        let items = parse_csv_items(&ev.value());
                                        let key = format!("vw.{w_idx}.sitems");
                                        let _ = workspace.write().update_visual_widget(
                                          w_idx,
                                          Some(&key),
                                          "Edit Stack Items",
                                          |w| {
                                            if let VisualWidget::Stack(s) = w {
                                              s.items = items;
                                            }
                                          },
                                        );
                                      },
                                    }
                                  }
                                }
                                VisualWidget::Queue(q) => {
                                  let lbl = q.label.clone().unwrap_or_default();
                                  let items_csv = q.items.join(", ");
                                  let ch_back = q.changed_back;
                                  rsx! {
                                    div {
                                      class: "studio-form-row-2",
                                      input {
                                        class: "studio-form-input studio-form-mono",
                                        r#type: "text",
                                        placeholder: "q",
                                        value: "{lbl}",
                                        oninput: move |ev: FormEvent| {
                                          let v = ev.value();
                                          let key = format!("vw.{w_idx}.qlbl");
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            Some(&key),
                                            "Edit Queue Label",
                                            |w| {
                                              if let VisualWidget::Queue(qu) = w {
                                                qu.label = non_empty_opt(v);
                                              }
                                            },
                                          );
                                        },
                                      }
                                      div {
                                        class: "studio-kv",
                                        span { class: "studio-form-label", {loc.t("Back Pulse", "队尾脉冲")} }
                                        Switch {
                                          checked: ch_back,
                                          size: SwitchSize::Sm,
                                          on_checked_change: move |checked: bool| {
                                            let _ = workspace.write().update_visual_widget(
                                              w_idx,
                                              None,
                                              "Toggle Queue Back Pulse",
                                              |w| {
                                                if let VisualWidget::Queue(qu) = w {
                                                  qu.changed_back = checked;
                                                }
                                              },
                                            );
                                          },
                                        }
                                      }
                                    }
                                    input {
                                      class: "studio-form-input studio-form-mono",
                                      r#type: "text",
                                      placeholder: "A, B, C",
                                      value: "{items_csv}",
                                      oninput: move |ev: FormEvent| {
                                        let items = parse_csv_items(&ev.value());
                                        let key = format!("vw.{w_idx}.qitems");
                                        let _ = workspace.write().update_visual_widget(
                                          w_idx,
                                          Some(&key),
                                          "Edit Queue Items",
                                          |w| {
                                            if let VisualWidget::Queue(qu) = w {
                                              qu.items = items;
                                            }
                                          },
                                        );
                                      },
                                    }
                                  }
                                }
                                VisualWidget::Map(mp) => {
                                  let lbl = mp.label.clone().unwrap_or_default();
                                  let entries = mp.entries.clone();
                                  rsx! {
                                    div {
                                      class: "flex items-center justify-between gap-1",
                                      input {
                                        class: "studio-form-input studio-form-mono",
                                        r#type: "text",
                                        placeholder: "freq",
                                        value: "{lbl}",
                                        oninput: move |ev: FormEvent| {
                                          let v = ev.value();
                                          let key = format!("vw.{w_idx}.maplbl");
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            Some(&key),
                                            "Edit Map Label",
                                            |w| {
                                              if let VisualWidget::Map(m) = w {
                                                m.label = non_empty_opt(v);
                                              }
                                            },
                                          );
                                        },
                                      }
                                      Button {
                                        variant: ButtonVariant::Ghost,
                                        size: ButtonSize::Xs,
                                        onclick: move |_| {
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            None,
                                            "Add Map Entry",
                                            |w| {
                                              if let VisualWidget::Map(m) = w {
                                                m.entries.push(MapEntry {
                                                  key: format!("k{}", m.entries.len()),
                                                  value: "1".to_owned(),
                                                  tone: Some(Tone::Info),
                                                  changed: true,
                                                  dimmed: false,
                                                });
                                              }
                                            },
                                          );
                                        },
                                        {loc.t("+ Entry", "+ 键值")}
                                      }
                                    }
                                    for (e_idx, ent) in entries.iter().enumerate() {
                                      {
                                        let ek = ent.key.clone();
                                        let ev_v = ent.value.clone();
                                        rsx! {
                                          div {
                                            key: "me-{w_idx}-{e_idx}",
                                            class: "studio-form-row-3",
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "text",
                                              value: "{ek}",
                                              oninput: move |ev: FormEvent| {
                                                let nv = ev.value();
                                                let key = format!("vw.{w_idx}.e.{e_idx}.k");
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  Some(&key),
                                                  "Edit Map Key",
                                                  |w| {
                                                    if let VisualWidget::Map(m) = w
                                                      && let Some(e) = m.entries.get_mut(e_idx)
                                                    {
                                                      e.key = nv;
                                                    }
                                                  },
                                                );
                                              },
                                            }
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "text",
                                              value: "{ev_v}",
                                              oninput: move |ev: FormEvent| {
                                                let nv = ev.value();
                                                let key = format!("vw.{w_idx}.e.{e_idx}.v");
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  Some(&key),
                                                  "Edit Map Value",
                                                  |w| {
                                                    if let VisualWidget::Map(m) = w
                                                      && let Some(e) = m.entries.get_mut(e_idx)
                                                    {
                                                      e.value = nv;
                                                    }
                                                  },
                                                );
                                              },
                                            }
                                            Button {
                                              variant: ButtonVariant::Ghost,
                                              size: ButtonSize::Xs,
                                              onclick: move |_| {
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  None,
                                                  "Remove Map Entry",
                                                  |w| {
                                                    if let VisualWidget::Map(m) = w
                                                      && e_idx < m.entries.len()
                                                    {
                                                      m.entries.remove(e_idx);
                                                    }
                                                  },
                                                );
                                              },
                                              "×"
                                            }
                                          }
                                        }
                                      }
                                    }
                                  }
                                }
                                VisualWidget::List(lst) => {
                                  let lbl = lst.label.clone().unwrap_or_default();
                                  let nodes_csv = lst.nodes.join(", ");
                                  let show_null = lst.show_null;
                                  rsx! {
                                    div {
                                      class: "studio-form-row-2",
                                      input {
                                        class: "studio-form-input studio-form-mono",
                                        r#type: "text",
                                        placeholder: "head",
                                        value: "{lbl}",
                                        oninput: move |ev: FormEvent| {
                                          let v = ev.value();
                                          let key = format!("vw.{w_idx}.llbl");
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            Some(&key),
                                            "Edit List Label",
                                            |w| {
                                              if let VisualWidget::List(l) = w {
                                                l.label = non_empty_opt(v);
                                              }
                                            },
                                          );
                                        },
                                      }
                                      div {
                                        class: "studio-kv",
                                        span { class: "studio-form-label", "null" }
                                        Switch {
                                          checked: show_null,
                                          size: SwitchSize::Sm,
                                          on_checked_change: move |checked: bool| {
                                            let _ = workspace.write().update_visual_widget(
                                              w_idx,
                                              None,
                                              "Toggle List Null Tail",
                                              |w| {
                                                if let VisualWidget::List(l) = w {
                                                  l.show_null = checked;
                                                }
                                              },
                                            );
                                          },
                                        }
                                      }
                                    }
                                    input {
                                      class: "studio-form-input studio-form-mono",
                                      r#type: "text",
                                      placeholder: "10, 20, 30",
                                      value: "{nodes_csv}",
                                      oninput: move |ev: FormEvent| {
                                        let nodes = parse_csv_items(&ev.value());
                                        let key = format!("vw.{w_idx}.lnodes");
                                        let _ = workspace.write().update_visual_widget(
                                          w_idx,
                                          Some(&key),
                                          "Edit List Nodes",
                                          |w| {
                                            if let VisualWidget::List(l) = w {
                                              let max_i = nodes.len().saturating_sub(1);
                                              l.nodes = nodes;
                                              if l.nodes.is_empty() {
                                                l.pointers.clear();
                                                l.highlights.clear();
                                              } else {
                                                for p in &mut l.pointers {
                                                  p.index = p.index.min(max_i);
                                                }
                                                l.highlights.retain(|h| h.index <= max_i);
                                              }
                                            }
                                          },
                                        );
                                      },
                                    }
                                  }
                                }
                                VisualWidget::Tree(tree) => {
                                  let lbl = tree.label.clone().unwrap_or_default();
                                  let nodes_csv = tree
                                    .nodes
                                    .iter()
                                    .map(|n| n.as_deref().unwrap_or("null"))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                  let edges_csv = tree
                                    .active_edges
                                    .iter()
                                    .map(ToString::to_string)
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                  let show_idx = tree.show_indices;
                                  let ptrs = tree.pointers.clone();
                                  let max_idx = tree.nodes.len().saturating_sub(1);
                                  rsx! {
                                    div {
                                      class: "studio-form-row-2",
                                      input {
                                        class: "studio-form-input studio-form-mono",
                                        r#type: "text",
                                        placeholder: "min_heap",
                                        value: "{lbl}",
                                        oninput: move |ev: FormEvent| {
                                          let v = ev.value();
                                          let key = format!("vw.{w_idx}.tlbl");
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            Some(&key),
                                            "Edit Tree Label",
                                            |w| {
                                              if let VisualWidget::Tree(t) = w {
                                                t.label = non_empty_opt(v);
                                              }
                                            },
                                          );
                                        },
                                      }
                                      div {
                                        class: "studio-kv",
                                        span { class: "studio-form-label", "{loc.t(\"Indices\", \"堆下标\")}" }
                                        Switch {
                                          checked: show_idx,
                                          size: SwitchSize::Sm,
                                          on_checked_change: move |checked: bool| {
                                            let _ = workspace.write().update_visual_widget(
                                              w_idx,
                                              None,
                                              "Toggle Tree Indices",
                                              |w| {
                                                if let VisualWidget::Tree(t) = w {
                                                  t.show_indices = checked;
                                                }
                                              },
                                            );
                                          },
                                        }
                                      }
                                    }
                                    input {
                                      class: "studio-form-input studio-form-mono",
                                      r#type: "text",
                                      placeholder: "2, 5, 4, 9, null, 8",
                                      value: "{nodes_csv}",
                                      oninput: move |ev: FormEvent| {
                                        let parsed: Vec<Option<String>> = ev
                                          .value()
                                          .split(',')
                                          .map(str::trim)
                                          .filter(|s| !s.is_empty())
                                          .map(|s| {
                                            if s.eq_ignore_ascii_case("null") || s == "-" || s == "_" {
                                              None
                                            } else {
                                              Some(s.to_owned())
                                            }
                                          })
                                          .collect();
                                        let key = format!("vw.{w_idx}.tnodes");
                                        let _ = workspace.write().update_visual_widget(
                                          w_idx,
                                          Some(&key),
                                          "Edit Tree Nodes",
                                          |w| {
                                            if let VisualWidget::Tree(t) = w {
                                              t.nodes = parsed;
                                              t.pointers.retain(|p| {
                                                p.index < t.nodes.len() && t.nodes[p.index].is_some()
                                              });
                                              t.highlights.retain(|h| {
                                                h.index < t.nodes.len() && t.nodes[h.index].is_some()
                                              });
                                              t.active_edges.retain(|&c| {
                                                c > 0
                                                  && c < t.nodes.len()
                                                  && t.nodes[c].is_some()
                                                  && t.nodes[(c - 1) / 2].is_some()
                                              });
                                            }
                                          },
                                        );
                                      },
                                    }
                                    input {
                                      class: "studio-form-input studio-form-mono",
                                      r#type: "text",
                                      placeholder: "{loc.t(\"Active child edges (e.g. 1, 3)\", \"高亮边子节点下标 (如 1, 3)\")}",
                                      value: "{edges_csv}",
                                      oninput: move |ev: FormEvent| {
                                        let edges: Vec<usize> = ev
                                          .value()
                                          .split(',')
                                          .filter_map(|s| s.trim().parse::<usize>().ok())
                                          .collect();
                                        let key = format!("vw.{w_idx}.tedges");
                                        let _ = workspace.write().update_visual_widget(
                                          w_idx,
                                          Some(&key),
                                          "Edit Tree Active Edges",
                                          |w| {
                                            if let VisualWidget::Tree(t) = w {
                                              t.active_edges = edges
                                                .into_iter()
                                                .filter(|&c| {
                                                  c > 0
                                                    && c < t.nodes.len()
                                                    && t.nodes[c].is_some()
                                                    && t.nodes[(c - 1) / 2].is_some()
                                                })
                                                .collect();
                                            }
                                          },
                                        );
                                      },
                                    }
                                    for (p_idx, ptr) in ptrs.iter().enumerate() {
                                      {
                                        let p_name = ptr.name.clone();
                                        let p_slot = ptr.index.to_string();
                                        rsx! {
                                          div {
                                            key: "tptr-{w_idx}-{p_idx}",
                                            class: "flex items-center gap-1",
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "text",
                                              value: "{p_name}",
                                              oninput: move |ev: FormEvent| {
                                                let v = ev.value();
                                                let key = format!("vw.{w_idx}.tpn.{p_idx}");
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  Some(&key),
                                                  "Edit Tree Pointer Name",
                                                  |w| {
                                                    if let VisualWidget::Tree(t) = w
                                                      && let Some(p) = t.pointers.get_mut(p_idx)
                                                    {
                                                      p.name = v;
                                                    }
                                                  },
                                                );
                                              },
                                            }
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "number",
                                              min: "0",
                                              max: "{max_idx}",
                                              value: "{p_slot}",
                                              oninput: move |ev: FormEvent| {
                                                if let Ok(idx) = ev.value().trim().parse::<usize>() {
                                                  let _ = workspace.write().update_visual_widget(
                                                    w_idx,
                                                    None,
                                                    "Edit Tree Pointer Index",
                                                    |w| {
                                                      if let VisualWidget::Tree(t) = w
                                                        && idx < t.nodes.len()
                                                        && t.nodes[idx].is_some()
                                                        && let Some(p) = t.pointers.get_mut(p_idx)
                                                      {
                                                        p.index = idx;
                                                      }
                                                    },
                                                  );
                                                }
                                              },
                                            }
                                            Button {
                                              variant: ButtonVariant::Ghost,
                                              size: ButtonSize::Xs,
                                              onclick: move |_| {
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  None,
                                                  "Remove Tree Pointer",
                                                  |w| {
                                                    if let VisualWidget::Tree(t) = w
                                                      && p_idx < t.pointers.len()
                                                    {
                                                      t.pointers.remove(p_idx);
                                                    }
                                                  },
                                                );
                                              },
                                              "×"
                                            }
                                          }
                                        }
                                      }
                                    }
                                    Button {
                                      variant: ButtonVariant::Outline,
                                      size: ButtonSize::Xs,
                                      onclick: move |_| {
                                        let _ = workspace.write().update_visual_widget(
                                          w_idx,
                                          None,
                                          "Add Tree Pointer",
                                          |w| {
                                            if let VisualWidget::Tree(t) = w
                                              && let Some(slot) =
                                                t.nodes.iter().position(Option::is_some)
                                            {
                                              let name = match t.pointers.len() {
                                                0 => "i",
                                                1 => "p",
                                                _ => "curr",
                                              };
                                              t.pointers.push(VisualPointer {
                                                name: name.to_owned(),
                                                index: slot,
                                                tone: Tone::Accent,
                                                position: PointerPosition::Top,
                                              });
                                            }
                                          },
                                        );
                                      },
                                      "{loc.t(\"+ Pointer\", \"+ 指针\")}"
                                    }
                                  }
                                }
                                VisualWidget::Graph(graph) => {
                                  let lbl = graph.label.clone().unwrap_or_default();
                                  let layout_str = match graph.layout {
                                    GraphLayoutMode::Circle => "circle",
                                    GraphLayoutMode::Grid => "grid",
                                    GraphLayoutMode::Coords => "coords",
                                  };
                                  let directed = graph.directed;
                                  let g_nodes = graph.nodes.clone();
                                  let g_edges = graph.edges.clone();
                                  let g_ptrs = graph.pointers.clone();
                                  rsx! {
                                    div {
                                      class: "studio-form-row-2",
                                      input {
                                        class: "studio-form-input studio-form-mono",
                                        r#type: "text",
                                        placeholder: "G",
                                        value: "{lbl}",
                                        oninput: move |ev: FormEvent| {
                                          let v = ev.value();
                                          let key = format!("vw.{w_idx}.glbl");
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            Some(&key),
                                            "Edit Graph Label",
                                            |w| {
                                              if let VisualWidget::Graph(g) = w {
                                                g.label = non_empty_opt(v);
                                              }
                                            },
                                          );
                                        },
                                      }
                                      div {
                                        class: "studio-kv",
                                        span { class: "studio-form-label", "{loc.t(\"Directed\", \"有向\")}" }
                                        Switch {
                                          checked: directed,
                                          size: SwitchSize::Sm,
                                          on_checked_change: move |checked: bool| {
                                            let _ = workspace.write().update_visual_widget(
                                              w_idx,
                                              None,
                                              "Toggle Graph Directed",
                                              |w| {
                                                if let VisualWidget::Graph(g) = w {
                                                  g.directed = checked;
                                                }
                                              },
                                            );
                                          },
                                        }
                                      }
                                    }
                                    NativeSelect {
                                      size: NativeSelectSize::Sm,
                                      value: "{layout_str}",
                                      on_value_change: move |val: String| {
                                        let next = match val.as_str() {
                                          "grid" => GraphLayoutMode::Grid,
                                          "coords" => GraphLayoutMode::Coords,
                                          _ => GraphLayoutMode::Circle,
                                        };
                                        let _ = workspace.write().update_visual_widget(
                                          w_idx,
                                          None,
                                          "Change Graph Layout",
                                          |w| {
                                            if let VisualWidget::Graph(g) = w {
                                              g.layout = next;
                                              if next == GraphLayoutMode::Coords {
                                                let total = g.nodes.len().max(1) as f32;
                                                for (ni, nd) in g.nodes.iter_mut().enumerate() {
                                                  if nd.x.is_none() || nd.y.is_none() {
                                                    let a = std::f32::consts::TAU * (ni as f32) / total;
                                                    nd.x = Some((0.5 + 0.36 * a.cos()).clamp(0.1, 0.9));
                                                    nd.y = Some((0.5 + 0.34 * a.sin()).clamp(0.15, 0.85));
                                                  }
                                                }
                                              }
                                            }
                                          },
                                        );
                                      },
                                      NativeSelectOption { value: "circle", "circle" }
                                      NativeSelectOption { value: "grid", "grid" }
                                      NativeSelectOption { value: "coords", "coords" }
                                    }
                                    for (n_idx, nd) in g_nodes.iter().enumerate() {
                                      {
                                        let nid = nd.id.clone();
                                        let nbadge = nd.badge.clone().unwrap_or_default();
                                        rsx! {
                                          div {
                                            key: "gnd-{w_idx}-{n_idx}",
                                            class: "flex items-center gap-1",
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "text",
                                              placeholder: "A",
                                              value: "{nid}",
                                              oninput: move |ev: FormEvent| {
                                                let v = ev.value();
                                                let key = format!("vw.{w_idx}.gnid.{n_idx}");
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  Some(&key),
                                                  "Edit Graph Node ID",
                                                  |w| {
                                                    if let VisualWidget::Graph(g) = w
                                                      && let Some(n) = g.nodes.get_mut(n_idx)
                                                    {
                                                      let old = n.id.clone();
                                                      n.id = v.clone();
                                                      for e in &mut g.edges {
                                                        if e.from == old {
                                                          e.from = v.clone();
                                                        }
                                                        if e.to == old {
                                                          e.to = v.clone();
                                                        }
                                                      }
                                                      for p in &mut g.pointers {
                                                        if p.node == old {
                                                          p.node = v.clone();
                                                        }
                                                      }
                                                    }
                                                  },
                                                );
                                              },
                                            }
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "text",
                                              placeholder: "d=0",
                                              value: "{nbadge}",
                                              oninput: move |ev: FormEvent| {
                                                let v = ev.value();
                                                let key = format!("vw.{w_idx}.gnb.{n_idx}");
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  Some(&key),
                                                  "Edit Graph Node Badge",
                                                  |w| {
                                                    if let VisualWidget::Graph(g) = w
                                                      && let Some(n) = g.nodes.get_mut(n_idx)
                                                    {
                                                      n.badge = non_empty_opt(v);
                                                    }
                                                  },
                                                );
                                              },
                                            }
                                            Button {
                                              variant: ButtonVariant::Ghost,
                                              size: ButtonSize::Xs,
                                              onclick: move |_| {
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  None,
                                                  "Remove Graph Node",
                                                  |w| {
                                                    if let VisualWidget::Graph(g) = w
                                                      && g.nodes.len() > 1
                                                      && n_idx < g.nodes.len()
                                                    {
                                                      let removed = g.nodes.remove(n_idx).id;
                                                      g.edges.retain(|e| {
                                                        e.from != removed && e.to != removed
                                                      });
                                                      g.pointers.retain(|p| p.node != removed);
                                                    }
                                                  },
                                                );
                                              },
                                              "×"
                                            }
                                          }
                                        }
                                      }
                                    }
                                    for (e_idx, edge) in g_edges.iter().enumerate() {
                                      {
                                        let efrom = edge.from.clone();
                                        let eto = edge.to.clone();
                                        let ew = edge.weight.clone().unwrap_or_default();
                                        let eact = edge.active;
                                        rsx! {
                                          div {
                                            key: "ged-{w_idx}-{e_idx}",
                                            class: "flex items-center gap-1",
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "text",
                                              value: "{efrom}",
                                              oninput: move |ev: FormEvent| {
                                                let v = ev.value();
                                                let key = format!("vw.{w_idx}.gef.{e_idx}");
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  Some(&key),
                                                  "Edit Edge From",
                                                  |w| {
                                                    if let VisualWidget::Graph(g) = w
                                                      && let Some(e) = g.edges.get_mut(e_idx)
                                                    {
                                                      e.from = v;
                                                    }
                                                  },
                                                );
                                              },
                                            }
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "text",
                                              value: "{eto}",
                                              oninput: move |ev: FormEvent| {
                                                let v = ev.value();
                                                let key = format!("vw.{w_idx}.get.{e_idx}");
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  Some(&key),
                                                  "Edit Edge To",
                                                  |w| {
                                                    if let VisualWidget::Graph(g) = w
                                                      && let Some(e) = g.edges.get_mut(e_idx)
                                                    {
                                                      e.to = v;
                                                    }
                                                  },
                                                );
                                              },
                                            }
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "text",
                                              placeholder: "w",
                                              value: "{ew}",
                                              oninput: move |ev: FormEvent| {
                                                let v = ev.value();
                                                let key = format!("vw.{w_idx}.gew.{e_idx}");
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  Some(&key),
                                                  "Edit Edge Weight",
                                                  |w| {
                                                    if let VisualWidget::Graph(g) = w
                                                      && let Some(e) = g.edges.get_mut(e_idx)
                                                    {
                                                      e.weight = non_empty_opt(v);
                                                    }
                                                  },
                                                );
                                              },
                                            }
                                            Switch {
                                              checked: eact,
                                              size: SwitchSize::Sm,
                                              on_checked_change: move |checked: bool| {
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  None,
                                                  "Toggle Edge Active",
                                                  |w| {
                                                    if let VisualWidget::Graph(g) = w
                                                      && let Some(e) = g.edges.get_mut(e_idx)
                                                    {
                                                      e.active = checked;
                                                    }
                                                  },
                                                );
                                              },
                                            }
                                            Button {
                                              variant: ButtonVariant::Ghost,
                                              size: ButtonSize::Xs,
                                              onclick: move |_| {
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  None,
                                                  "Remove Graph Edge",
                                                  |w| {
                                                    if let VisualWidget::Graph(g) = w
                                                      && e_idx < g.edges.len()
                                                    {
                                                      g.edges.remove(e_idx);
                                                    }
                                                  },
                                                );
                                              },
                                              "×"
                                            }
                                          }
                                        }
                                      }
                                    }
                                    for (p_idx, ptr) in g_ptrs.iter().enumerate() {
                                      {
                                        let pname = ptr.name.clone();
                                        let pnode = ptr.node.clone();
                                        rsx! {
                                          div {
                                            key: "gptr-{w_idx}-{p_idx}",
                                            class: "flex items-center gap-1",
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "text",
                                              value: "{pname}",
                                              oninput: move |ev: FormEvent| {
                                                let v = ev.value();
                                                let key = format!("vw.{w_idx}.gpn.{p_idx}");
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  Some(&key),
                                                  "Edit Graph Pointer Name",
                                                  |w| {
                                                    if let VisualWidget::Graph(g) = w
                                                      && let Some(p) = g.pointers.get_mut(p_idx)
                                                    {
                                                      p.name = v;
                                                    }
                                                  },
                                                );
                                              },
                                            }
                                            input {
                                              class: "studio-form-input studio-form-mono",
                                              r#type: "text",
                                              value: "{pnode}",
                                              oninput: move |ev: FormEvent| {
                                                let v = ev.value();
                                                let key = format!("vw.{w_idx}.gpv.{p_idx}");
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  Some(&key),
                                                  "Edit Graph Pointer Target",
                                                  |w| {
                                                    if let VisualWidget::Graph(g) = w
                                                      && let Some(p) = g.pointers.get_mut(p_idx)
                                                    {
                                                      p.node = v;
                                                    }
                                                  },
                                                );
                                              },
                                            }
                                            Button {
                                              variant: ButtonVariant::Ghost,
                                              size: ButtonSize::Xs,
                                              onclick: move |_| {
                                                let _ = workspace.write().update_visual_widget(
                                                  w_idx,
                                                  None,
                                                  "Remove Graph Pointer",
                                                  |w| {
                                                    if let VisualWidget::Graph(g) = w
                                                      && p_idx < g.pointers.len()
                                                    {
                                                      g.pointers.remove(p_idx);
                                                    }
                                                  },
                                                );
                                              },
                                              "×"
                                            }
                                          }
                                        }
                                      }
                                    }
                                    div {
                                      class: "flex items-center gap-1 flex-wrap",
                                      Button {
                                        variant: ButtonVariant::Outline,
                                        size: ButtonSize::Xs,
                                        onclick: move |_| {
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            None,
                                            "Add Graph Node",
                                            |w| {
                                              if let VisualWidget::Graph(g) = w
                                                && g.nodes.len() < 10
                                              {
                                                let letter = (b'A' + (g.nodes.len() as u8).min(25)) as char;
                                                let id = if g.nodes.iter().any(|n| n.id == letter.to_string()) {
                                                  format!("N{}", g.nodes.len() + 1)
                                                } else {
                                                  letter.to_string()
                                                };
                                                g.nodes.push(GraphNode {
                                                  id,
                                                  label: None,
                                                  badge: Some("d=∞".to_owned()),
                                                  x: Some(0.85),
                                                  y: Some(0.82),
                                                  tone: None,
                                                  changed: false,
                                                  dimmed: false,
                                                });
                                              }
                                            },
                                          );
                                        },
                                        "{loc.t(\"+ Node\", \"+ 节点\")}"
                                      }
                                      Button {
                                        variant: ButtonVariant::Outline,
                                        size: ButtonSize::Xs,
                                        onclick: move |_| {
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            None,
                                            "Add Graph Edge",
                                            |w| {
                                              if let VisualWidget::Graph(g) = w
                                                && g.nodes.len() >= 2
                                                && g.edges.len() < 20
                                              {
                                                g.edges.push(GraphEdge {
                                                  from: g.nodes[0].id.clone(),
                                                  to: g.nodes[g.nodes.len() - 1].id.clone(),
                                                  weight: Some("1".to_owned()),
                                                  tone: None,
                                                  active: false,
                                                  dimmed: false,
                                                });
                                              }
                                            },
                                          );
                                        },
                                        "{loc.t(\"+ Edge\", \"+ 边\")}"
                                      }
                                      Button {
                                        variant: ButtonVariant::Outline,
                                        size: ButtonSize::Xs,
                                        onclick: move |_| {
                                          let _ = workspace.write().update_visual_widget(
                                            w_idx,
                                            None,
                                            "Add Graph Pointer",
                                            |w| {
                                              if let VisualWidget::Graph(g) = w
                                                && let Some(first) = g.nodes.first()
                                              {
                                                g.pointers.push(GraphPointer {
                                                  name: "u".to_owned(),
                                                  node: first.id.clone(),
                                                  tone: Tone::Accent,
                                                });
                                              }
                                            },
                                          );
                                        },
                                        "{loc.t(\"+ Pointer\", \"+ 指针\")}"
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
              } else {
                span {
                  class: "text-xs text-muted-foreground",
                  {loc.t(
                    "Add pure-vector Array, 2D DP Matrix, Stack, Queue, Hash Map, or Linked List widgets to visualize algorithm state.",
                    "点击上方快捷按钮添加纯矢量数组、二维 DP 矩阵、栈、队列、哈希表或链表图元，实时演示算法数据结构状态。",
                  )}
                }
              }
            }
          }
        }
      }

      // 4.5. Semantic Code Folding (`fold`) interactive list.
      if pane_snap.supports_fold {
        div {
          class: "studio-section",
          "data-testid": "studio-visual-folds",
          div {
            class: "flex items-center justify-between gap-2",
            div {
              class: "studio-section-title",
              {format!("{} ({})", loc.t("Folded Ranges", "代码折叠区间"), pane_snap.folds.len())}
            }
            Button {
              variant: ButtonVariant::Outline,
              size: ButtonSize::Xs,
              onclick: move |_| {
                let (s, e) = sel_range.unwrap_or((0, 0));
                let _ = workspace.write().add_fold_for_lines(active_scope, s, e, None);
              },
              {loc.t("+ Fold Selection", "+ 折叠所选行")}
            }
          }
          if pane_snap.folds.is_empty() {
            span {
              class: "text-xs text-muted-foreground",
              {loc.t("Select boilerplate line(s) above and press + Fold to collapse them into a neat placeholder.", "选中上方非核心代码行后点「+ 折叠」可将其收起为精简占位条。")}
            }
          } else {
            div {
              class: "studio-item-list",
              for (fold_idx, fold) in pane_snap.folds.iter().enumerate() {
                {
                  let anchor_desc = format_anchor_summary(&fold.target);
                  let fold_label = fold.label.clone().unwrap_or_default();
                  let fold_status =
                    resolve_anchor_badge(&fold.target, &pane_snap.lines, pane_snap.line_start);
                  rsx! {
                    div {
                      key: "fold-item-{fold_idx}",
                      class: "studio-author-card",
                      "data-testid": "studio-fold-item-{fold_idx}",
                      div {
                        class: "flex items-center justify-between gap-1",
                        div {
                          class: "flex items-center gap-1",
                          span { class: "studio-anchor-chip", "{anchor_desc}" }
                          match &fold_status {
                            Ok(loc_str) => rsx! {
                              span { class: "studio-anchor-status is-ok", "✓ {loc_str}" }
                            },
                            Err(_) => rsx! {
                              span { class: "studio-anchor-status is-err", {loc.t("! No match", "! 未匹配")} }
                            },
                          }
                        }
                        Button {
                          variant: ButtonVariant::Ghost,
                          size: ButtonSize::Xs,
                          onclick: move |_| {
                            let _ = workspace.write().remove_fold(active_scope, fold_idx);
                          },
                          "×"
                        }
                      }
                      input {
                        class: "studio-form-input",
                        r#type: "text",
                        placeholder: loc.t(
                          "Placeholder text (e.g. ... setup omitted ...)",
                          "折叠占位提示（例如 ... 省略初始化逻辑 ...）",
                        ),
                        value: "{fold_label}",
                        oninput: move |ev: FormEvent| {
                          let _ = workspace.write().update_fold_label(
                            active_scope,
                            fold_idx,
                            ev.value(),
                          );
                        },
                      }
                    }
                  }
                }
              }
            }
          }
        }
      }

      // 4.6. Line Diff Marks (`card.diff`) interactive list.
      if pane_snap.supports_diff_marks {
        div {
          class: "studio-section",
          "data-testid": "studio-visual-diff-marks",
          div {
            class: "flex items-center justify-between gap-2",
            div {
              class: "studio-section-title",
              {format!("{} ({})", loc.t("Line Diff Marks", "行级差异标记"), pane_snap.diff_marks.len())}
            }
            div {
              class: "flex items-center gap-1",
              Button {
                variant: ButtonVariant::Outline,
                size: ButtonSize::Xs,
                title: loc.t("Mark selected line(s) as Added (+)", "将所选行标为新增 (+)"),
                onclick: move |_| {
                  let (s, e) = sel_range.unwrap_or((0, 0));
                  let _ =
                    workspace
                      .write()
                      .add_diff_mark_for_lines(active_scope, s, e, DiffMarkKind::Added);
                },
                {loc.t("+ Add", "+ 新增")}
              }
              Button {
                variant: ButtonVariant::Outline,
                size: ButtonSize::Xs,
                title: loc.t("Mark selected line(s) as Removed (-)", "将所选行标为删除 (-)"),
                onclick: move |_| {
                  let (s, e) = sel_range.unwrap_or((0, 0));
                  let _ =
                    workspace
                      .write()
                      .add_diff_mark_for_lines(active_scope, s, e, DiffMarkKind::Removed);
                },
                {loc.t("− Del", "− 删除")}
              }
              Button {
                variant: ButtonVariant::Outline,
                size: ButtonSize::Xs,
                title: loc.t("Mark selected line(s) as Modified (~)", "将所选行标为修改 (~)"),
                onclick: move |_| {
                  let (s, e) = sel_range.unwrap_or((0, 0));
                  let _ = workspace.write().add_diff_mark_for_lines(
                    active_scope,
                    s,
                    e,
                    DiffMarkKind::Modified,
                  );
                },
                {loc.t("~ Mod", "~ 修改")}
              }
            }
          }
          if pane_snap.diff_marks.is_empty() {
            span {
              class: "text-xs text-muted-foreground",
              {loc.t("Select line(s) above and press + Add / − Del / ~ Mod to highlight line changes.", "选中上方代码行后点击「+ 新增 / − 删除 / ~ 修改」即可标注行级改动。")}
            }
          } else {
            div {
              class: "studio-item-list",
              for (mark_idx, mark) in pane_snap.diff_marks.iter().enumerate() {
                {
                  let anchor_desc = format_anchor_summary(&mark.target);
                  let cur_kind = mark.kind;
                  let mark_status =
                    resolve_anchor_badge(&mark.target, &pane_snap.lines, pane_snap.line_start);
                  rsx! {
                    div {
                      key: "diff-mark-{mark_idx}",
                      class: "studio-author-card",
                      "data-testid": "studio-diff-mark-{mark_idx}",
                      div {
                        class: "flex items-center justify-between gap-1",
                        div {
                          class: "flex items-center gap-1",
                          span { class: "studio-anchor-chip", "{anchor_desc}" }
                          match &mark_status {
                            Ok(loc_str) => rsx! {
                              span { class: "studio-anchor-status is-ok", "✓ {loc_str}" }
                            },
                            Err(_) => rsx! {
                              span { class: "studio-anchor-status is-err", {loc.t("! No match", "! 未匹配")} }
                            },
                          }
                        }
                        Button {
                          variant: ButtonVariant::Ghost,
                          size: ButtonSize::Xs,
                          onclick: move |_| {
                            let _ = workspace.write().remove_diff_mark(active_scope, mark_idx);
                          },
                          "×"
                        }
                      }
                      NativeSelect {
                        size: NativeSelectSize::Sm,
                        "aria-label": loc.t("Diff mark kind", "差异标记类型"),
                        on_value_change: move |val: String| {
                          if let Some(kind) = parse_diff_mark_kind(&val) {
                            let _ =
                              workspace
                                .write()
                                .update_diff_mark_kind(active_scope, mark_idx, kind);
                          }
                        },
                        for (id, _, k) in DIFF_MARK_KIND_OPTIONS {
                          NativeSelectOption {
                            key: "dm-{mark_idx}-{id}",
                            value: id.to_owned(),
                            selected: cur_kind == k,
                            "{loc.diff_mark_label(k)}"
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

      // 5. Bottom Terminal Output Dock section (shared across all 4 card kinds).
      div {
        class: "studio-section",
        "data-testid": "studio-visual-terminal",
        div {
          class: "flex items-center justify-between gap-2",
          div { class: "studio-section-title", {loc.t("Terminal Output Dock", "终端输出坞")} }
          Switch {
            checked: terminal.is_some(),
            size: SwitchSize::Sm,
            "data-testid": "studio-toggle-terminal",
            on_checked_change: move |checked: bool| {
              let _ = workspace.write().set_terminal_enabled(checked);
            },
          }
        }
        if let Some(term) = terminal {
          {
            let cmd = term.command.unwrap_or_default();
            let exit_str = term.exit_code.map_or_else(String::new, |c| c.to_string());
            let ansi_on = term.ansi;
            let out_text = term.output;
            rsx! {
              div {
                class: "studio-form-row-2",
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Command", "执行命令")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    "data-testid": "studio-input-term-command",
                    r#type: "text",
                    placeholder: "cargo test",
                    value: "{cmd}",
                    oninput: move |ev: FormEvent| {
                      let _ = workspace.write().set_terminal_command(ev.value());
                    },
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", {loc.t("Exit Code", "退出码")} }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "number",
                    placeholder: "0",
                    value: "{exit_str}",
                    oninput: move |ev: FormEvent| {
                      let raw = ev.value();
                      let parsed = if raw.trim().is_empty() {
                        Some(None)
                      } else {
                        raw.trim().parse::<i32>().ok().map(Some)
                      };
                      if let Some(code) = parsed {
                        let _ = workspace.write().set_terminal_exit_code(code);
                      }
                    },
                  }
                }
              }
              label {
                class: "studio-form-field",
                span { class: "studio-form-label", {loc.t("Output", "输出内容")} }
                textarea {
                  class: "studio-form-textarea",
                  "data-testid": "studio-input-term-output",
                  rows: "4",
                  spellcheck: "false",
                  value: "{out_text}",
                  oninput: move |ev: FormEvent| {
                    let _ = workspace.write().set_terminal_output(ev.value());
                  },
                }
              }
              div {
                class: "studio-kv",
                span { class: "studio-kv-key", {loc.t("ANSI Colors", "ANSI 彩色解析")} }
                Switch {
                  checked: ansi_on,
                  size: SwitchSize::Sm,
                  on_checked_change: move |checked: bool| {
                    let _ = workspace.write().set_terminal_ansi(checked);
                  },
                }
              }
            }
          }
        }
      }
    }
  }
}

const FOCUS_MODE_OPTIONS: [(&str, &str, FocusMode); 4] = [
  ("spotlight", "Spotlight (Dim Others)", FocusMode::Spotlight),
  ("band", "Band (Highlight Only)", FocusMode::Band),
  ("box", "Box (Vector Outline)", FocusMode::Box),
  ("popout", "Popout (Elevated Zoom)", FocusMode::Popout),
];

const TONE_OPTIONS: [(&str, &str, Tone); 5] = [
  ("accent", "Accent", Tone::Accent),
  ("info", "Info", Tone::Info),
  ("success", "Success", Tone::Success),
  ("warning", "Warning", Tone::Warning),
  ("danger", "Danger", Tone::Danger),
];

const PLACEMENT_OPTIONS: [(&str, &str, AnnotationPlacement); 3] = [
  ("auto", "Auto", AnnotationPlacement::Auto),
  ("below", "Below Line", AnnotationPlacement::Below),
  ("right", "Right Margin", AnnotationPlacement::Right),
];

const DIFF_MARK_KIND_OPTIONS: [(&str, &str, DiffMarkKind); 3] = [
  ("added", "+ Added Line", DiffMarkKind::Added),
  ("removed", "− Removed Line", DiffMarkKind::Removed),
  ("modified", "~ Modified Line", DiffMarkKind::Modified),
];

fn parse_diff_mark_kind(raw: &str) -> Option<DiffMarkKind> {
  DIFF_MARK_KIND_OPTIONS
    .iter()
    .find(|(id, _, _)| *id == raw)
    .map(|(_, _, v)| *v)
}

const TRANSITION_OPTIONS: [(&str, &str, TransitionKind); 4] = [
  ("magic-move", "Magic Move", TransitionKind::MagicMove),
  ("fade", "Crossfade", TransitionKind::Fade),
  ("typewriter", "Typewriter", TransitionKind::Typewriter),
  ("cut", "Hard Cut", TransitionKind::Cut),
];

fn parse_transition(raw: &str) -> Option<TransitionKind> {
  TRANSITION_OPTIONS
    .iter()
    .find(|(id, _, _)| *id == raw)
    .map(|(_, _, v)| *v)
}

const fn transition_id(tr: TransitionKind) -> &'static str {
  match tr {
    TransitionKind::MagicMove => "magic-move",
    TransitionKind::Fade => "fade",
    TransitionKind::Typewriter => "typewriter",
    TransitionKind::Cut => "cut",
  }
}

fn parse_focus_mode(raw: &str) -> Option<FocusMode> {
  FOCUS_MODE_OPTIONS
    .iter()
    .find(|(id, _, _)| *id == raw)
    .map(|(_, _, v)| *v)
}

fn parse_tone(raw: &str) -> Option<Tone> {
  TONE_OPTIONS
    .iter()
    .find(|(id, _, _)| *id == raw)
    .map(|(_, _, v)| *v)
}

fn parse_placement(raw: &str) -> Option<AnnotationPlacement> {
  PLACEMENT_OPTIONS
    .iter()
    .find(|(id, _, _)| *id == raw)
    .map(|(_, _, v)| *v)
}

const fn tone_id(tone: Tone) -> &'static str {
  match tone {
    Tone::Accent => "accent",
    Tone::Info => "info",
    Tone::Warning => "warning",
    Tone::Danger => "danger",
    Tone::Success => "success",
  }
}

const VISUAL_PLACEMENT_OPTIONS: [(&str, VisualPlacement); 3] = [
  ("auto", VisualPlacement::Auto),
  ("right", VisualPlacement::Right),
  ("bottom", VisualPlacement::Bottom),
];

fn parse_visual_placement(raw: &str) -> Option<VisualPlacement> {
  VISUAL_PLACEMENT_OPTIONS
    .iter()
    .find(|(id, _)| *id == raw)
    .map(|(_, v)| *v)
}

fn non_empty_opt(raw: String) -> Option<String> {
  let trimmed = raw.trim();
  if trimmed.is_empty() {
    None
  } else {
    Some(trimmed.to_owned())
  }
}

fn parse_csv_items(raw: &str) -> Vec<String> {
  raw
    .split(',')
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(ToOwned::to_owned)
    .collect()
}
