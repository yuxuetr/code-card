//! Pure-Rust syntax highlighting (`syntect` `regex-fancy` + `two-face` 199 grammars)
//! and ANSI SGR terminal escape-sequence parser.

use syntect::parsing::{ParseState, ScopeStack};

use crate::ir::syntax::damerau_levenshtein;
use crate::theme::{Color, ResolvedTheme, SyntaxPalette};

/// Inline text weight and decoration flags for a styled span.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct FontStyle {
  pub bold: bool,
  pub italic: bool,
  pub underline: bool,
}

/// One contiguously styled text run within a highlighted source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledSpan {
  pub text: String,
  pub color: Color,
  pub bg: Option<Color>,
  pub style: FontStyle,
  /// Byte offset in the expanded line where this span begins.
  pub byte_start: usize,
  /// Byte offset in the expanded line where this span ends.
  pub byte_end: usize,
}

/// One highlighted source line with tab-expanded plain text and styled spans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightedLine {
  pub text: String,
  pub spans: Vec<StyledSpan>,
}

const PLAIN_ALIASES: &[&str] = &["text", "txt", "plain", "plaintext"];
const ANSI_ALIASES: &[&str] = &["ansi", "console", "terminal", "term"];

/// Returns `true` if `language` is supported by built-in aliases (`ansi`/`text`) or
/// the bundled `two-face` grammar set.
#[must_use]
pub fn is_supported_language(language: &str) -> bool {
  let key = language.trim().to_ascii_lowercase();
  if key.is_empty() {
    return false;
  }
  if PLAIN_ALIASES.contains(&key.as_str()) || ANSI_ALIASES.contains(&key.as_str()) {
    return true;
  }
  resolve_language_syntax(&key).is_some()
}

/// Resolves a language name or common alias to its `syntect` [`SyntaxReference`].
#[must_use]
pub fn resolve_language_syntax(
  language: &str,
) -> Option<&'static syntect::parsing::SyntaxReference> {
  let key = language.trim().to_ascii_lowercase();
  let canonical = match key.as_str() {
    "js" | "javascript" | "mjs" | "cjs" => "js",
    "jsx" => "jsx",
    "yml" | "yaml" => "yaml",
    "md" | "markdown" => "md",
    "c++" | "cpp" | "cxx" | "cc" | "hpp" => "cpp",
    "kt" | "kts" | "kotlin" => "kt",
    "rb" | "ruby" => "rb",
    "proto" | "protobuf" => "proto",
    "gql" | "graphql" => "graphql",
    "tf" | "terraform" | "hcl" => "tf",
    _ => key.as_str(),
  };
  if canonical == "jsx" {
    return crate::resolve_syntax("jsx").or_else(|| crate::resolve_syntax("tsx"));
  }
  crate::resolve_syntax(canonical)
}

/// Suggests the closest valid language token for an unsupported language name.
#[must_use]
pub fn suggest_language(language: &str) -> Option<String> {
  let lowered = language.trim().to_ascii_lowercase();
  if lowered.is_empty() {
    return None;
  }

  let mut candidates: Vec<String> = vec![
    "rust",
    "ts",
    "tsx",
    "javascript",
    "python",
    "go",
    "sql",
    "bash",
    "diff",
    "json",
    "yaml",
    "toml",
    "markdown",
    "html",
    "css",
    "c",
    "cpp",
    "java",
    "kotlin",
    "swift",
    "dockerfile",
    "ansi",
    "text",
  ]
  .into_iter()
  .map(String::from)
  .collect();

  for syn in crate::syntax_set().syntaxes() {
    candidates.push(syn.name.to_ascii_lowercase());
    for ext in &syn.file_extensions {
      candidates.push(ext.to_ascii_lowercase());
    }
  }

  let mut best: Option<(String, usize, bool)> = None;
  let common_count = 23usize;
  for (idx, cand) in candidates.into_iter().enumerate() {
    let is_common = idx < common_count;
    let dist = damerau_levenshtein(&lowered, &cand);
    let max_dist = if lowered.len().max(cand.len()) <= 4 {
      2
    } else {
      3
    };
    if dist <= max_dist && dist * 2 <= cand.len() + 2 {
      let replace = match &best {
        None => true,
        Some((prev, prev_dist, prev_common)) => {
          let len_diff = cand.len().abs_diff(lowered.len());
          let prev_len_diff = prev.len().abs_diff(lowered.len());
          dist < *prev_dist
            || (dist == *prev_dist
              && (len_diff < prev_len_diff
                || (len_diff == prev_len_diff
                  && ((is_common && !*prev_common)
                    || (is_common == *prev_common && cand.len() < prev.len())))))
        }
      };
      if replace {
        best = Some((cand, dist, is_common));
      }
    }
  }
  best.map(|(cand, _, _)| cand)
}

