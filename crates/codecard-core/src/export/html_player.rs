//! Pure-Rust, zero-CDN, single-file offline interactive HTML algorithm player exporter.
//!
//! Pre-renders every step of a [`Document`] into geometry-locked, selectable pure-vector
//! `BrowserClean` SVG slides and pairs them with a `< 5 KB` strictly CSP-safe vanilla JS
//! controller (zero `eval`, zero `innerHTML`, zero external network requests, zero `backdrop-filter`).
//!
//! 100% pure Rust with zero extra dependencies and full `wasm32-unknown-unknown` compatibility.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::json;

use crate::animate::{Storyboard, build_storyboard};
use crate::ir::{Card, Document, ThemePreset, Tone};
use crate::layout::PaneRow;
use crate::render::{RenderError, SvgTarget, render_layout_svg};
use crate::text::{TextEngine, TextRenderMode};
use crate::theme::ResolvedTheme;

/// Configuration options for [`export_document_html_player`] and [`export_storyboard_html_player`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HtmlPlayerOptions {
  /// Compact, borderless mode designed for Markdown blog / Slidev / DioxusPress `<iframe>` embeds.
  pub embed: bool,
  /// 0-based step index shown on initial load (clamped to valid range).
  pub initial_step: usize,
  /// Start auto-playing steps immediately on load (default `false`).
  pub autoplay: bool,
}

/// Builds a geometry-locked storyboard (plus a companion opposite-polarity theme storyboard
/// for runtime Light/Dark switching) and exports a standalone offline interactive HTML player.
pub fn export_document_html_player(
  doc: &Document,
  engine: &mut TextEngine,
  options: &HtmlPlayerOptions,
) -> Result<String, RenderError> {
  let storyboard = build_storyboard(doc, engine, TextRenderMode::BrowserClean)?;
  let primary_theme =
    ResolvedTheme::resolve(&doc.theme).map_err(crate::layout::LayoutError::from)?;
  let mut alt_doc = doc.clone();
  alt_doc.theme.preset = if primary_theme.is_light {
    ThemePreset::TokyoNight
  } else {
    ThemePreset::GithubLight
  };
  let alt_storyboard = build_storyboard(&alt_doc, engine, TextRenderMode::BrowserClean).ok();
  let alt_pair = alt_storyboard.as_ref().map(|sb| (&alt_doc, sb));
  export_storyboard_html_player_inner(doc, &storyboard, alt_pair, options)
}

/// Exports a pre-built [`Storyboard`] as a standalone offline interactive HTML player.
pub fn export_storyboard_html_player(
  doc: &Document,
  storyboard: &Storyboard,
  options: &HtmlPlayerOptions,
) -> Result<String, RenderError> {
  export_storyboard_html_player_inner(doc, storyboard, None, options)
}

