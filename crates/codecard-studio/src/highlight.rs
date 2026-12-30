//! Zero-dependency pure-Rust syntax highlighting for Studio's IR editor and
//! Visual code editors (`syntect` `regex-fancy` + `two-face` 199 grammars + ANSI).
//!
//! Renders character-aligned HTML inside a `<pre><code>` layer directly behind a
//! transparent `<textarea>` so caret alignment, horizontal scrolling, and CJK/Latin
//! monospace metrics remain pixel-locked with zero `'unsafe-eval'`.

use std::borrow::Cow;

use codecard_core::IrFormat;
use codecard_core::highlight::{HighlightedLine, highlight_code, split_source_lines};
use codecard_core::ir::ThemePreset;
use codecard_core::theme::ResolvedTheme;

/// Infers the best highlighting format for the live editor buffer.
#[must_use]
pub fn detect_highlight_format(source: &str, fallback: IrFormat) -> IrFormat {
  let trimmed = source.trim_start();
  if trimmed.starts_with('{') || trimmed.starts_with('[') {
    IrFormat::Json
  } else if trimmed.is_empty() {
    fallback
  } else {
    IrFormat::Yaml
  }
}

/// Extracts a 1-based error line number from parse/diagnostic messages.
#[must_use]
pub fn extract_error_line(parse_error: Option<&str>) -> Option<usize> {
  let err = parse_error?;
  codecard_core::ir::extract_location_from_message(err).0
}