/// Expands `\t` characters to spaces aligned on `tab_size`-column stops.
#[must_use]
pub fn expand_tabs(line: &str, tab_size: u8) -> String {
  let tab = usize::from(tab_size.clamp(1, 8));
  if !line.contains('\t') {
    return line.to_string();
  }
  let mut out = String::with_capacity(line.len() + 8);
  let mut col = 0usize;
  for ch in line.chars() {
    if ch == '\t' {
      let spaces = tab - (col % tab);
      for _ in 0..spaces {
        out.push(' ');
      }
      col += spaces;
    } else {
      out.push(ch);
      col += 1;
    }
  }
  out
}

/// Splits source text into logical lines, stripping a single trailing `\n` from YAML block scalars.
#[must_use]
pub fn split_source_lines(code: &str) -> Vec<&str> {
  let trimmed = code.strip_suffix('\n').unwrap_or(code);
  let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
  if trimmed.is_empty() {
    return Vec::new();
  }
  trimmed
    .split('\n')
    .map(|line| line.strip_suffix('\r').unwrap_or(line))
    .collect()
}

/// Highlights `code` in `language` using the resolved theme's semantic palette.
///
/// Supports `ansi` / `terminal` SGR sequences, `text` plain lines, and all 199
/// `two-face` pure-Rust TextMate grammars.
#[must_use]
pub fn highlight_code(
  code: &str,
  language: &str,
  theme: &ResolvedTheme,
  tab_size: u8,
) -> Vec<HighlightedLine> {
  let key = language.trim().to_ascii_lowercase();
  if ANSI_ALIASES.contains(&key.as_str()) {
    return highlight_ansi(code, theme, tab_size);
  }
  if PLAIN_ALIASES.contains(&key.as_str()) {
    return highlight_plain(code, theme.syntax.plain, tab_size);
  }

  let Some(syntax) = resolve_language_syntax(&key) else {
    return highlight_plain(code, theme.syntax.plain, tab_size);
  };

  let ss = crate::syntax_set();
  let mut state = ParseState::new(syntax);
  let mut stack = ScopeStack::new();
  let raw_lines = split_source_lines(code);
  let mut out = Vec::with_capacity(raw_lines.len());

  for raw_line in raw_lines {
    let expanded = expand_tabs(raw_line, tab_size);
    let mut with_nl = String::with_capacity(expanded.len() + 1);
    with_nl.push_str(&expanded);
    with_nl.push('\n');

    let ops = match state.parse_line(&with_nl, ss) {
      Ok(ops) => ops,
      Err(_) => {
        out.push(single_plain_line(expanded, theme.syntax.plain));
        continue;
      }
    };

    let mut spans: Vec<StyledSpan> = Vec::new();
    let mut byte_cursor = 0usize;
    let mut prev_pos = 0usize;
    for (op_pos, op) in ops {
      let end = op_pos.min(with_nl.len());
      if end > prev_pos {
        let segment = &with_nl[prev_pos..end];
        let clean = segment.strip_suffix('\n').unwrap_or(segment);
        if !clean.is_empty() {
          let (color, style) = map_scope_to_style(&stack, &theme.syntax);
          push_highlight_span(&mut spans, clean, color, style, &mut byte_cursor);
        }
      }
      let _ = stack.apply(&op);
      prev_pos = end;
    }
    if prev_pos < with_nl.len() {
      let segment = &with_nl[prev_pos..];
      let clean = segment.strip_suffix('\n').unwrap_or(segment);
      if !clean.is_empty() {
        let (color, style) = map_scope_to_style(&stack, &theme.syntax);
        push_highlight_span(&mut spans, clean, color, style, &mut byte_cursor);
      }
    }

    if spans.is_empty() && !expanded.is_empty() {
      out.push(single_plain_line(expanded, theme.syntax.plain));
    } else {
      out.push(HighlightedLine {
        text: expanded,
        spans,
      });
    }
  }

  out
}