fn export_storyboard_html_player_inner(
  doc: &Document,
  storyboard: &Storyboard,
  alt_pair: Option<(&Document, &Storyboard)>,
  options: &HtmlPlayerOptions,
) -> Result<String, RenderError> {
  let theme = ResolvedTheme::resolve(&doc.theme).map_err(crate::layout::LayoutError::from)?;
  let alt_theme = match alt_pair {
    Some((alt_doc, _)) => ResolvedTheme::resolve(&alt_doc.theme).ok(),
    None => None,
  };
  let step_count = storyboard.steps.len().max(1);
  let initial_step = options.initial_step.min(step_count.saturating_sub(1));

  // Derive both dark and light player chrome palettes so runtime Light/Dark toggling
  // looks native and WCAG-AA sharp in both modes without CSS inversion hacks.
  let is_dark = !theme.is_light;
  let primary_mode = if is_dark { "dark" } else { "light" };
  let alt_mode = if is_dark { "light" } else { "dark" };
  let fallback_light = ResolvedTheme::resolve(&crate::ir::ThemeConfig {
    preset: ThemePreset::GithubLight,
    ..doc.theme.clone()
  })
  .ok();
  let fallback_dark = ResolvedTheme::resolve(&crate::ir::ThemeConfig {
    preset: ThemePreset::TokyoNight,
    ..doc.theme.clone()
  })
  .ok();
  let dark_theme = if is_dark {
    &theme
  } else {
    alt_theme
      .as_ref()
      .or(fallback_dark.as_ref())
      .unwrap_or(&theme)
  };
  let light_theme = if !is_dark {
    &theme
  } else {
    alt_theme
      .as_ref()
      .or(fallback_light.as_ref())
      .unwrap_or(&theme)
  };

  let dark_surface = dark_theme.chrome_bg.to_hex();
  let dark_control = dark_theme.card_bg.to_hex();
  let dark_border = dark_theme.border.to_hex();
  let dark_fg = dark_theme.title_fg.to_hex();
  let dark_muted = dark_theme.subtitle_fg.to_hex();
  let dark_accent = dark_theme.tone(Tone::Accent).stroke.to_hex();
  let dark_success = dark_theme.tone(Tone::Success).stroke.to_hex();

  let light_surface = light_theme.chrome_bg.to_hex();
  let light_control = light_theme.card_bg.to_hex();
  let light_border = light_theme.border.to_hex();
  let light_fg = light_theme.title_fg.to_hex();
  let light_muted = light_theme.subtitle_fg.to_hex();
  let light_accent = light_theme.tone(Tone::Accent).stroke.to_hex();
  let light_success = light_theme.tone(Tone::Success).stroke.to_hex();

  // Extract optional visual invariant note per step for accessibility & footer captions.
  let step_notes: Vec<Option<String>> = match &doc.card {
    Card::Sequence(seq) => seq
      .steps
      .iter()
      .map(|s| s.visual.as_ref().and_then(|v| v.note.clone()))
      .collect(),
    Card::Single(s) => vec![s.visual.as_ref().and_then(|v| v.note.clone())],
    Card::Split(_) | Card::Diff(_) => vec![None],
  };

  // Pass 1: Build cross-step click-to-jump map from `(filename, display_line)` -> visited step indices.
  let mut line_to_steps: BTreeMap<(String, u32), Vec<usize>> = BTreeMap::new();
  if step_count > 1 {
    for (s_idx, step) in storyboard.steps.iter().enumerate() {
      let file_key = step.filename.clone().unwrap_or_default();
      if let Some(pane) = step.layout.panes.first() {
        for row in &pane.rows {
          if let PaneRow::Code(c) = row
            && !c.is_continuation
          {
            let is_visited =
              pane.cursor_line == Some(c.source_line_idx) || c.focus_group_idx.is_some();
            if is_visited {
              let ln = c.display_line_no.unwrap_or((c.source_line_idx + 1) as u32);
              let entry = line_to_steps.entry((file_key.clone(), ln)).or_default();
              if !entry.contains(&s_idx) {
                entry.push(s_idx);
              }
            }
          }
        }
      }
    }
  }

  let mut primary_slides_html = String::with_capacity(step_count * 12_000);
  let mut alt_slides_html = String::with_capacity(if alt_pair.is_some() {
    step_count * 12_000
  } else {
    0
  });
  let mut steps_meta = Vec::with_capacity(step_count);

  for (idx, step) in storyboard.steps.iter().enumerate() {
    let title = storyboard.step_title(idx);
    let alt = storyboard.step_alt(idx);
    let raw_svg = render_layout_svg(
      &step.layout,
      &title,
      &alt,
      TextRenderMode::BrowserClean,
      SvgTarget::Web,
    );
    let (line_jumps_json, gutter_hits_svg) =
      build_step_line_jump_overlay(step, idx, storyboard, &line_to_steps);
    let svg = inject_line_hits_svg(&scope_slide_svg_ids(&raw_svg, idx, ""), &gutter_hits_svg);
    let active_cls = if idx == initial_step {
      " is-active"
    } else {
      ""
    };
    let aria_hidden = if idx == initial_step { "false" } else { "true" };
    let _ = writeln!(
      primary_slides_html,
      "          <div class=\"cc-slide{active_cls}\" data-step=\"{idx}\" aria-hidden=\"{aria_hidden}\">\n{svg}\n          </div>"
    );

    if let Some((_, alt_sb)) = alt_pair
      && let Some(alt_step) = alt_sb.steps.get(idx)
    {
      let alt_raw = render_layout_svg(
        &alt_step.layout,
        &alt_sb.step_title(idx),
        &alt_sb.step_alt(idx),
        TextRenderMode::BrowserClean,
        SvgTarget::Web,
      );
      let alt_svg = inject_line_hits_svg(
        &scope_slide_svg_ids(&alt_raw, idx, "-alt"),
        &gutter_hits_svg,
      );
      let _ = writeln!(
        alt_slides_html,
        "          <div class=\"cc-slide{active_cls}\" data-step=\"{idx}\" aria-hidden=\"{aria_hidden}\">\n{alt_svg}\n          </div>"
      );
    }

    let step_label = step
      .title
      .clone()
      .filter(|s| !s.trim().is_empty())
      .unwrap_or_else(|| format!("Step {}", idx + 1));
    let note = step_notes.get(idx).and_then(Clone::clone);
    steps_meta.push(json!({
      "index": idx,
      "id": step.id,
      "title": step_label,
      "note": note,
      "duration_ms": step.duration_ms.max(600),
      "code": step.code,
      "filename": step.filename,
      "language": step.language,
      "lineJumps": line_jumps_json,
    }));
  }

  let aspect_w = storyboard.canvas_width.max(1.0);
  let aspect_h = storyboard.canvas_height.max(1.0);

  let payload_json = serde_json::to_string(&json!({
    "slug": doc.meta.slug,
    "title": doc.meta.title,
    "subtitle": doc.meta.subtitle,
    "stepCount": step_count,
    "initialStep": initial_step,
    "initialTheme": primary_mode,
    "dualTheme": alt_pair.is_some(),
    "vb": [aspect_w, aspect_h],
    "autoplay": options.autoplay && step_count > 1,
    "embed": options.embed,
    "steps": steps_meta,
  }))
  .unwrap_or_else(|_| "{}".to_owned());
  // Escape `</` and `<!--` so user code inside JSON can never prematurely close `<script>`.
  let safe_json = payload_json.replace("</", "<\\/").replace("<!--", "<\\!--");

  let escaped_title = escape_html(&doc.meta.title);
  let escaped_subtitle = doc.meta.subtitle.as_deref().map(escape_html);
  let body_class = if options.embed {
    "cc-body cc-embed"
  } else {
    "cc-body"
  };

  let mut badges_html = String::new();
  if !options.embed && !doc.meta.badges.is_empty() {
    badges_html.push_str("<div class=\"cc-badges\">");
    for badge in &doc.meta.badges {
      let tone_color = theme.tone(badge.tone).stroke.to_hex();
      let tone_cls = tone_class(badge.tone);
      let _ = write!(
        badges_html,
        "<span class=\"cc-badge cc-tone-{tone_cls}\" style=\"--cc-tone:{tone_color}\">{}</span>",
        escape_html(&badge.text)
      );
    }
    badges_html.push_str("</div>");
  }

  let mut dots_html = String::new();
  if step_count > 1 {
    for (idx, step) in storyboard.steps.iter().enumerate() {
      let label = step
        .title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(escape_html)
        .unwrap_or_else(|| format!("Step {}", idx + 1));
      let active_cls = if idx == initial_step {
        " is-active"
      } else {
        ""
      };
      let current_attr = if idx == initial_step {
        " aria-current=\"step\""
      } else {
        ""
      };
      let _ = write!(
        dots_html,
        "<button type=\"button\" class=\"cc-dot{active_cls}\" data-goto=\"{idx}\" title=\"{label}\" aria-label=\"Step {}: {label}\"{current_attr}></button>",
        idx + 1
      );
    }
  }

  let initial_label = storyboard
    .steps
    .get(initial_step)
    .and_then(|s| s.title.as_deref())
    .filter(|s| !s.trim().is_empty())
    .map(escape_html)
    .unwrap_or_else(|| format!("Step {}", initial_step + 1));
  let theme_btn_label = if is_dark {
    "&#9728; Light"
  } else {
    "&#9790; Dark"
  };

  let header_html = if options.embed {
    String::new()
  } else {
    let sub_block = match escaped_subtitle {
      Some(ref s) if !s.trim().is_empty() => format!("<p class=\"cc-subtitle\">{s}</p>"),
      _ => String::new(),
    };
    format!(
      "    <header class=\"cc-header\">\n      <div class=\"cc-title-wrap\">\n        <h1 class=\"cc-title\">{escaped_title}</h1>\n        {sub_block}\n      </div>\n      {badges_html}\n    </header>\n"
    )
  };

  let transport_html = if step_count > 1 {
    format!(
      r#"      <div class="cc-bar-row">
        <div class="cc-group">
          <button type="button" class="cc-btn" id="cc-prev" title="Previous step (Left Arrow)" aria-label="Previous step">&#9664; Prev</button>
          <button type="button" class="cc-btn cc-btn-primary" id="cc-play" title="Play / Pause (Space)" aria-label="Play or pause">&#9654; Play</button>
          <button type="button" class="cc-btn" id="cc-next" title="Next step (Right Arrow)" aria-label="Next step">Next &#9654;</button>
          <button type="button" class="cc-btn" id="cc-loop" aria-pressed="false" title="Toggle loop playback">Loop</button>
          <select class="cc-select" id="cc-speed" aria-label="Playback speed" title="Playback speed">
            <option value="0.5">0.5x</option>
            <option value="1" selected>1.0x</option>
            <option value="1.5">1.5x</option>
            <option value="2">2.0x</option>
          </select>
        </div>
        <div class="cc-status">
          <span class="cc-counter" id="cc-counter">{} / {}</span>
          <span class="cc-step-label" id="cc-step-label">{initial_label}</span>
        </div>
        <div class="cc-group">
          <button type="button" class="cc-btn" id="cc-theme" title="Switch Light / Dark theme (T)" aria-label="Switch Light or Dark theme">{theme_btn_label}</button>
          <button type="button" class="cc-btn" id="cc-copy" title="Copy current step source code (C)">Copy Code</button>
          <button type="button" class="cc-btn" id="cc-fs" title="Toggle fullscreen (F)">Fullscreen</button>
        </div>
      </div>
      <div class="cc-scrubber" id="cc-scrubber" role="tablist" aria-label="Walkthrough steps">{dots_html}</div>"#,
      initial_step + 1,
      step_count
    )
  } else {
    format!(
      r#"      <div class="cc-bar-row">
        <div class="cc-status">
          <span class="cc-step-label" id="cc-step-label">Static CodeCard</span>
        </div>
        <div class="cc-group">
          <button type="button" class="cc-btn" id="cc-theme" title="Switch Light / Dark theme (T)" aria-label="Switch Light or Dark theme">{theme_btn_label}</button>
          <button type="button" class="cc-btn" id="cc-copy" title="Copy source code (C)">Copy Code</button>
          <button type="button" class="cc-btn" id="cc-fs" title="Toggle fullscreen (F)">Fullscreen</button>
        </div>
      </div>"#
    )
  };

  let stage_layers_html = if alt_pair.is_some() {
    format!(
      "        <div class=\"cc-theme-layer\" data-layer=\"{primary_mode}\">\n{primary_slides_html}        </div>\n        <div class=\"cc-theme-layer\" data-layer=\"{alt_mode}\">\n{alt_slides_html}        </div>\n"
    )
  } else {
    format!(
      "        <div class=\"cc-theme-layer cc-theme-only\" data-layer=\"{primary_mode}\">\n{primary_slides_html}        </div>\n"
    )
  };

  let html = format!(
    r#"<!DOCTYPE html>
<html lang="en" data-cc-theme="{primary_mode}">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="generator" content="CodeCard">
  <link rel="icon" href="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'%3E%3Crect width='16' height='16' rx='4' fill='%231a1b26'/%3E%3Cpath d='M5 4l6 4-6 4z' fill='%237aa2f7'/%3E%3C/svg%3E">
  <title>{escaped_title}</title>
  <style>
    :root, [data-cc-theme="dark"] {{
      --cc-page-bg: #0b0e14;
      --cc-surface: {dark_surface};
      --cc-control: {dark_control};
      --cc-border: {dark_border};
      --cc-fg: {dark_fg};
      --cc-muted: {dark_muted};
      --cc-accent: {dark_accent};
      --cc-success: {dark_success};
      color-scheme: dark;
    }}
    [data-cc-theme="light"] {{
      --cc-page-bg: #f3f5f9;
      --cc-surface: {light_surface};
      --cc-control: {light_control};
      --cc-border: {light_border};
      --cc-fg: {light_fg};
      --cc-muted: {light_muted};
      --cc-accent: {light_accent};
      --cc-success: {light_success};
      color-scheme: light;
    }}
    * {{ box-sizing: border-box; }}
    html, body {{
      margin: 0;
      padding: 0;
      background: var(--cc-page-bg);
      color: var(--cc-fg);
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "Inter", "PingFang SC", "Noto Sans CJK SC", sans-serif;
      -webkit-font-smoothing: antialiased;
      transition: background-color 180ms ease, color 180ms ease;
    }}
    .cc-body {{
      min-height: 100vh;
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      padding: 20px 18px 24px;
    }}
    .cc-body.cc-embed {{
      min-height: auto;
      padding: 0;
      background: transparent;
      align-items: stretch;
      justify-content: flex-start;
    }}
    .cc-player {{
      width: 100%;
      max-width: 1280px;
      display: flex;
      flex-direction: column;
      gap: 12px;
    }}
    .cc-embed .cc-player {{
      max-width: none;
      gap: 8px;
    }}
    .cc-header {{
      display: flex;
      flex-wrap: wrap;
      align-items: flex-end;
      justify-content: space-between;
      gap: 10px 16px;
      padding: 0 2px;
    }}
    .cc-title {{
      margin: 0;
      font-size: 18px;
      font-weight: 700;
      line-height: 1.3;
      color: var(--cc-fg);
    }}
    .cc-subtitle {{
      margin: 4px 0 0;
      font-size: 13px;
      color: var(--cc-muted);
    }}
    .cc-badges {{
      display: flex;
      flex-wrap: wrap;
      gap: 6px;
    }}
    .cc-badge {{
      display: inline-flex;
      align-items: center;
      padding: 2px 9px;
      border-radius: 999px;
      font-size: 12px;
      font-weight: 600;
      border: 1px solid var(--cc-tone, var(--cc-accent));
      color: var(--cc-fg);
      background: var(--cc-surface);
    }}
    .cc-stage-shell {{
      position: relative;
      width: 100%;
      border-radius: 12px;
      border: 1px solid var(--cc-border);
      background: var(--cc-control);
      overflow: hidden;
    }}
    .cc-embed .cc-stage-shell {{
      border-radius: 8px;
    }}
    .cc-stage {{
      position: relative;
      width: 100%;
      aspect-ratio: {aspect_w:.1} / {aspect_h:.1};
    }}
    .cc-theme-layer {{
      position: absolute;
      inset: 0;
      width: 100%;
      height: 100%;
    }}
    [data-cc-theme="dark"] .cc-theme-layer[data-layer="light"]:not(.cc-theme-only),
    [data-cc-theme="light"] .cc-theme-layer[data-layer="dark"]:not(.cc-theme-only) {{
      display: none;
    }}
    .cc-slide {{
      position: absolute;
      inset: 0;
      width: 100%;
      height: 100%;
      display: flex;
      align-items: center;
      justify-content: center;
      opacity: 0;
      transform: translateY(5px) scale(0.994);
      visibility: hidden;
      pointer-events: none;
      transition: opacity 220ms cubic-bezier(0.22, 1, 0.36, 1), transform 220ms cubic-bezier(0.22, 1, 0.36, 1), visibility 220ms;
    }}
    .cc-slide.is-active {{
      opacity: 1;
      transform: translateY(0) scale(1);
      visibility: visible;
      pointer-events: auto;
      z-index: 2;
    }}
    .cc-slide > svg {{
      display: block;
      width: 100%;
      height: 100%;
    }}
    .cc-line-hit {{
      fill: transparent;
      cursor: pointer;
      transition: fill-opacity 140ms ease;
    }}
    .cc-line-hit:hover {{
      fill: var(--cc-accent);
      fill-opacity: 0.22;
    }}
    @media (prefers-reduced-motion: reduce) {{
      .cc-slide {{ transition: none; transform: none; }}
    }}
    .cc-controls {{
      display: flex;
      flex-direction: column;
      gap: 10px;
      padding: 10px 12px;
      border-radius: 10px;
      border: 1px solid var(--cc-border);
      background: var(--cc-surface);
    }}
    .cc-embed .cc-controls {{
      padding: 8px 10px;
      gap: 8px;
      border-radius: 8px;
    }}
    .cc-bar-row {{
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: 8px 12px;
    }}
    .cc-group {{
      display: inline-flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 6px;
    }}
    .cc-btn, .cc-select {{
      appearance: none;
      height: 30px;
      padding: 0 10px;
      border-radius: 6px;
      border: 1px solid var(--cc-border);
      background: var(--cc-control);
      color: var(--cc-fg);
      font-size: 12px;
      font-weight: 600;
      line-height: 1;
      cursor: pointer;
      white-space: nowrap;
      display: inline-flex;
      align-items: center;
      gap: 4px;
    }}
    .cc-btn:hover, .cc-select:hover {{
      border-color: var(--cc-accent);
    }}
    .cc-btn:disabled {{
      opacity: 0.42;
      cursor: not-allowed;
    }}
    .cc-btn-primary, .cc-btn[aria-pressed="true"] {{
      border-color: var(--cc-accent);
      background: var(--cc-accent);
      color: #ffffff;
    }}
    .cc-btn.is-copied {{
      border-color: var(--cc-success);
      color: var(--cc-success);
    }}
    .cc-status {{
      display: flex;
      align-items: center;
      gap: 8px;
      min-width: 0;
      flex: 1 1 200px;
    }}
    .cc-counter {{
      flex-shrink: 0;
      padding: 3px 8px;
      border-radius: 999px;
      background: var(--cc-control);
      border: 1px solid var(--cc-border);
      font-family: ui-monospace, "SFMono-Regular", Menlo, Monaco, Consolas, monospace;
      font-size: 11px;
      font-weight: 700;
      color: var(--cc-fg);
    }}
    .cc-step-label {{
      font-size: 12.5px;
      color: var(--cc-muted);
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }}
    .cc-scrubber {{
      display: flex;
      align-items: center;
      gap: 6px;
      width: 100%;
    }}
    .cc-dot {{
      flex: 1 1 0;
      height: 7px;
      padding: 0;
      border: 0;
      border-radius: 999px;
      background: var(--cc-border);
      cursor: pointer;
      transition: background-color 0.16s ease, transform 0.16s ease;
    }}
    .cc-dot:hover {{
      background: var(--cc-muted);
    }}
    .cc-dot.is-active {{
      background: var(--cc-accent);
      transform: scaleY(1.25);
    }}
    .cc-kbd-hint {{
      margin: 0;
      font-size: 11px;
      color: var(--cc-muted);
      text-align: right;
    }}
    .cc-embed .cc-kbd-hint {{
      display: none;
    }}
  </style>
</head>
<body class="{body_class}">
  <main class="cc-player" id="cc-player">
{header_html}    <section class="cc-stage-shell" aria-live="polite">
      <div class="cc-stage" id="cc-stage">
{stage_layers_html}      </div>
    </section>
    <nav class="cc-controls" aria-label="CodeCard playback controls">
{transport_html}
    </nav>
    <p class="cc-kbd-hint">Shortcuts: &larr;/&rarr; Step &middot; Space Play/Pause &middot; 1-9 Jump &middot; Click Code Line &middot; T Theme &middot; C Copy &middot; F Fullscreen</p>
  </main>
  <script type="application/json" id="cc-data">{safe_json}</script>
  <script>{PLAYER_JS}</script>
</body>
</html>
"#
  );

  Ok(html)
}

