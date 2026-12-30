//! Visual form editor pane for `codecard-studio` (`S5.4` + future `S5.5`/`S5.6`).
//!
//! Allows editing card metadata, filenames, languages, code bodies (Single / Split /
//! Diff / Sequence), and terminal output docks without hand-writing YAML/JSON while
//! keeping the canonical [`StudioWorkspace`] `Document` + `raw_source` in lockstep
//! with full `overrides` isolation and atomic Undo/Redo.

use codecard_core::ir::{
  Anchor, AnnotationPlacement, CameraMode, Card, DiffMarkKind, DiffView, FocusMode, SplitLayout,
  ThemePreset, Tone, TransitionKind,
};
use dioxus::prelude::*;
use dioxus_shadcn::{
  Badge, BadgeSize, BadgeVariant, Button, ButtonSize, ButtonVariant, NativeSelect,
  NativeSelectOption, NativeSelectSize, Switch, SwitchSize,
};

use crate::highlight;
use crate::state::{
  EditorPaneScope, StudioWorkspace, extract_line_tokens, format_anchor_summary,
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
) -> Element {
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
  let theme_preset = ws.doc.theme.preset;
  let tab_size = ws.doc.canvas.tab_size;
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
        div { class: "studio-section-title", "Card Metadata" }
        label {
          class: "studio-form-field",
          span { class: "studio-form-label", "Title" }
          input {
            class: "studio-form-input",
            "data-testid": "studio-input-title",
            r#type: "text",
            placeholder: "Card heading...",
            value: "{title}",
            oninput: move |ev: FormEvent| {
              let _ = workspace.write().set_meta_title(ev.value());
            },
          }
        }
        label {
          class: "studio-form-field",
          span { class: "studio-form-label", "Subtitle" }
          input {
            class: "studio-form-input",
            "data-testid": "studio-input-subtitle",
            r#type: "text",
            placeholder: "Optional subtitle...",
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
            span { class: "studio-form-label", "Footer Caption" }
            input {
              class: "studio-form-input",
              "data-testid": "studio-input-caption",
              r#type: "text",
              placeholder: "Figure caption...",
              value: "{caption}",
              oninput: move |ev: FormEvent| {
                let _ = workspace.write().set_meta_caption(ev.value());
              },
            }
          }
          label {
            class: "studio-form-field",
            span { class: "studio-form-label", "Export Slug" }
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
          span { class: "studio-form-label", "Creator Watermark" }
          input {
            class: "studio-form-input",
            "data-testid": "studio-input-watermark",
            r#type: "text",
            placeholder: "@handle · project.dev (optional footer signature)",
            value: "{watermark}",
            oninput: move |ev: FormEvent| {
              let _ = workspace.write().set_meta_watermark(ev.value());
            },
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
          let line_range_text = format!("L{range_start}–L{range_end} · {range_count} lines");
          let code_lang = c.language.clone();
          let code_val = c.code;
          let focused_for_editor = focused_ranges.clone();
          rsx! {
            div {
              class: "studio-section",
              "data-testid": "studio-visual-content",
              div { class: "studio-section-title", "Code Content (Single)" }
              div {
                class: "studio-form-row-3",
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", "Filename" }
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
                  span { class: "studio-form-label", "Language" }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": "Code language",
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
                  span { class: "studio-form-label", "Start Line" }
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
                  span { class: "studio-form-label", "Code" }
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
          let line_range_text = format!("L{range_start}–L{range_end} · {range_count} lines");
          let focused_for_editor = focused_ranges.clone();
          let split_dir = split.layout;
          rsx! {
            div {
              class: "studio-section",
              "data-testid": "studio-visual-content",
              div {
                class: "flex items-center justify-between gap-2",
                div { class: "studio-section-title", "Split Comparison" }
                div {
                  class: "flex items-center gap-1",
                  Button {
                    variant: if split_dir == SplitLayout::Horizontal { ButtonVariant::Secondary } else { ButtonVariant::Ghost },
                    size: ButtonSize::Xs,
                    onclick: move |_| { let _ = workspace.write().set_split_layout(SplitLayout::Horizontal); },
                    "Side-by-Side"
                  }
                  Button {
                    variant: if split_dir == SplitLayout::Vertical { ButtonVariant::Secondary } else { ButtonVariant::Ghost },
                    size: ButtonSize::Xs,
                    onclick: move |_| { let _ = workspace.write().set_split_layout(SplitLayout::Vertical); },
                    "Stacked"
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
                  "Left: {split.left.label}"
                }
                button {
                  r#type: "button",
                  class: "studio-mode-btn",
                  "data-active": if editing_right { "true" } else { "false" },
                  onclick: move |_| split_pane_tab.set("right".to_owned()),
                  "Right: {split.right.label}"
                }
              }
              label {
                class: "studio-form-field",
                span { class: "studio-form-label", "Pane Heading" }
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
                  span { class: "studio-form-label", "Filename" }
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
                  span { class: "studio-form-label", "Language" }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": "Pane language",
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
                  span { class: "studio-form-label", "Start Line" }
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
                  span { class: "studio-form-label", "Pane Code" }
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
          let focused_for_editor = focused_ranges.clone();
          rsx! {
            div {
              class: "studio-section",
              "data-testid": "studio-visual-content",
              div {
                class: "flex items-center justify-between gap-2",
                div { class: "studio-section-title", "Diff Comparison" }
                div {
                  class: "flex items-center gap-1",
                  Button {
                    variant: if diff.view == DiffView::WordInline { ButtonVariant::Secondary } else { ButtonVariant::Ghost },
                    size: ButtonSize::Xs,
                    onclick: move |_| { let _ = workspace.write().set_diff_view(DiffView::WordInline); },
                    "Word Inline"
                  }
                  Button {
                    variant: if diff.view == DiffView::Unified { ButtonVariant::Secondary } else { ButtonVariant::Ghost },
                    size: ButtonSize::Xs,
                    onclick: move |_| { let _ = workspace.write().set_diff_view(DiffView::Unified); },
                    "Unified"
                  }
                }
              }
              div {
                class: "studio-form-row-3",
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", "Filename" }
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
                  span { class: "studio-form-label", "Language" }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": "Diff language",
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
                  span { class: "studio-form-label", "Start Line" }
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
                    span { class: "studio-form-label", "Unified Patch" }
                    span {
                      class: "studio-line-range-badge",
                      "data-testid": "studio-line-range-badge",
                      "L{patch_s}–L{patch_e} · {patch_n} lines"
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
                    span { class: "studio-form-label", "Before (Removed)" }
                    span {
                      class: "studio-line-range-badge",
                      "L{before_s}–L{before_e} · {before_n} lines"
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
                    span { class: "studio-form-label", "After (Added)" }
                    span {
                      class: "studio-line-range-badge",
                      "data-testid": "studio-line-range-badge",
                      "L{after_s}–L{after_e} · {after_n} lines"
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
          let total_steps = seq.steps.len();
          let step = seq.steps.get(active_step);
          let step_id = step.map(|s| s.id.clone()).unwrap_or_default();
          let step_title = step.and_then(|s| s.title.clone()).unwrap_or_default();
          let step_filename = step.and_then(|s| s.filename.clone()).unwrap_or_default();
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
          let inherits_code = step.is_some_and(|s| s.code.is_none());
          let effective_code = seq
            .steps
            .iter()
            .take(active_step + 1)
            .rev()
            .find_map(|s| s.code.as_deref())
            .unwrap_or("")
            .to_owned();
          let seq_line_start = seq.line_start;
          let seq_lang = seq.language.clone();
          let (seq_s, seq_e, seq_n) =
            highlight::compute_line_range(&effective_code, seq_line_start);
          let focused_for_editor = focused_ranges.clone();
          let step_summaries: Vec<(usize, String, String, bool)> = seq
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
              let heading = s
                .title
                .as_deref()
                .filter(|t| !t.trim().is_empty())
                .map_or_else(|| s.id.clone(), ToOwned::to_owned);
              let dur_s = f64::from(s.duration_ms.unwrap_or(3000)) / 1000.0;
              let cam_tag = if s
                .camera
                .as_ref()
                .is_some_and(|c| c.mode == CameraMode::FocusZoom)
              {
                " · zoom"
              } else {
                ""
              };
              let inh_tag = if s.code.is_none() { " · inherit" } else { "" };
              let meta = format!(
                "{} · {dur_s:.1}s{cam_tag}{inh_tag}",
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
                div { class: "studio-section-title", "Storyboard Steps ({total_steps})" }
                div {
                  class: "flex items-center gap-1.5",
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": "Sequence FPS",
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
                    "+ Step"
                  }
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
                        title: "Move step up",
                        onclick: move |_| {
                          let _ = workspace.write().move_sequence_step(idx, -1);
                        },
                        "↑"
                      }
                      Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Xs,
                        disabled: idx + 1 >= total_steps,
                        title: "Move step down",
                        onclick: move |_| {
                          let _ = workspace.write().move_sequence_step(idx, 1);
                        },
                        "↓"
                      }
                      Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Xs,
                        title: "Duplicate step",
                        onclick: move |_| {
                          let _ = workspace.write().duplicate_sequence_step(idx);
                        },
                        "Copy"
                      }
                      Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Xs,
                        disabled: total_steps <= 2,
                        title: "Delete step (minimum 2 steps)",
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
                div { class: "studio-section-title", "Active Step {active_step + 1} / {total_steps}" }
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
                  span { class: "studio-form-label", "Shared File" }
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
                  span { class: "studio-form-label", "Language" }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": "Sequence language",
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
                  span { class: "studio-form-label", "Start Line" }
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
                  span { class: "studio-form-label", "Step Subtitle" }
                  input {
                    class: "studio-form-input",
                    "data-testid": "studio-input-step-title",
                    r#type: "text",
                    placeholder: "Step heading...",
                    value: "{step_title}",
                    oninput: move |ev: FormEvent| {
                      let _ = workspace.write().set_active_step_title(ev.value());
                    },
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", "Step File Override" }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "text",
                    placeholder: "Inherit shared file",
                    value: "{step_filename}",
                    oninput: move |ev: FormEvent| {
                      let _ = workspace.write().set_active_step_filename(ev.value());
                    },
                  }
                }
              }

              // Timing, Transition & Camera controls for the active storyboard step.
              div {
                class: "studio-form-row-3",
                "data-testid": "studio-seq-step-controls",
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", "Transition" }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": "Step transition",
                    on_value_change: move |val: String| {
                      if let Some(tr) = parse_transition(&val) {
                        let _ = workspace.write().set_active_step_timing(None, Some(tr), None);
                      }
                    },
                    for (id, lbl, tr) in TRANSITION_OPTIONS {
                      NativeSelectOption {
                        key: "tr-{id}",
                        value: id.to_owned(),
                        selected: step_transition == tr,
                        "{lbl}"
                      }
                    }
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", "Duration (ms)" }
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
                  span { class: "studio-form-label", "Morph (ms)" }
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
                  span { class: "studio-form-label", "Camera Mode" }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": "Step camera mode",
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
                      "Fit Canvas"
                    }
                    NativeSelectOption {
                      value: "focus-zoom".to_owned(),
                      selected: step_cam_mode == CameraMode::FocusZoom,
                      "Focus Zoom (Push-in)"
                    }
                  }
                }
                if step_cam_mode == CameraMode::FocusZoom {
                  label {
                    class: "studio-form-field",
                    span { class: "studio-form-label", "Zoom Factor (1.0–2.0)" }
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
                    span { class: "studio-form-label", "Inherit Code" }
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

              div {
                class: "studio-form-label-row",
                span {
                  class: "studio-form-label",
                  if inherits_code {
                    "Step Code (Inherited — edit to customize)"
                  } else {
                    "Step Code"
                  }
                }
                div {
                  class: "flex items-center gap-1.5",
                  span {
                    class: "studio-line-range-badge",
                    "data-testid": "studio-line-range-badge",
                    "L{seq_s}–L{seq_e} · {seq_n} lines"
                  }
                  if !inherits_code && active_step > 0 {
                    Button {
                      variant: ButtonVariant::Ghost,
                      size: ButtonSize::Xs,
                      onclick: move |_| {
                        let _ = workspace.write().set_active_step_inherit_code(true);
                      },
                      "Inherit Prev"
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

      // 3. WYSIWYG Focus Highlighting (`focus`) with semantic match/range line picker.
      div {
        class: "studio-section",
        "data-testid": "studio-visual-focus",
        div {
          class: "flex items-center justify-between gap-2",
          div { class: "studio-section-title", "Focus Highlights (Semantic Anchors)" }
          if pane_snap.focus.is_some() {
            Button {
              variant: ButtonVariant::Ghost,
              size: ButtonSize::Xs,
              onclick: move |_| {
                let _ = workspace.write().clear_focus(active_scope);
              },
              "Clear"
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
                  span { class: "studio-form-label", "Emphasis Mode" }
                  NativeSelect {
                    size: NativeSelectSize::Sm,
                    "aria-label": "Focus mode",
                    "data-testid": "studio-focus-mode-select",
                    on_value_change: move |val: String| {
                      if let Some(m) = parse_focus_mode(&val) {
                        let _ = workspace.write().set_focus_mode(active_scope, m);
                      }
                    },
                    for (id, lbl, m) in FOCUS_MODE_OPTIONS {
                      NativeSelectOption {
                        key: "{id}",
                        value: id.to_owned(),
                        selected: cur_mode == m,
                        "{lbl}"
                      }
                    }
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", "Auto-Fold Context" }
                  input {
                    class: "studio-form-input studio-form-mono",
                    r#type: "number",
                    min: "0",
                    max: "20",
                    placeholder: "Off",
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
                        title: "Click to select line; Shift+click or type Start/End below for a range",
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
                  span { class: "studio-form-label", "Start" }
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
                  span { class: "studio-form-label", "End" }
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
                    "aria-label": "New highlight tone",
                    on_value_change: move |val: String| {
                      if let Some(t) = parse_tone(&val) {
                        new_focus_tone.set(t);
                      }
                    },
                    for (id, lbl, t) in TONE_OPTIONS {
                      NativeSelectOption {
                        key: "new-tone-{id}",
                        value: id.to_owned(),
                        selected: new_focus_tone() == t,
                        "{lbl}"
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
                      "+ Highlight L{pane_snap.line_start + a as u32}"
                    } else {
                      "+ Highlight L{pane_snap.line_start + a as u32}–{pane_snap.line_start + b as u32}"
                    }
                  } else {
                    "+ Highlight Line"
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
                  "+ Annotate"
                }
                if pane_snap.supports_fold {
                  Button {
                    variant: ButtonVariant::Ghost,
                    size: ButtonSize::Xs,
                    "data-testid": "studio-add-fold-btn",
                    title: "Collapse selected line(s) behind a semantic fold placeholder",
                    onclick: move |_| {
                      let (s, e) = sel_range.unwrap_or((0, 0));
                      let _ = workspace.write().add_fold_for_lines(active_scope, s, e, None);
                      picker_anchor.set(None);
                      picker_end.set(None);
                    },
                    "+ Fold"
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
                          title: "Attach semantic token callout to `{tok_val}`",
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
                  placeholder: "Exact substring token to annotate...",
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
                  "+ Token Note"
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
                          Ok(loc) => rsx! {
                            span { class: "studio-anchor-status is-ok", "✓ {loc}" }
                          },
                          Err(_) => rsx! {
                            span { class: "studio-anchor-status is-err", "! No match" }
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
                          span { class: "studio-form-label", "Start" }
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
                          span { class: "studio-form-label", "End" }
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
                        "aria-label": "Focus item tone",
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
                        for (id, lbl, t) in TONE_OPTIONS {
                          NativeSelectOption {
                            key: "fi-{item_idx}-{id}",
                            value: id.to_owned(),
                            selected: cur_tone == t,
                            "{lbl}"
                          }
                        }
                      }
                      input {
                        class: "studio-form-input studio-form-mono",
                        r#type: "text",
                        placeholder: "Badge (1, !, ✓)",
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
                      placeholder: "Optional explanation callout...",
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
          div { class: "studio-section-title", "Token Annotations ({pane_snap.annotations.len()})" }
          Button {
            variant: ButtonVariant::Outline,
            size: ButtonSize::Xs,
            onclick: move |_| {
              let target_line = sel_range.map_or(0, |(a, _)| a);
              let _ = workspace
                .write()
                .add_annotation_for_line(active_scope, target_line, new_focus_tone());
            },
            "+ Add"
          }
        }
        if pane_snap.annotations.is_empty() {
          span {
            class: "text-xs text-muted-foreground",
            "Click any line above and press + Annotate to attach a semantic token callout."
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
                          Ok(loc) => rsx! {
                            span { class: "studio-anchor-status is-ok", "✓ {loc}" }
                          },
                          Err(_) => rsx! {
                            span { class: "studio-anchor-status is-err", "! No match" }
                          },
                        }
                      }
                      div {
                        class: "flex items-center gap-1",
                        if has_offset {
                          Button {
                            variant: ButtonVariant::Ghost,
                            size: ButtonSize::Xs,
                            title: "Reset manual drag offset ({dx:+.0}, {dy:+.0})",
                            onclick: move |_| {
                              let _ = workspace.write().reset_callout_override(
                                CalloutEntityKind::Annotation,
                                &ann_id_reset,
                              );
                            },
                            "dx {dx:+.0} · Reset"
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
                      span { class: "studio-form-label", "Match Token" }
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
                                  occurrence: 1,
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
                        "aria-label": "Annotation tone",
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
                        for (id, lbl, t) in TONE_OPTIONS {
                          NativeSelectOption {
                            key: "at-{ann_idx}-{id}",
                            value: id.to_owned(),
                            selected: cur_tone == t,
                            "{lbl}"
                          }
                        }
                      }
                      NativeSelect {
                        size: NativeSelectSize::Sm,
                        "aria-label": "Annotation placement",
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
                        for (id, lbl, p) in PLACEMENT_OPTIONS {
                          NativeSelectOption {
                            key: "ap-{ann_idx}-{id}",
                            value: id.to_owned(),
                            selected: cur_placement == p,
                            "{lbl}"
                          }
                        }
                      }
                    }
                    input {
                      class: "studio-form-input",
                      r#type: "text",
                      placeholder: "Annotation text...",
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

      // 4.5. Semantic Code Folding (`fold`) interactive list.
      if pane_snap.supports_fold {
        div {
          class: "studio-section",
          "data-testid": "studio-visual-folds",
          div {
            class: "flex items-center justify-between gap-2",
            div { class: "studio-section-title", "Folded Ranges ({pane_snap.folds.len()})" }
            Button {
              variant: ButtonVariant::Outline,
              size: ButtonSize::Xs,
              onclick: move |_| {
                let (s, e) = sel_range.unwrap_or((0, 0));
                let _ = workspace.write().add_fold_for_lines(active_scope, s, e, None);
              },
              "+ Fold Selection"
            }
          }
          if pane_snap.folds.is_empty() {
            span {
              class: "text-xs text-muted-foreground",
              "Select boilerplate line(s) above and press + Fold to collapse them into a neat placeholder."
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
                            Ok(loc) => rsx! {
                              span { class: "studio-anchor-status is-ok", "✓ {loc}" }
                            },
                            Err(_) => rsx! {
                              span { class: "studio-anchor-status is-err", "! No match" }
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
                        placeholder: "Placeholder text (e.g. ... setup omitted ...)",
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
            div { class: "studio-section-title", "Line Diff Marks ({pane_snap.diff_marks.len()})" }
            div {
              class: "flex items-center gap-1",
              Button {
                variant: ButtonVariant::Outline,
                size: ButtonSize::Xs,
                title: "Mark selected line(s) as Added (+)",
                onclick: move |_| {
                  let (s, e) = sel_range.unwrap_or((0, 0));
                  let _ =
                    workspace
                      .write()
                      .add_diff_mark_for_lines(active_scope, s, e, DiffMarkKind::Added);
                },
                "+ Add"
              }
              Button {
                variant: ButtonVariant::Outline,
                size: ButtonSize::Xs,
                title: "Mark selected line(s) as Removed (-)",
                onclick: move |_| {
                  let (s, e) = sel_range.unwrap_or((0, 0));
                  let _ =
                    workspace
                      .write()
                      .add_diff_mark_for_lines(active_scope, s, e, DiffMarkKind::Removed);
                },
                "− Del"
              }
              Button {
                variant: ButtonVariant::Outline,
                size: ButtonSize::Xs,
                title: "Mark selected line(s) as Modified (~)",
                onclick: move |_| {
                  let (s, e) = sel_range.unwrap_or((0, 0));
                  let _ = workspace.write().add_diff_mark_for_lines(
                    active_scope,
                    s,
                    e,
                    DiffMarkKind::Modified,
                  );
                },
                "~ Mod"
              }
            }
          }
          if pane_snap.diff_marks.is_empty() {
            span {
              class: "text-xs text-muted-foreground",
              "Select line(s) above and press + Add / − Del / ~ Mod to highlight line changes."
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
                            Ok(loc) => rsx! {
                              span { class: "studio-anchor-status is-ok", "✓ {loc}" }
                            },
                            Err(_) => rsx! {
                              span { class: "studio-anchor-status is-err", "! No match" }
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
                        "aria-label": "Diff mark kind",
                        on_value_change: move |val: String| {
                          if let Some(kind) = parse_diff_mark_kind(&val) {
                            let _ =
                              workspace
                                .write()
                                .update_diff_mark_kind(active_scope, mark_idx, kind);
                          }
                        },
                        for (id, lbl, k) in DIFF_MARK_KIND_OPTIONS {
                          NativeSelectOption {
                            key: "dm-{mark_idx}-{id}",
                            value: id.to_owned(),
                            selected: cur_kind == k,
                            "{lbl}"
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
          div { class: "studio-section-title", "Terminal Output Dock" }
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
                  span { class: "studio-form-label", "Command" }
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
                  span { class: "studio-form-label", "Exit Code" }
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
                span { class: "studio-form-label", "Output" }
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
                span { class: "studio-kv-key", "ANSI Colors" }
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