fn push_highlight_span(
  spans: &mut Vec<StyledSpan>,
  clean: &str,
  color: Color,
  style: FontStyle,
  byte_cursor: &mut usize,
) {
  let byte_start = *byte_cursor;
  let byte_end = byte_start + clean.len();
  *byte_cursor = byte_end;
  if let Some(last) = spans.last_mut()
    && last.color == color
    && last.bg.is_none()
    && last.style == style
    && last.byte_end == byte_start
  {
    last.text.push_str(clean);
    last.byte_end = byte_end;
  } else {
    spans.push(StyledSpan {
      text: clean.to_string(),
      color,
      bg: None,
      style,
      byte_start,
      byte_end,
    });
  }
}

/// Parses ANSI SGR escape sequences (`\x1b[...m`) into styled lines for terminal docks
/// and `language: "ansi"` cards.
#[must_use]
pub fn highlight_ansi(text: &str, theme: &ResolvedTheme, tab_size: u8) -> Vec<HighlightedLine> {
  let raw_lines = split_source_lines(text);
  let mut fg = theme.text_fg;
  let mut bg: Option<Color> = None;
  let mut style = FontStyle::default();
  let mut out = Vec::with_capacity(raw_lines.len());

  for raw_line in raw_lines {
    let expanded = expand_tabs(raw_line, tab_size);
    let mut plain = String::with_capacity(expanded.len());
    let mut spans: Vec<StyledSpan> = Vec::new();
    let bytes = expanded.as_bytes();
    let mut idx = 0usize;
    let mut chunk_start = 0usize;

    while idx < bytes.len() {
      if bytes[idx] == 0x1b && idx + 1 < bytes.len() && bytes[idx + 1] == b'[' {
        if idx > chunk_start {
          push_ansi_span(
            &mut spans,
            &mut plain,
            &expanded[chunk_start..idx],
            fg,
            bg,
            style,
          );
        }
        // Scan until final CSI byte in 0x40..=0x7E.
        let mut end = idx + 2;
        while end < bytes.len() && !(0x40..=0x7e).contains(&bytes[end]) {
          end += 1;
        }
        if end < bytes.len() {
          if bytes[end] == b'm' {
            let params_str = &expanded[idx + 2..end];
            apply_sgr_params(params_str, theme, &mut fg, &mut bg, &mut style);
          }
          idx = end + 1;
        } else {
          // Truncated escape sequence at end of line: drop safely.
          idx = bytes.len();
        }
        chunk_start = idx;
      } else {
        idx += 1;
      }
    }

    if chunk_start < bytes.len() {
      push_ansi_span(
        &mut spans,
        &mut plain,
        &expanded[chunk_start..],
        fg,
        bg,
        style,
      );
    }

    out.push(HighlightedLine { text: plain, spans });
  }

  out
}

fn push_ansi_span(
  spans: &mut Vec<StyledSpan>,
  plain: &mut String,
  segment: &str,
  color: Color,
  bg: Option<Color>,
  style: FontStyle,
) {
  if segment.is_empty() {
    return;
  }
  let byte_start = plain.len();
  plain.push_str(segment);
  let byte_end = plain.len();

  if let Some(last) = spans.last_mut()
    && last.color == color
    && last.bg == bg
    && last.style == style
    && last.byte_end == byte_start
  {
    last.text.push_str(segment);
    last.byte_end = byte_end;
  } else {
    spans.push(StyledSpan {
      text: segment.to_string(),
      color,
      bg,
      style,
      byte_start,
      byte_end,
    });
  }
}