/// Strictly CSP-safe, zero-dependency, `< 5 KB` vanilla JS interactive controller.
/// Supports step navigation, smooth CSS transitions, Light/Dark theme switching,
/// click-code-line step jumping, clipboard copy, fullscreen, and keyboard shortcuts.
/// Uses zero `eval`, zero `Function`, zero `innerHTML`, and zero external network requests.
const PLAYER_JS: &str = r#"(function(){
"use strict";
var D=document,Q=function(s){return D.getElementById(s);},ga=function(e,k){return e.getAttribute(k);},sa=function(e,k,v){e.setAttribute(k,v);},onE=function(e,v,f){if(e)e.addEventListener(v,f);},de=Q("cc-data"),d;
if(!de)return;
try{d=JSON.parse(de.textContent||"{}");}catch(_){return;}
var st=Array.isArray(d.steps)?d.steps:[],n=st.length;
if(!n)return;
var sl=[].slice.call(D.querySelectorAll(".cc-slide")),dt=[].slice.call(D.querySelectorAll(".cc-dot"));
var pv=Q("cc-prev"),nx=Q("cc-next"),pl=Q("cc-play"),lpB=Q("cc-loop"),sp=Q("cc-speed"),
    cn=Q("cc-counter"),lb=Q("cc-step-label"),th=Q("cc-theme"),cp=Q("cc-copy"),
    fs=Q("cc-fs"),rt=Q("cc-player"),sg=Q("cc-stage");
