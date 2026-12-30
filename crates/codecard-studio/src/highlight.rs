//! Zero-dependency pure-Rust YAML & JSON syntax highlighter for Studio's IR editor.
//!
//! Renders character-aligned HTML inside a `<pre><code>` layer directly behind a
//! transparent `<textarea>` so caret alignment, horizontal scrolling, and CJK/Latin
//! monospace metrics remain pixel-locked with zero `'unsafe-eval'`.

use codecard_core::IrFormat;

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

/// Renders a synchronized 1-based line-number gutter matching `highlight_ir_html`.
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
    if line_no < line_count {
      out.push('\n');
    }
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
}