fn apply_sgr_params(
  params_str: &str,
  theme: &ResolvedTheme,
  fg: &mut Color,
  bg: &mut Option<Color>,
  style: &mut FontStyle,
) {
  if params_str.is_empty() {
    *fg = theme.text_fg;
    *bg = None;
    *style = FontStyle::default();
    return;
  }

  let nums: Vec<u16> = params_str
    .split(';')
    .map(|p| p.parse::<u16>().unwrap_or(0))
    .collect();

  let mut i = 0usize;
  while i < nums.len() {
    match nums[i] {
      0 => {
        *fg = theme.text_fg;
        *bg = None;
        *style = FontStyle::default();
      }
      1 => style.bold = true,
      3 => style.italic = true,
      4 => style.underline = true,
      22 => style.bold = false,
      23 => style.italic = false,
      24 => style.underline = false,
      30..=37 => *fg = theme.ansi[usize::from(nums[i] - 30)],
      39 => *fg = theme.text_fg,
      40..=47 => *bg = Some(theme.ansi[usize::from(nums[i] - 40)]),
      49 => *bg = None,
      90..=97 => *fg = theme.ansi[usize::from(nums[i] - 90 + 8)],
      100..=107 => *bg = Some(theme.ansi[usize::from(nums[i] - 100 + 8)]),
      38 | 48 => {
        let is_fg = nums[i] == 38;
        if i + 2 < nums.len() && nums[i + 1] == 5 {
          let color = ansi_256_color(nums[i + 2].min(255) as u8, &theme.ansi);
          if is_fg {
            *fg = color;
          } else {
            *bg = Some(color);
          }
          i += 2;
        } else if i + 4 < nums.len() && nums[i + 1] == 2 {
          let color = Color::rgb(
            nums[i + 2].min(255) as u8,
            nums[i + 3].min(255) as u8,
            nums[i + 4].min(255) as u8,
          );
          if is_fg {
            *fg = color;
          } else {
            *bg = Some(color);
          }
          i += 4;
        }
      }
      _ => {}
    }
    i += 1;
  }
}

fn ansi_256_color(code: u8, base16: &[Color; 16]) -> Color {
  if code < 16 {
    return base16[usize::from(code)];
  }
  if code >= 232 {
    let gray = 8u8.saturating_add((code - 232).saturating_mul(10));
    return Color::rgb(gray, gray, gray);
  }
  let idx = code - 16;
  let r = idx / 36;
  let g = (idx % 36) / 6;
  let b = idx % 6;
  let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
  Color::rgb(level(r), level(g), level(b))
}

fn highlight_plain(code: &str, color: Color, tab_size: u8) -> Vec<HighlightedLine> {
  split_source_lines(code)
    .into_iter()
    .map(|line| single_plain_line(expand_tabs(line, tab_size), color))
    .collect()
}

fn single_plain_line(text: String, color: Color) -> HighlightedLine {
  let len = text.len();
  let spans = if len == 0 {
    Vec::new()
  } else {
    vec![StyledSpan {
      text: text.clone(),
      color,
      bg: None,
      style: FontStyle::default(),
      byte_start: 0,
      byte_end: len,
    }]
  };
  HighlightedLine { text, spans }
}