var i=Math.max(0,Math.min(n-1,Number(d.initialStep)||0)),on=false,lp=false,rtV=1,tm=null;
var md=ga(D.documentElement,"data-cc-theme")||d.initialTheme||"dark";
function stop(){if(tm!==null){clearTimeout(tm);tm=null;}}
function sTh(){sa(D.documentElement,"data-cc-theme",md);if(th)th.textContent=md==="dark"?"\u2600 Light":"\u263E Dark";}
function flip(){md=md==="dark"?"light":"dark";sTh();}
function sync(){
  sl.forEach(function(x){var a=parseInt(ga(x,"data-step")||"0",10)===i;x.classList.toggle("is-active",a);sa(x,"aria-hidden",a?"false":"true");});
  dt.forEach(function(x,b){var a=b===i;x.classList.toggle("is-active",a);if(a)sa(x,"aria-current","step");else x.removeAttribute("aria-current");});
  var c=st[i]||{};
  if(cn)cn.textContent=(i+1)+" / "+n;
  if(lb)lb.textContent=c.title||("Step "+(i+1));
  if(pv)pv.disabled=!lp&&i<=0;
  if(nx)nx.disabled=!lp&&i>=n-1;
  if(pl){pl.textContent=on?"\u23F8 Pause":"\u25B6 Play";sa(pl,"aria-pressed",on?"true":"false");}
  if(lpB)sa(lpB,"aria-pressed",lp?"true":"false");
}
function tick(){
  stop();if(!on||n<=1)return;
  var ms=Math.max(250,Math.round((Number(st[i]&&st[i].duration_ms)||2400)/rtV));
  tm=setTimeout(function(){if(i+1<n){i++;sync();tick();}else if(lp){i=0;sync();tick();}else{on=false;sync();}},ms);
}
function go(t,h){if(h){on=false;stop();}i=(lp&&n>1)?((t%n)+n)%n:Math.max(0,Math.min(n-1,t));sync();if(on)tick();}
function tog(){if(n<=1)return;if(on){on=false;stop();}else{if(i>=n-1)i=0;on=true;tick();}sync();}
function cpFb(t,ok){
  var ta=D.createElement("textarea");ta.value=t;sa(ta,"readonly","");ta.style.cssText="position:fixed;opacity:0";
  D.body.appendChild(ta);ta.select();try{D.execCommand("copy");ok();}catch(_){}D.body.removeChild(ta);
}
function copy(){
  var t=(st[i]&&typeof st[i].code==="string")?st[i].code:"";if(!t||!cp)return;
  var ok=function(){cp.textContent="Copied \u2713";cp.classList.add("is-copied");setTimeout(function(){cp.textContent="Copy Code";cp.classList.remove("is-copied");},1400);};
  if(navigator.clipboard&&navigator.clipboard.writeText)navigator.clipboard.writeText(t).then(ok,function(){cpFb(t,ok);});else cpFb(t,ok);
}
function full(){if(!rt)return;if(D.fullscreenElement){if(D.exitFullscreen)D.exitFullscreen();}else if(rt.requestFullscreen)rt.requestFullscreen();}
function jump(e){
  if(n<=1||!sg)return;
  if(window.getSelection&&String(window.getSelection()).length>0)return;
  var h=e.target&&e.target.closest?e.target.closest(".cc-line-hit"):null;
  if(h){var jt=parseInt(ga(h,"data-jump-step")||"-1",10);if(isFinite(jt)&&jt>=0&&jt<n){go(jt,true);return;}}
  var js=st[i]&&Array.isArray(st[i].lineJumps)?st[i].lineJumps:[];if(!js.length||!Array.isArray(d.vb))return;
  var r=sg.getBoundingClientRect();if(!r.width||!r.height)return;
  var vx=(e.clientX-r.left)*(d.vb[0]/r.width),vy=(e.clientY-r.top)*(d.vb[1]/r.height);
  for(var q=0;q<js.length;q++){
    var j=js[q];
    if(vx>=j[2]&&vx<=j[2]+j[3]&&vy>=j[0]&&vy<=j[0]+j[1]){
      var ts=j[5]||[];if(!ts.length)return;
      var pk=ts[0];for(var m=0;m<ts.length;m++){if(ts[m]>i){pk=ts[m];break;}}
      if(pk!==i)go(pk,true);return;
    }
  }
}
onE(pv,"click",function(){go(i-1,true);});
onE(nx,"click",function(){go(i+1,true);});
onE(pl,"click",tog);
onE(lpB,"click",function(){lp=!lp;sync();});
onE(sp,"change",function(){var v=parseFloat(sp.value);if(isFinite(v)&&v>0){rtV=v;if(on)tick();}});
onE(th,"click",flip);onE(cp,"click",copy);onE(fs,"click",full);onE(sg,"click",jump);
dt.forEach(function(b){onE(b,"click",function(){var t=parseInt(ga(b,"data-goto")||"0",10);if(isFinite(t))go(t,true);});});
D.addEventListener("keydown",function(e){
  var tg=e.target&&e.target.tagName?e.target.tagName.toLowerCase():"";
  if(tg==="input"||tg==="textarea"||tg==="select"||e.metaKey||e.ctrlKey||e.altKey)return;
  var k=e.key;
  if(k==="ArrowLeft"){e.preventDefault();go(i-1,true);}
  else if(k==="ArrowRight"){e.preventDefault();go(i+1,true);}
  else if(k===" "||e.code==="Space"){e.preventDefault();tog();}
  else if(k==="Home"){e.preventDefault();go(0,true);}
  else if(k==="End"){e.preventDefault();go(n-1,true);}
  else if(k==="t"||k==="T"){flip();}
  else if(k==="c"||k==="C"){copy();}
  else if(k==="f"||k==="F"){full();}
  else if(k>="1"&&k<="9"){var p=parseInt(k,10)-1;if(p<n){e.preventDefault();go(p,true);}}
});
sTh();sync();
if(d.autoplay&&n>1){on=true;sync();tick();}
})();"#;

