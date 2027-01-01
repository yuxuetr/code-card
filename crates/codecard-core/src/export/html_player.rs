//! Pure-Rust, zero-CDN, single-file offline interactive HTML algorithm player exporter.
//!
//! Pre-renders every step of a [`Document`] into geometry-locked, selectable pure-vector
//! `BrowserClean` SVG slides and pairs them with a `< 5 KB` strictly CSP-safe vanilla JS
//! controller (zero `eval`, zero `innerHTML`, zero external network requests, zero `backdrop-filter`).
//!
//! 100% pure Rust with zero extra dependencies and full `wasm32-unknown-unknown` compatibility.

use std::fmt::Write as _;

use serde_json::json;

use crate::animate::{Storyboard, build_storyboard};
use crate::ir::{Card, Document, Tone};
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

/// Builds a geometry-locked storyboard and exports a standalone offline interactive HTML player.
pub fn export_document_html_player(
  doc: &Document,
  engine: &mut TextEngine,
  options: &HtmlPlayerOptions,
) -> Result<String, RenderError> {
  let storyboard = build_storyboard(doc, engine, TextRenderMode::BrowserClean)?;
  export_storyboard_html_player(doc, &storyboard, options)
}

/// Exports a pre-built [`Storyboard`] as a standalone offline interactive HTML player.
pub fn export_storyboard_html_player(
  doc: &Document,
  storyboard: &Storyboard,
  options: &HtmlPlayerOptions,
) -> Result<String, RenderError> {
  let theme = ResolvedTheme::resolve(&doc.theme).map_err(crate::layout::LayoutError::from)?;
  let step_count = storyboard.steps.len().max(1);
  let initial_step = options.initial_step.min(step_count.saturating_sub(1));

  // Derive player chrome colors directly from the resolved card theme so dark cards get
  // dark slate controls and light/print cards get crisp light controls automatically.
  let is_dark = !theme.is_light;
  let page_bg = if is_dark { "#0b0e14" } else { "#f3f5f9" };
  let surface_bg = theme.chrome_bg.to_hex();
  let control_bg = theme.card_bg.to_hex();
  let border_hex = theme.border.to_hex();
  let fg_hex = theme.title_fg.to_hex();
  let muted_hex = theme.subtitle_fg.to_hex();
  let accent_hex = theme.tone(Tone::Accent).stroke.to_hex();
  let success_hex = theme.tone(Tone::Success).stroke.to_hex();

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

  let mut slides_html = String::with_capacity(step_count * 12_000);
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
    let svg = scope_slide_svg_ids(&raw_svg, idx);
    let active_cls = if idx == initial_step {
      " is-active"
    } else {
      ""
    };
    let hidden_attr = if idx == initial_step { "" } else { " hidden" };
    let _ = writeln!(
      slides_html,
      "        <div class=\"cc-slide{active_cls}\" data-step=\"{idx}\"{hidden_attr}>\n{svg}\n        </div>"
    );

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
    }));
  }

  let payload_json = serde_json::to_string(&json!({
    "slug": doc.meta.slug,
    "title": doc.meta.title,
    "subtitle": doc.meta.subtitle,
    "stepCount": step_count,
    "initialStep": initial_step,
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
          <button type="button" class="cc-btn" id="cc-copy" title="Copy current step source code (C)">Copy Code</button>
          <button type="button" class="cc-btn" id="cc-fs" title="Toggle fullscreen (F)">Fullscreen</button>
        </div>
      </div>
      <div class="cc-scrubber" id="cc-scrubber" role="tablist" aria-label="Walkthrough steps">{dots_html}</div>"#,
      initial_step + 1,
      step_count
    )
  } else {
    r#"      <div class="cc-bar-row">
        <div class="cc-status">
          <span class="cc-step-label" id="cc-step-label">Static CodeCard</span>
        </div>
        <div class="cc-group">
          <button type="button" class="cc-btn" id="cc-copy" title="Copy source code (C)">Copy Code</button>
          <button type="button" class="cc-btn" id="cc-fs" title="Toggle fullscreen (F)">Fullscreen</button>
        </div>
      </div>"#
      .to_string()
  };

  let aspect_w = storyboard.canvas_width.max(1.0);
  let aspect_h = storyboard.canvas_height.max(1.0);

  let html = format!(
    r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="generator" content="CodeCard">
  <link rel="icon" href="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'%3E%3Crect width='16' height='16' rx='4' fill='%231a1b26'/%3E%3Cpath d='M5 4l6 4-6 4z' fill='%237aa2f7'/%3E%3C/svg%3E">
  <title>{escaped_title}</title>
  <style>
    :root {{
      --cc-page-bg: {page_bg};
      --cc-surface: {surface_bg};
      --cc-control: {control_bg};
      --cc-border: {border_hex};
      --cc-fg: {fg_hex};
      --cc-muted: {muted_hex};
      --cc-accent: {accent_hex};
      --cc-success: {success_hex};
      color-scheme: {color_scheme};
    }}
    * {{ box-sizing: border-box; }}
    html, body {{
      margin: 0;
      padding: 0;
      background: var(--cc-page-bg);
      color: var(--cc-fg);
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "Inter", "PingFang SC", "Noto Sans CJK SC", sans-serif;
      -webkit-font-smoothing: antialiased;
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
    .cc-slide {{
      width: 100%;
      height: 100%;
      display: flex;
      align-items: center;
      justify-content: center;
    }}
    .cc-slide[hidden] {{
      display: none;
    }}
    .cc-slide > svg {{
      display: block;
      width: 100%;
      height: 100%;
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
{slides_html}      </div>
    </section>
    <nav class="cc-controls" aria-label="CodeCard playback controls">
{transport_html}
    </nav>
    <p class="cc-kbd-hint">Shortcuts: &larr;/&rarr; Step &middot; Space Play/Pause &middot; 1-9 Jump &middot; Home/End &middot; C Copy &middot; F Fullscreen</p>
  </main>
  <script type="application/json" id="cc-data">{safe_json}</script>
  <script>{PLAYER_JS}</script>
</body>
</html>
"#,
    color_scheme = if is_dark { "dark" } else { "light" },
  );

  Ok(html)
}

/// Strictly CSP-safe, zero-dependency, `< 5 KB` vanilla JS interactive controller.
/// Uses zero `eval`, zero `Function`, zero `innerHTML`, and zero external network requests.
const PLAYER_JS: &str = r#"(function(){
"use strict";
var el=function(id){return document.getElementById(id);};
var de=el("cc-data"),d;
if(!de)return;
try{d=JSON.parse(de.textContent||"{}");}catch(_){return;}
var st=Array.isArray(d.steps)?d.steps:[],n=st.length;
if(!n)return;
var sl=[].slice.call(document.querySelectorAll(".cc-slide"));
var dt=[].slice.call(document.querySelectorAll(".cc-dot"));
var prev=el("cc-prev"),next=el("cc-next"),play=el("cc-play"),loop=el("cc-loop"),
    spd=el("cc-speed"),cnt=el("cc-counter"),lbl=el("cc-step-label"),
    cp=el("cc-copy"),fs=el("cc-fs"),root=el("cc-player");
var i=Math.max(0,Math.min(n-1,Number(d.initialStep)||0)),on=false,lp=false,rate=1,tm=null;
function stopT(){if(tm!==null){clearTimeout(tm);tm=null;}}
function sync(){
  for(var a=0;a<sl.length;a++){var act=a===i;sl[a].hidden=!act;sl[a].classList.toggle("is-active",act);}
  for(var b=0;b<dt.length;b++){
    var da=b===i;dt[b].classList.toggle("is-active",da);
    if(da)dt[b].setAttribute("aria-current","step");else dt[b].removeAttribute("aria-current");
  }
  var c=st[i]||{};
  if(cnt)cnt.textContent=(i+1)+" / "+n;
  if(lbl)lbl.textContent=c.title||("Step "+(i+1));
  if(prev)prev.disabled=!lp&&i<=0;
  if(next)next.disabled=!lp&&i>=n-1;
  if(play){play.textContent=on?"\u23F8 Pause":"\u25B6 Play";play.setAttribute("aria-pressed",on?"true":"false");}
  if(loop)loop.setAttribute("aria-pressed",lp?"true":"false");
}
function tick(){
  stopT();if(!on||n<=1)return;
  var ms=Math.max(250,Math.round((Number(st[i]&&st[i].duration_ms)||2400)/rate));
  tm=setTimeout(function(){
    if(i+1<n){i++;sync();tick();}
    else if(lp){i=0;sync();tick();}
    else{on=false;sync();}
  },ms);
}
function go(t,halt){
  if(halt){on=false;stopT();}
  i=(lp&&n>1)?((t%n)+n)%n:Math.max(0,Math.min(n-1,t));
  sync();if(on)tick();
}
function toggle(){
  if(n<=1)return;
  if(on){on=false;stopT();}else{if(i>=n-1)i=0;on=true;tick();}
  sync();
}
function cpFallback(txt,ok){
  var ta=document.createElement("textarea");ta.value=txt;ta.setAttribute("readonly","");
  ta.style.cssText="position:fixed;opacity:0";document.body.appendChild(ta);ta.select();
  try{document.execCommand("copy");ok();}catch(_){}
  document.body.removeChild(ta);
}
function copyCode(){
  var txt=(st[i]&&typeof st[i].code==="string")?st[i].code:"";
  if(!txt||!cp)return;
  var ok=function(){
    cp.textContent="Copied \u2713";cp.classList.add("is-copied");
    setTimeout(function(){cp.textContent="Copy Code";cp.classList.remove("is-copied");},1400);
  };
  if(navigator.clipboard&&navigator.clipboard.writeText)
    navigator.clipboard.writeText(txt).then(ok,function(){cpFallback(txt,ok);});
  else cpFallback(txt,ok);
}
function full(){
  if(!root)return;
  if(document.fullscreenElement){if(document.exitFullscreen)document.exitFullscreen();}
  else if(root.requestFullscreen)root.requestFullscreen();
}
if(prev)prev.addEventListener("click",function(){go(i-1,true);});
if(next)next.addEventListener("click",function(){go(i+1,true);});
if(play)play.addEventListener("click",toggle);
if(loop)loop.addEventListener("click",function(){lp=!lp;sync();});
if(spd)spd.addEventListener("change",function(){var v=parseFloat(spd.value);if(isFinite(v)&&v>0){rate=v;if(on)tick();}});
if(cp)cp.addEventListener("click",copyCode);
if(fs)fs.addEventListener("click",full);
dt.forEach(function(btn){btn.addEventListener("click",function(){var t=parseInt(btn.getAttribute("data-goto")||"0",10);if(isFinite(t))go(t,true);});});
document.addEventListener("keydown",function(e){
  var tg=e.target&&e.target.tagName?e.target.tagName.toLowerCase():"";
  if(tg==="input"||tg==="textarea"||tg==="select"||e.metaKey||e.ctrlKey||e.altKey)return;
  if(e.key==="ArrowLeft"){e.preventDefault();go(i-1,true);}
  else if(e.key==="ArrowRight"){e.preventDefault();go(i+1,true);}
  else if(e.key===" "||e.code==="Space"){e.preventDefault();toggle();}
  else if(e.key==="Home"){e.preventDefault();go(0,true);}
  else if(e.key==="End"){e.preventDefault();go(n-1,true);}
  else if(e.key==="c"||e.key==="C"){copyCode();}
  else if(e.key==="f"||e.key==="F"){full();}
  else if(e.key>="1"&&e.key<="9"){var k=parseInt(e.key,10)-1;if(k<n){e.preventDefault();go(k,true);}}
});
sync();
if(d.autoplay&&n>1){on=true;sync();tick();}
})();"#;

fn tone_class(tone: Tone) -> &'static str {
  match tone {
    Tone::Accent => "accent",
    Tone::Info => "info",
    Tone::Warning => "warning",
    Tone::Danger => "danger",
    Tone::Success => "success",
  }
}

/// Scopes SVG `<defs>` and structural group `id`s per slide so multiple embedded SVGs inside
/// one HTML document never collide on `url(#canvas-backdrop-grad)`, `url(#card-clip)`, or
/// `url(#card-shadow)` when inactive slides are `hidden`.
fn scope_slide_svg_ids(svg: &str, slide_idx: usize) -> String {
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
      &format!("id=\"{id}-s{slide_idx}\""),
    );
    out = out.replace(&format!("url(#{id})"), &format!("url(#{id}-s{slide_idx})"));
  }
  for id in GROUP_IDS {
    out = out.replace(
      &format!("id=\"{id}\""),
      &format!("id=\"{id}-s{slide_idx}\""),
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
    assert!(html.contains("id=\"card-clip-s3\""));
    assert!(html.contains("id=\"cc-play\""));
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