/// Maps the active TextMate [`ScopeStack`] to a semantic [`SyntaxPalette`] color and style.
fn map_scope_to_style(stack: &ScopeStack, palette: &SyntaxPalette) -> (Color, FontStyle) {
  let mut color = palette.plain;
  let mut style = FontStyle::default();

  // Walk from outermost to innermost so more specific scopes take precedence.
  for scope in stack.as_slice() {
    let s = scope.build_string();
    if s.starts_with("comment") {
      color = palette.comment;
      style.italic = true;
      style.bold = false;
    } else if s.starts_with("string") {
      color = palette.string;
    } else if s.starts_with("constant.numeric") {
      color = palette.number;
    } else if s.starts_with("constant.language") || s.starts_with("constant.character") {
      color = palette.constant;
    } else if s.starts_with("keyword.operator") {
      color = palette.operator;
      style.bold = false;
    } else if s.starts_with("keyword") || s.starts_with("storage.modifier") {
      color = palette.keyword;
      style.bold = true;
    } else if s.starts_with("storage.type") {
      if s.contains("function") || s.contains("struct") || s.contains("enum") || s.contains("trait")
      {
        color = palette.keyword;
        style.bold = true;
      } else {
        color = palette.type_name;
      }
    } else if s.starts_with("entity.name.function")
      || s.starts_with("support.function")
      || s.starts_with("meta.function-call")
    {
      color = palette.function;
      style.bold = false;
    } else if s.starts_with("support.macro") || s.starts_with("entity.name.macro") {
      color = palette.macro_name;
    } else if s.starts_with("entity.name.type")
      || s.starts_with("entity.name.struct")
      || s.starts_with("entity.name.enum")
      || s.starts_with("entity.name.trait")
      || s.starts_with("entity.name.class")
      || s.starts_with("support.type")
      || s.starts_with("support.class")
    {
      color = palette.type_name;
      style.bold = false;
    } else if s.starts_with("entity.other.attribute-name")
      || s.starts_with("meta.annotation")
      || s.starts_with("meta.attribute")
    {
      color = palette.attribute;
    } else if s.starts_with("entity.name.tag") {
      color = palette.tag;
    } else if s.starts_with("variable.parameter") || s.starts_with("variable.language") {
      color = palette.variable;
    } else if s.starts_with("punctuation") {
      // Do not override string/comment styling with inner punctuation scopes.
      if color == palette.plain {
        color = palette.punctuation;
      }
    }
  }

  (color, style)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ir::ThemePreset;

  #[test]
  fn supports_core_languages_and_suggests_typos() {
    for lang in [
      "rust", "ts", "tsx", "python", "go", "sql", "bash", "diff", "ansi", "text", "yaml", "json",
    ] {
      assert!(is_supported_language(lang), "expected '{lang}' supported");
    }
    assert!(!is_supported_language("rsut"));
    assert_eq!(suggest_language("rsut").as_deref(), Some("rust"));
    assert_eq!(suggest_language("pyhton").as_deref(), Some("python"));
  }

  #[test]
  fn highlights_rust_with_semantic_palette_and_italic_comments() {
    let theme = ResolvedTheme::from_preset(ThemePreset::TokyoNight);
    let code = "pub async fn send(v: u64) -> Result<()> {\n  // 锁在此处释放\n  Ok(())\n}";
    let lines = highlight_code(code, "rust", &theme, 2);
    assert_eq!(lines.len(), 4);

    let pub_span = lines[0]
      .spans
      .iter()
      .find(|s| s.text.contains("pub"))
      .expect("pub token");
    assert_eq!(pub_span.color, theme.syntax.keyword);
    assert!(pub_span.style.bold);

    let comment_span = lines[1]
      .spans
      .iter()
      .find(|s| s.text.contains("锁在此处释放"))
      .expect("comment token");
    assert_eq!(comment_span.color, theme.syntax.comment);
    assert!(comment_span.style.italic);
  }

  #[test]
  fn parses_ansi_sgr_colors_truecolor_and_strips_escapes() {
    let theme = ResolvedTheme::from_preset(ThemePreset::TokyoNight);
    let input = "\x1b[1;32m✓\x1b[0m \x1b[38;2;255;128;64mpassed\x1b[0m in 0.42s";
    let lines = highlight_code(input, "ansi", &theme, 2);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, "✓ passed in 0.42s");
    assert_eq!(lines[0].spans[0].text, "✓");
    assert_eq!(lines[0].spans[0].color, theme.ansi[2]);
    assert!(lines[0].spans[0].style.bold);

    let orange = lines[0]
      .spans
      .iter()
      .find(|s| s.text == "passed")
      .expect("truecolor span");
    assert_eq!(orange.color, Color::rgb(255, 128, 64));
  }

  #[test]
  fn expands_tabs_deterministically() {
    assert_eq!(expand_tabs("\tlet x = 1;", 2), "  let x = 1;");
    assert_eq!(expand_tabs("a\tb", 4), "a   b");
  }
}