fn build_step_line_jump_overlay(
  step: &crate::animate::StoryboardStep,
  step_idx: usize,
  storyboard: &Storyboard,
  line_to_steps: &BTreeMap<(String, u32), Vec<usize>>,
) -> (Vec<serde_json::Value>, String) {
  let mut jumps = Vec::new();
  let mut hits_svg = String::new();
  if line_to_steps.is_empty() {
    return (jumps, hits_svg);
  }
  let file_key = step.filename.clone().unwrap_or_default();
  let Some(pane) = step.layout.panes.first() else {
    return (jumps, hits_svg);
  };
  let gutter_w = (pane.code_x - pane.rect.x).clamp(24.0, 56.0);
  for row in &pane.rows {
    if let PaneRow::Code(c) = row
      && !c.is_continuation
    {
      let ln = c.display_line_no.unwrap_or((c.source_line_idx + 1) as u32);
      if let Some(targets) = line_to_steps.get(&(file_key.clone(), ln))
        && targets.iter().any(|&t| t != step_idx)
      {
        let next_target = targets
          .iter()
          .copied()
          .find(|&t| t > step_idx)
          .unwrap_or(targets[0]);
        let target_title = storyboard
          .steps
          .get(next_target)
          .and_then(|s| s.title.as_deref())
          .filter(|t| !t.trim().is_empty())
          .map(escape_html)
          .unwrap_or_else(|| format!("Step {}", next_target + 1));
        jumps.push(json!([
          (c.y * 10.0).round() / 10.0,
          (c.height * 10.0).round() / 10.0,
          (pane.rect.x * 10.0).round() / 10.0,
          (pane.rect.w * 10.0).round() / 10.0,
          ln,
          targets
        ]));
        let _ = writeln!(
          hits_svg,
          "    <rect class=\"cc-line-hit\" data-line=\"{ln}\" data-jump-step=\"{next_target}\" x=\"{:.1}\" y=\"{:.1}\" width=\"{gutter_w:.1}\" height=\"{:.1}\" rx=\"3\"><title>Line {ln} &#8594; Step {}: {target_title}</title></rect>",
          pane.rect.x,
          c.y,
          c.height,
          next_target + 1
        );
      }
    }
  }
  (jumps, hits_svg)
}