/// Renders line-by-line syntax-highlighted HTML for `source` in `format`, marking
/// 1-based `error_line` (`.is-err`) and `focus_line` (`.is-selected`).
#[must_use]
pub fn highlight_ir_html(
  source: &str,
  format: IrFormat,
  error_line: Option<usize>,
  focus_line: Option<usize>,
) -> String {
  let effective = detect_highlight_format(source, format);
  let mut out = String::with_capacity(source.len().saturating_mul(2).max(64));
  let mut lines = source.split('\n').enumerate().peekable();

  while let Some((idx, line)) = lines.next() {
    let line_no = idx + 1;
    let is_last = lines.peek().is_none();
    let cls = if error_line == Some(line_no) {
      "hl-line is-err"
    } else if focus_line == Some(line_no) {
      "hl-line is-selected"
    } else {
      "hl-line"
    };
    out.push_str(r#"<span class=""#);
    out.push_str(cls);
    out.push_str(r#"">"#);
    match effective {
      IrFormat::Json => highlight_json_line(line, &mut out),
      IrFormat::Yaml => highlight_yaml_line(line, &mut out),
    }
    if is_last && line.is_empty() {
      // Prevent `<pre>` from collapsing a trailing empty line after `\n`.
      out.push(' ');
    }
    out.push_str("</span>");
    if !is_last {
      out.push('\n');
    }
  }
  out
}

/// Picks a WCAG-AA theme whose dark/light polarity matches Studio's UI chrome so
/// code editor text stays crisp even when previewing an opposite-polarity card.
#[must_use]
pub fn resolve_editor_theme(card_preset: ThemePreset, dark_chrome: bool) -> ResolvedTheme {
  let effective_preset = if card_preset.is_light() == !dark_chrome {
    card_preset
  } else if dark_chrome {
    ThemePreset::TokyoNight
  } else {
    ThemePreset::GithubLight
  };
  ResolvedTheme::from_preset(effective_preset)
}

/// Computes the logical `(start_line, end_line, line_count)` displayed on the rendered card.
///
/// Mirrors `codecard_core::highlight::split_source_lines` so YAML trailing newlines do not
/// inflate the visible card line count.
#[must_use]
pub fn compute_line_range(source: &str, line_start: u32) -> (u32, u32, usize) {
  let first = line_start.max(1);
  let count = split_source_lines(source).len();
  let last = if count == 0 {
    first
  } else {
    first.saturating_add(count.saturating_sub(1) as u32)
  };
  (first, last, count)
}

fn normalize_newlines(source: &str) -> Cow<'_, str> {
  if !source.contains('\r') {
    Cow::Borrowed(source)
  } else {
    Cow::Owned(source.replace("\r\n", "\n").replace('\r', ""))
  }
}

fn is_in_ranges(idx: usize, ranges: &[(usize, usize)]) -> bool {
  ranges.iter().any(|(s, e)| idx >= *s && idx <= *e)
}

fn push_highlighted_line_spans(hl: &HighlightedLine, out: &mut String) {
  for span in &hl.spans {
    if span.text.is_empty() {
      continue;
    }
    out.push_str(r#"<span style="color:"#);
    out.push_str(&span.color.to_hex());
    if span.style.bold {
      out.push_str(";font-weight:700");
    }
    if span.style.italic {
      out.push_str(";font-style:italic");
    }
    out.push_str(r#"">"#);
    push_escaped(&span.text, out);
    out.push_str("</span>");
  }
}

/// Renders line-by-line syntax-highlighted HTML for arbitrary `language` code using
/// `codecard-core`'s 199 pure-Rust TextMate grammars and ANSI parser.
///
/// Preserves exact 1-to-1 line parity with an interactive `<textarea>` (including trailing
/// blank lines after `\n`) and marks 0-based `focused_lines` with `.is-focused`.
#[must_use]
pub fn highlight_code_html(
  source: &str,
  language: &str,
  card_preset: ThemePreset,
  dark_chrome: bool,
  tab_size: u8,
  focused_lines: &[(usize, usize)],
) -> String {
  let raw = normalize_newlines(source);
  let theme = resolve_editor_theme(card_preset, dark_chrome);
  let highlighted = highlight_code(&raw, language, &theme, tab_size);
  let raw_lines: Vec<&str> = raw.split('\n').collect();
  let total = raw_lines.len().max(1);
  let mut out = String::with_capacity(raw.len().saturating_mul(3).max(64));

  for (idx, raw_line) in raw_lines.iter().enumerate() {
    let is_last = idx + 1 == total;
    let focused = is_in_ranges(idx, focused_lines);
    let cls = if focused {
      "hl-line is-focused"
    } else {
      "hl-line"
    };
    out.push_str(r#"<span class=""#);
    out.push_str(cls);
    out.push_str(r#"">"#);
    if let Some(hl) = highlighted.get(idx)
      && !hl.spans.is_empty()
    {
      push_highlighted_line_spans(hl, &mut out);
    } else if !raw_line.is_empty() {
      push_escaped(raw_line, &mut out);
    } else if is_last {
      // Prevent `<pre>` from collapsing a trailing empty line after `\n`.
      out.push(' ');
    }
    out.push_str("</span>");
    if !is_last {
      out.push('\n');
    }
  }
  out
}

/// Renders a synchronized line-number gutter starting at `line_start` matching
/// [`highlight_code_html`], marking 0-based `focused_lines` with `.is-focused`.
///
/// Each line is a `display: block` span without literal `\n` separators so `<pre>`
/// never inserts blank vertical rows between consecutive line numbers.
#[must_use]
pub fn code_gutter_html(source: &str, line_start: u32, focused_lines: &[(usize, usize)]) -> String {
  let raw = normalize_newlines(source);
  let line_count = raw.split('\n').count().max(1);
  let first = line_start.max(1);
  let mut out = String::with_capacity(line_count * 36);
  for idx in 0..line_count {
    let display_no = first.saturating_add(idx as u32);
    let cls = if is_in_ranges(idx, focused_lines) {
      "hl-gutter-line is-focused"
    } else {
      "hl-gutter-line"
    };
    out.push_str(&format!(r#"<span class="{cls}">{display_no}</span>"#));
  }
  out
}

/// Renders one syntax-highlighted HTML fragment per line for Visual's clickable line picker.
#[must_use]
pub fn highlight_code_line_fragments(
  lines: &[String],
  language: &str,
  card_preset: ThemePreset,
  dark_chrome: bool,
  tab_size: u8,
) -> Vec<String> {
  if lines.is_empty() {
    return Vec::new();
  }
  let joined = lines.join("\n");
  let theme = resolve_editor_theme(card_preset, dark_chrome);
  let highlighted = highlight_code(&joined, language, &theme, tab_size);
  lines
    .iter()
    .enumerate()
    .map(|(idx, line)| {
      if let Some(hl) = highlighted.get(idx)
        && !hl.spans.is_empty()
      {
        let mut out = String::with_capacity(line.len().saturating_mul(3).max(16));
        push_highlighted_line_spans(hl, &mut out);
        out
      } else if line.is_empty() {
        " ".to_owned()
      } else {
        let mut out = String::with_capacity(line.len());
        push_escaped(line, &mut out);
        out
      }
    })
    .collect()
}

/// Renders a synchronized 1-based line-number gutter matching `highlight_ir_html`.
///
/// Uses `display: block` spans without `\n` separators to guarantee exact 1-to-1 row height
/// parity with the syntax-highlighted `<pre>` buffer.
#[must_use]
pub fn gutter_html(source: &str, error_line: Option<usize>, focus_line: Option<usize>) -> String {
  let line_count = source.split('\n').count().max(1);
  let mut out = String::with_capacity(line_count * 32);
  for line_no in 1..=line_count {
    let cls = if error_line == Some(line_no) {
      "hl-gutter-line is-err"
    } else if focus_line == Some(line_no) {
      "hl-gutter-line is-selected"
    } else {
      "hl-gutter-line"
    };
    out.push_str(&format!(r#"<span class="{cls}">{line_no}</span>"#));
  }
  out
}

fn push_escaped(text: &str, out: &mut String) {
  for ch in text.chars() {
    match ch {
      '&' => out.push_str("&amp;"),
      '<' => out.push_str("&lt;"),
      '>' => out.push_str("&gt;"),
      '"' => out.push_str("&quot;"),
      other => out.push(other),
    }
  }
}

fn push_span(class: &str, text: &str, out: &mut String) {
  if text.is_empty() {
    return;
  }
  out.push_str(r#"<span class=""#);
  out.push_str(class);
  out.push_str(r#"">"#);
  push_escaped(text, out);
  out.push_str("</span>");
}

fn highlight_yaml_line(line: &str, out: &mut String) {
  let trimmed = line.trim_start();
  let lead_len = line.len() - trimmed.len();
  push_escaped(&line[..lead_len], out);

  if trimmed.is_empty() {
    return;
  }
  if trimmed.starts_with('#') {
    push_span("hl-comment", trimmed, out);
    return;
  }

  let rest = if let Some(after_dash) = trimmed.strip_prefix("- ") {
    push_span("hl-punct", "- ", out);
    after_dash
  } else if trimmed == "-" {
    push_span("hl-punct", "-", out);
    return;
  } else {
    trimmed
  };

  // Detect mapping `key: value` outside quotes.
  if let Some(colon_idx) = find_yaml_key_colon(rest) {
    let key_part = &rest[..colon_idx];
    let after_colon = &rest[colon_idx + 1..];
    push_span("hl-key", key_part, out);
    push_span("hl-punct", ":", out);
    highlight_yaml_value(after_colon, out);
  } else {
    highlight_yaml_value(rest, out);
  }
}

fn find_yaml_key_colon(s: &str) -> Option<usize> {
  if s.starts_with('{') || s.starts_with('[') || s.starts_with('#') {
    return None;
  }
  let mut in_single = false;
  let mut in_double = false;
  let mut escaped = false;
  let bytes = s.as_bytes();
  for (idx, ch) in s.char_indices() {
    if escaped {
      escaped = false;
      continue;
    }
    if in_double {
      if ch == '\\' {
        escaped = true;
      } else if ch == '"' {
        in_double = false;
      }
      continue;
    }
    if in_single {
      if ch == '\'' {
        in_single = false;
      }
      continue;
    }
    match ch {
      '"' => in_double = true,
      '\'' => in_single = true,
      ':' => {
        let next = bytes.get(idx + 1).copied();
        if next.is_none() || next == Some(b' ') || next == Some(b'\t') {
          return Some(idx);
        }
      }
      _ => {}
    }
  }
  None
}

fn highlight_yaml_value(raw: &str, out: &mut String) {
  let trimmed = raw.trim_start();
  let lead = raw.len() - trimmed.len();
  push_escaped(&raw[..lead], out);
  if trimmed.is_empty() {
    return;
  }

  // Split trailing `# comment` when preceded by whitespace and outside quotes.
  let (val_part, comment_part) = split_yaml_inline_comment(trimmed);
  let val = val_part.trim_end();
  let trailing_ws = &val_part[val.len()..];

  if matches!(val, "|" | ">" | "|-" | ">-" | "|+" | ">+") {
    push_span("hl-punct", val, out);
  } else if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
    || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
  {
    push_span("hl-str", val, out);
  } else if matches!(val, "true" | "false" | "null" | "~") {
    push_span("hl-bool", val, out);
  } else if is_number_literal(val) {
    push_span("hl-num", val, out);
  } else if val.starts_with('{') || val.starts_with('[') {
    highlight_json_line(val, out);
  } else {
    push_escaped(val, out);
  }

  push_escaped(trailing_ws, out);
  if !comment_part.is_empty() {
    push_span("hl-comment", comment_part, out);
  }
}

fn split_yaml_inline_comment(s: &str) -> (&str, &str) {
  let mut in_single = false;
  let mut in_double = false;
  let mut escaped = false;
  let mut prev_ws = false;
  for (idx, ch) in s.char_indices() {
    if escaped {
      escaped = false;
      prev_ws = false;
      continue;
    }
    if in_double {
      if ch == '\\' {
        escaped = true;
      } else if ch == '"' {
        in_double = false;
      }
      prev_ws = false;
      continue;
    }
    if in_single {
      if ch == '\'' {
        in_single = false;
      }
      prev_ws = false;
      continue;
    }
    match ch {
      '"' => {
        in_double = true;
        prev_ws = false;
      }
      '\'' => {
        in_single = true;
        prev_ws = false;
      }
      '#' if prev_ws => return (&s[..idx], &s[idx..]),
      _ => prev_ws = ch.is_whitespace(),
    }
  }
  (s, "")
}

fn highlight_json_line(line: &str, out: &mut String) {
  let chars: Vec<(usize, char)> = line.char_indices().collect();
  let mut i = 0usize;
  while i < chars.len() {
    let (start_byte, ch) = chars[i];
    if ch == '"' {
      let mut j = i + 1;
      let mut escaped = false;
      while j < chars.len() {
        let (_, c) = chars[j];
        if escaped {
          escaped = false;
        } else if c == '\\' {
          escaped = true;
        } else if c == '"' {
          j += 1;
          break;
        }
        j += 1;
      }
      let end_byte = if j < chars.len() {
        chars[j].0
      } else {
        line.len()
      };
      let token = &line[start_byte..end_byte];
      let mut k = j;
      while k < chars.len() && chars[k].1.is_whitespace() {
        k += 1;
      }
      let is_key = k < chars.len() && chars[k].1 == ':';
      push_span(if is_key { "hl-key" } else { "hl-str" }, token, out);
      i = j;
    } else if matches!(ch, '{' | '}' | '[' | ']' | ':' | ',') {
      let end_byte = start_byte + ch.len_utf8();
      push_span("hl-punct", &line[start_byte..end_byte], out);
      i += 1;
    } else if ch.is_ascii_digit() || ch == '-' {
      let mut j = i + 1;
      while j < chars.len()
        && (chars[j].1.is_ascii_digit() || matches!(chars[j].1, '.' | 'e' | 'E' | '+' | '-'))
      {
        j += 1;
      }
      let end_byte = if j < chars.len() {
        chars[j].0
      } else {
        line.len()
      };
      let tok = &line[start_byte..end_byte];
      if is_number_literal(tok) {
        push_span("hl-num", tok, out);
      } else {
        push_escaped(tok, out);
      }
      i = j;
    } else if ch.is_ascii_alphabetic() {
      let mut j = i + 1;
      while j < chars.len() && (chars[j].1.is_ascii_alphanumeric() || chars[j].1 == '_') {
        j += 1;
      }
      let end_byte = if j < chars.len() {
        chars[j].0
      } else {
        line.len()
      };
      let word = &line[start_byte..end_byte];
      if matches!(word, "true" | "false" | "null") {
        push_span("hl-bool", word, out);
      } else {
        push_escaped(word, out);
      }
      i = j;
    } else {
      let end_byte = start_byte + ch.len_utf8();
      push_escaped(&line[start_byte..end_byte], out);
      i += 1;
    }
  }
}

fn is_number_literal(s: &str) -> bool {
  !s.is_empty() && s.parse::<f64>().is_ok()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn highlights_yaml_keys_strings_booleans_and_error_lines() {
    let yaml = "version: \"0.1\"\ncanvas:\n  transparent: true\n  min_font_size: 16 # floor\n";
    let html = highlight_ir_html(yaml, IrFormat::Yaml, Some(3), None);
    assert!(html.contains(r#"<span class="hl-key">version</span>"#));
    assert!(html.contains(r#"<span class="hl-str">&quot;0.1&quot;</span>"#));
    assert!(html.contains(r#"<span class="hl-line is-err">"#));
    assert!(html.contains(r#"<span class="hl-bool">true</span>"#));
    assert!(html.contains(r#"<span class="hl-num">16</span>"#));
    assert!(html.contains(r#"<span class="hl-comment"># floor</span>"#));

    let gutter = gutter_html(yaml, Some(3), None);
    assert!(gutter.contains(r#"<span class="hl-gutter-line is-err">3</span>"#));
  }

  #[test]
  fn highlights_json_keys_and_escapes_html_safely() {
    let json = "{\n  \"title\": \"<script>alert(1)</script>\",\n  \"fps\": 30\n}";
    let html = highlight_ir_html(json, IrFormat::Json, None, Some(2));
    assert!(html.contains(r#"<span class="hl-key">&quot;title&quot;</span>"#));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(!html.contains("<script>"));
    assert!(html.contains(r#"<span class="hl-line is-selected">"#));
    assert!(html.contains(r#"<span class="hl-num">30</span>"#));
  }

  #[test]
  fn highlights_rust_code_with_line_start_gutter_and_trailing_newline_parity() {
    let code = "pub async fn send(x: u64) {\n  // 注释 <tag>\n  Ok(())\n}\n";
    let html = highlight_code_html(code, "rust", ThemePreset::TokyoNight, true, 2, &[(1, 2)]);
    let gutter = code_gutter_html(code, 18, &[(1, 2)]);

    // 4 logical lines + 1 trailing empty line after `\n` = 5 `<textarea>` rows.
    assert_eq!(html.matches(r#"class="hl-line"#).count(), 5);
    assert_eq!(gutter.matches(r#"class="hl-gutter-line"#).count(), 5);
    assert!(
      !gutter.contains('\n'),
      "block gutter spans must not contain literal newlines that double-space rows inside <pre>"
    );
    assert!(gutter.contains(r#"<span class="hl-gutter-line">18</span>"#));
    assert!(gutter.contains(r#"<span class="hl-gutter-line is-focused">19</span>"#));
    assert!(gutter.contains(r#"<span class="hl-gutter-line is-focused">20</span>"#));
    assert!(gutter.contains(r#"<span class="hl-gutter-line">22</span>"#));
    assert!(html.contains("font-weight:700"));
    assert!(html.contains("font-style:italic"));
    assert!(html.contains("&lt;tag&gt;"));
    assert!(!html.contains("<tag>"));

    // Empty and multi-newline edge cases always preserve exact split('\n') line counts.
    for edge in ["", "\n", "\n\n", "fn a() {}", "fn a() {}\n\n"] {
      let expected = edge.split('\n').count().max(1);
      let h = highlight_code_html(edge, "rust", ThemePreset::TokyoNight, true, 2, &[]);
      let g = code_gutter_html(edge, 1, &[]);
      assert_eq!(h.matches(r#"class="hl-line"#).count(), expected);
      assert_eq!(g.matches(r#"class="hl-gutter-line"#).count(), expected);
    }

    assert_eq!(compute_line_range(code, 18), (18, 21, 4));
    assert_eq!(compute_line_range("", 18), (18, 18, 0));
  }

  #[test]
  fn editor_theme_matches_studio_chrome_polarity_for_readability() {
    let dark_on_dark = resolve_editor_theme(ThemePreset::Dracula, true);
    let light_on_dark = resolve_editor_theme(ThemePreset::GithubLight, true);
    let dark_on_light = resolve_editor_theme(ThemePreset::TokyoNight, false);
    let light_on_light = resolve_editor_theme(ThemePreset::CatppuccinLatte, false);

    assert_eq!(dark_on_dark.preset, ThemePreset::Dracula);
    assert_eq!(light_on_dark.preset, ThemePreset::TokyoNight);
    assert_eq!(dark_on_light.preset, ThemePreset::GithubLight);
    assert_eq!(light_on_light.preset, ThemePreset::CatppuccinLatte);
  }
}
