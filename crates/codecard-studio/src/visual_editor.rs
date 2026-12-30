//! Visual form editor pane for `codecard-studio` (`S5.4` + future `S5.5`/`S5.6`).
//!
//! Allows editing card metadata, filenames, languages, code bodies (Single / Split /
//! Diff / Sequence), and terminal output docks without hand-writing YAML/JSON while
//! keeping the canonical [`StudioWorkspace`] `Document` + `raw_source` in lockstep
//! with full `overrides` isolation and atomic Undo/Redo.

use codecard_core::ir::{Card, DiffView, SplitLayout};
use dioxus::prelude::*;
use dioxus_shadcn::{
  Badge, BadgeSize, BadgeVariant, Button, ButtonSize, ButtonVariant, NativeSelect,
  NativeSelectOption, NativeSelectSize, Switch, SwitchSize,
};

use crate::state::StudioWorkspace;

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

/// Visual content form bound reactively to `workspace` (the single source of truth).
#[component]
pub fn VisualCardEditor(mut workspace: Signal<StudioWorkspace>) -> Element {
  let mut split_pane_tab = use_signal(|| "left".to_owned());

  let ws = workspace.read();
  let title = ws.doc.meta.title.clone();
  let subtitle = ws.doc.meta.subtitle.clone().unwrap_or_default();
  let caption = ws.doc.meta.caption.clone().unwrap_or_default();
  let slug = ws.doc.meta.slug.clone();
  let card = ws.doc.card.clone();
  let active_step = ws.active_step;
  let terminal = ws.active_terminal().cloned();
  drop(ws);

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
      }

      // 2. Kind-specific code content editor.
      match card {
        Card::Single(c) => {
          let filename = c.filename.unwrap_or_default();
          let lang_opts = language_options_for(&c.language);
          let line_start_str = c.line_start.to_string();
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
              label {
                class: "studio-form-field",
                span { class: "studio-form-label", "Code" }
                textarea {
                  class: "studio-form-textarea",
                  "data-testid": "studio-input-code",
                  rows: "12",
                  spellcheck: "false",
                  autocomplete: "off",
                  autocapitalize: "off",
                  value: "{c.code}",
                  oninput: move |ev: FormEvent| {
                    let _ = workspace.write().set_single_code(ev.value());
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
          let pane_line_start = pane.line_start.to_string();
          let pane_code = pane.code.clone();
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
              label {
                class: "studio-form-field",
                span { class: "studio-form-label", "Pane Code" }
                textarea {
                  class: "studio-form-textarea",
                  "data-testid": "studio-input-code",
                  rows: "11",
                  spellcheck: "false",
                  autocomplete: "off",
                  autocapitalize: "off",
                  value: "{pane_code}",
                  oninput: move |ev: FormEvent| {
                    let val = ev.value();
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
          let line_start_str = diff.line_start.to_string();
          let is_patch_mode = diff.patch.is_some();
          let before_code = diff.before.unwrap_or_default();
          let after_code = diff.after.unwrap_or_default();
          let patch_code = diff.patch.unwrap_or_default();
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
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", "Unified Patch" }
                  textarea {
                    class: "studio-form-textarea",
                    "data-testid": "studio-input-diff-patch",
                    rows: "12",
                    spellcheck: "false",
                    value: "{patch_code}",
                    oninput: move |ev: FormEvent| {
                      let _ = workspace.write().set_diff_patch(ev.value());
                    },
                  }
                }
              } else {
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", "Before (Removed)" }
                  textarea {
                    class: "studio-form-textarea",
                    "data-testid": "studio-input-diff-before",
                    rows: "6",
                    spellcheck: "false",
                    autocomplete: "off",
                    autocapitalize: "off",
                    value: "{before_code}",
                    oninput: move |ev: FormEvent| {
                      let _ = workspace.write().set_diff_before(ev.value());
                    },
                  }
                }
                label {
                  class: "studio-form-field",
                  span { class: "studio-form-label", "After (Added)" }
                  textarea {
                    class: "studio-form-textarea",
                    "data-testid": "studio-input-diff-after",
                    rows: "6",
                    spellcheck: "false",
                    autocomplete: "off",
                    autocapitalize: "off",
                    value: "{after_code}",
                    oninput: move |ev: FormEvent| {
                      let _ = workspace.write().set_diff_after(ev.value());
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
          let total_steps = seq.steps.len();
          let step = seq.steps.get(active_step);
          let step_id = step.map(|s| s.id.clone()).unwrap_or_default();
          let step_title = step.and_then(|s| s.title.clone()).unwrap_or_default();
          let step_filename = step.and_then(|s| s.filename.clone()).unwrap_or_default();
          let inherits_code = step.is_some_and(|s| s.code.is_none());
          let effective_code = seq
            .steps
            .iter()
            .take(active_step + 1)
            .rev()
            .find_map(|s| s.code.as_deref())
            .unwrap_or("")
            .to_owned();
          rsx! {
            div {
              class: "studio-section",
              "data-testid": "studio-visual-content",
              div {
                class: "flex items-center justify-between gap-2",
                div { class: "studio-section-title", "Sequence Step {active_step + 1} / {total_steps}" }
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
              div {
                class: "flex items-center justify-between gap-2",
                span {
                  class: "studio-form-label",
                  if inherits_code {
                    "Step Code (Inherited from previous step — edit to customize)"
                  } else {
                    "Step Code"
                  }
                }
                if !inherits_code && active_step > 0 {
                  Button {
                    variant: ButtonVariant::Ghost,
                    size: ButtonSize::Xs,
                    onclick: move |_| {
                      let _ = workspace.write().set_active_step_code(None);
                    },
                    "Inherit Prev"
                  }
                }
              }
              textarea {
                class: "studio-form-textarea",
                "data-testid": "studio-input-code",
                rows: "9",
                spellcheck: "false",
                autocomplete: "off",
                autocapitalize: "off",
                value: "{effective_code}",
                oninput: move |ev: FormEvent| {
                  let _ = workspace.write().set_active_step_code(Some(ev.value()));
                },
              }
            }
          }
        }
      }

      // 3. Bottom Terminal Output Dock section (shared across all 4 card kinds).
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