fn inject_line_hits_svg(svg: &str, hits_svg: &str) -> String {
  if hits_svg.is_empty() {
    return svg.to_owned();
  }
  if let Some(pos) = svg.rfind("</svg>") {
    let mut out = String::with_capacity(svg.len() + hits_svg.len() + 48);
    out.push_str(&svg[..pos]);
    out.push_str("  <g class=\"cc-line-hits\">\n");
    out.push_str(hits_svg);
    out.push_str("  </g>\n");
    out.push_str(&svg[pos..]);
    out
  } else {
    svg.to_owned()
  }
}

fn tone_class(tone: Tone) -> &'static str {
  match tone {
    Tone::Accent => "accent",
    Tone::Info => "info",
    Tone::Warning => "warning",
    Tone::Danger => "danger",
    Tone::Success => "success",
  }
}

/// Scopes SVG `<defs>` and structural group `id`s per slide and theme layer so multiple
/// embedded SVGs inside one HTML document never collide on `url(#canvas-backdrop-grad)`,
/// `url(#card-clip)`, or `url(#card-shadow)`.
fn scope_slide_svg_ids(svg: &str, slide_idx: usize, layer_suffix: &str) -> String {
  const DEFS_IDS: &[&str] = &["canvas-backdrop-grad", "card-clip", "card-shadow"];
  const GROUP_IDS: &[&str] = &[
    "canvas-backdrop",
    "header",
    "caption",
    "watermark",
    "shadow",
    "header-badges",
    "progress-badge",
    "cover-slide",
    "chrome-tabs",
    "visual-panel",
  ];
  let mut out = svg.to_string();
  for id in DEFS_IDS {
    out = out.replace(
      &format!("id=\"{id}\""),
      &format!("id=\"{id}{layer_suffix}-s{slide_idx}\""),
    );
    out = out.replace(
      &format!("url(#{id})"),
      &format!("url(#{id}{layer_suffix}-s{slide_idx})"),
    );
  }
  for id in GROUP_IDS {
    out = out.replace(
      &format!("id=\"{id}\""),
      &format!("id=\"{id}{layer_suffix}-s{slide_idx}\""),
    );
  }
  out
}

fn escape_html(s: &str) -> String {
  let mut out = String::with_capacity(s.len());
  for ch in s.chars() {
    match ch {
      '&' => out.push_str("&amp;"),
      '<' => out.push_str("&lt;"),
      '>' => out.push_str("&gt;"),
      '"' => out.push_str("&quot;"),
      '\'' => out.push_str("&#39;"),
      other => out.push(other),
    }
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ir::Document;

  #[test]
  fn html_player_exports_self_contained_csp_safe_multi_step_courseware() {
    let fixture = include_str!("../../../../fixtures/algorithm-binary-search.codecard.yaml");
    let doc = Document::from_yaml(fixture).expect("parse binary search fixture");
    let mut engine = TextEngine::with_default_fonts();

    let html =
      export_document_html_player(&doc, &mut engine, &HtmlPlayerOptions::default()).expect("html");
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("data-step=\"0\""));
    assert!(html.contains("data-step=\"3\""));
    assert!(html.contains("id=\"canvas-backdrop-grad-s0\""));
    assert!(html.contains("url(#canvas-backdrop-grad-s3)"));
    assert!(html.contains("id=\"canvas-backdrop-grad-alt-s0\""));
    assert!(html.contains("id=\"card-clip-s3\""));
    assert!(html.contains("id=\"cc-play\""));
    assert!(html.contains("id=\"cc-theme\""));
    assert!(html.contains("data-cc-theme=\"dark\""));
    assert!(html.contains("data-layer=\"light\""));
    assert!(html.contains("cc-line-hit"));
    assert!(html.contains("\"lineJumps\""));
    assert!(html.contains("prefers-reduced-motion"));
    assert!(html.contains("id=\"cc-scrubber\""));
    assert!(html.contains("Time O(log n)"));
    assert!(
      PLAYER_JS.len() < 5120,
      "player JS must stay under 5 KB, got {} bytes",
      PLAYER_JS.len()
    );

    // Security & offline invariants: zero CDN, zero eval, zero innerHTML, zero foreignObject, zero backdrop-filter.
    assert!(!html.contains("<foreignObject"));
    assert!(!html.contains("backdrop-filter"));
    assert!(!PLAYER_JS.contains("eval("));
    assert!(!PLAYER_JS.contains("new Function"));
    assert!(!PLAYER_JS.contains("innerHTML"));
    assert!(!html.contains("<script src="));
    assert!(!html.contains("<link rel=\"stylesheet\""));

    // Embed mode omits standalone header and applies compact class.
    let embedded = export_document_html_player(
      &doc,
      &mut engine,
      &HtmlPlayerOptions {
        embed: true,
        initial_step: 2,
        autoplay: false,
      },
    )
    .expect("embed html");
    assert!(embedded.contains("class=\"cc-body cc-embed\""));
    assert!(!embedded.contains("<header class=\"cc-header\">"));
    assert!(embedded.contains("\"initialStep\":2"));
  }

  #[test]
  fn html_player_escapes_script_breakout_in_user_code() {
    let yaml = r#"
version: "0.1"
meta:
  title: "XSS & Script Breakout Guard </script>"
card:
  kind: "single"
  language: "html"
  code: |
    <script>alert("hi")</script>
    <!-- comment -->
"#;
    let doc = Document::from_yaml(yaml).expect("parse");
    let mut engine = TextEngine::with_default_fonts();
    let html =
      export_document_html_player(&doc, &mut engine, &HtmlPlayerOptions::default()).expect("html");
    let json_start = html
      .find("<script type=\"application/json\" id=\"cc-data\">")
      .expect("cc-data tag");
    let after = &html[json_start + "<script type=\"application/json\" id=\"cc-data\">".len()..];
    let json_end = after.find("</script>").expect("closing script");
    let json_slice = &after[..json_end];
    assert!(
      !json_slice.contains("</script>"),
      "raw closing script tag must be escaped inside JSON payload"
    );
    assert!(json_slice.contains("<\\/script>"));
    assert!(html.contains("&lt;/script&gt;"));
  }
}
