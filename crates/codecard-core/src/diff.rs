//! Pure-Rust deterministic line-level LCS diff, intraline word-level diff, and
//! Unified Diff patch parser.

use crate::highlight::{expand_tabs, split_source_lines};

/// Classification of one rendered row inside a diff view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffLineKind {
  Context,
  Added,
  Removed,
  Modified,
}

/// Byte range `[start..end]` within a line string.
pub type ByteRange = (usize, usize);

/// One logical row produced by [`compute_diff`] or [`parse_unified_patch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRow {
  pub kind: DiffLineKind,
  pub old_line: Option<u32>,
  pub new_line: Option<u32>,
  pub text: String,
  /// Byte ranges `[start..end]` within `text` that changed intraline (`word-inline` mode).
  pub word_highlights: Vec<ByteRange>,
}

/// Computes an optimal line-level diff between `before` and `after`, optionally
/// annotating paired removed/added hunks with intraline word-level highlight ranges.
#[must_use]
pub fn compute_diff(
  before: &str,
  after: &str,
  line_start: u32,
  tab_size: u8,
  word_inline: bool,
) -> Vec<DiffRow> {
  let old_lines: Vec<String> = split_source_lines(before)
    .into_iter()
    .map(|l| expand_tabs(l, tab_size))
    .collect();
  let new_lines: Vec<String> = split_source_lines(after)
    .into_iter()
    .map(|l| expand_tabs(l, tab_size))
    .collect();

  let m = old_lines.len();
  let n = new_lines.len();

  // Exact bottom-up LCS DP table (fast & optimal for code-card sized snippets).
  let mut dp = vec![vec![0usize; n + 1]; m + 1];
  for i in (0..m).rev() {
    for j in (0..n).rev() {
      dp[i][j] = if old_lines[i] == new_lines[j] {
        dp[i + 1][j + 1] + 1
      } else {
        dp[i + 1][j].max(dp[i][j + 1])
      };
    }
  }

  let base = line_start.max(1);
  let mut rows = Vec::with_capacity(m + n);
  let mut i = 0usize;
  let mut j = 0usize;
  while i < m || j < n {
    if i < m && j < n && old_lines[i] == new_lines[j] {
      rows.push(DiffRow {
        kind: DiffLineKind::Context,
        old_line: Some(base + i as u32),
        new_line: Some(base + j as u32),
        text: new_lines[j].clone(),
        word_highlights: Vec::new(),
      });
      i += 1;
      j += 1;
    } else if i < m && (j == n || dp[i + 1][j] >= dp[i][j + 1]) {
      rows.push(DiffRow {
        kind: DiffLineKind::Removed,
        old_line: Some(base + i as u32),
        new_line: None,
        text: old_lines[i].clone(),
        word_highlights: Vec::new(),
      });
      i += 1;
    } else {
      rows.push(DiffRow {
        kind: DiffLineKind::Added,
        old_line: None,
        new_line: Some(base + j as u32),
        text: new_lines[j].clone(),
        word_highlights: Vec::new(),
      });
      j += 1;
    }
  }

  if word_inline {
    annotate_intraline_words(&mut rows);
  }
  rows
}

/// Parses a standard Unified Diff patch string (`@@ -a,b +c,d @@`) into [`DiffRow`]s.
#[must_use]
pub fn parse_unified_patch(
  patch: &str,
  default_line_start: u32,
  tab_size: u8,
  word_inline: bool,
) -> Vec<DiffRow> {
  let mut rows = Vec::new();
  let mut old_line = default_line_start.max(1);
  let mut new_line = default_line_start.max(1);

  for raw in split_source_lines(patch) {
    if raw.starts_with("diff --git")
      || raw.starts_with("index ")
      || raw.starts_with("--- ")
      || raw.starts_with("+++ ")
      || raw.starts_with("\\ No newline")
    {
      continue;
    }
    if let Some((o_start, n_start)) = parse_hunk_header(raw) {
      old_line = o_start;
      new_line = n_start;
      continue;
    }
    if let Some(rest) = raw.strip_prefix('+') {
      rows.push(DiffRow {
        kind: DiffLineKind::Added,
        old_line: None,
        new_line: Some(new_line),
        text: expand_tabs(rest, tab_size),
        word_highlights: Vec::new(),
      });
      new_line = new_line.saturating_add(1);
    } else if let Some(rest) = raw.strip_prefix('-') {
      rows.push(DiffRow {
        kind: DiffLineKind::Removed,
        old_line: Some(old_line),
        new_line: None,
        text: expand_tabs(rest, tab_size),
        word_highlights: Vec::new(),
      });
      old_line = old_line.saturating_add(1);
    } else {
      let body = raw.strip_prefix(' ').unwrap_or(raw);
      rows.push(DiffRow {
        kind: DiffLineKind::Context,
        old_line: Some(old_line),
        new_line: Some(new_line),
        text: expand_tabs(body, tab_size),
        word_highlights: Vec::new(),
      });
      old_line = old_line.saturating_add(1);
      new_line = new_line.saturating_add(1);
    }
  }

  if word_inline {
    annotate_intraline_words(&mut rows);
  }
  rows
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32)> {
  let inner = line.strip_prefix("@@")?.split("@@").next()?.trim();
  let mut parts = inner.split_whitespace();
  let old_part = parts.next()?.strip_prefix('-')?;
  let new_part = parts.next()?.strip_prefix('+')?;
  let old_start = old_part.split(',').next()?.parse::<u32>().ok()?;
  let new_start = new_part.split(',').next()?.parse::<u32>().ok()?;
  Some((old_start.max(1), new_start.max(1)))
}

/// Pairs contiguous `Removed` followed by `Added` runs and marks changed intraline tokens.
fn annotate_intraline_words(rows: &mut [DiffRow]) {
  let mut idx = 0usize;
  while idx < rows.len() {
    if rows[idx].kind != DiffLineKind::Removed {
      idx += 1;
      continue;
    }
    let rem_start = idx;
    while idx < rows.len() && rows[idx].kind == DiffLineKind::Removed {
      idx += 1;
    }
    let rem_end = idx;
    let add_start = idx;
    while idx < rows.len() && rows[idx].kind == DiffLineKind::Added {
      idx += 1;
    }
    let add_end = idx;

    let rem_count = rem_end - rem_start;
    let add_count = add_end - add_start;
    let pair_count = rem_count.min(add_count);
    for p in 0..pair_count {
      let (rem_ranges, add_ranges) =
        compute_word_diff(&rows[rem_start + p].text, &rows[add_start + p].text);
      rows[rem_start + p].word_highlights = rem_ranges;
      rows[add_start + p].word_highlights = add_ranges;
    }
  }
}

#[derive(Debug, Clone, Copy)]
struct WordTok<'a> {
  text: &'a str,
  start: usize,
  end: usize,
}

fn tokenize_words(line: &str) -> Vec<WordTok<'_>> {
  let mut out = Vec::new();
  let mut chars = line.char_indices().peekable();
  while let Some(&(start, ch)) = chars.peek() {
    if ch.is_alphanumeric() || ch == '_' {
      let mut end = start + ch.len_utf8();
      chars.next();
      while let Some(&(i, next_ch)) = chars.peek() {
        if next_ch.is_alphanumeric() || next_ch == '_' {
          end = i + next_ch.len_utf8();
          chars.next();
        } else {
          break;
        }
      }
      out.push(WordTok {
        text: &line[start..end],
        start,
        end,
      });
    } else if ch.is_whitespace() {
      let mut end = start + ch.len_utf8();
      chars.next();
      while let Some(&(i, next_ch)) = chars.peek() {
        if next_ch.is_whitespace() {
          end = i + next_ch.len_utf8();
          chars.next();
        } else {
          break;
        }
      }
      out.push(WordTok {
        text: &line[start..end],
        start,
        end,
      });
    } else {
      let end = start + ch.len_utf8();
      chars.next();
      out.push(WordTok {
        text: &line[start..end],
        start,
        end,
      });
    }
  }
  out
}

fn compute_word_diff(old_line: &str, new_line: &str) -> (Vec<ByteRange>, Vec<ByteRange>) {
  let a = tokenize_words(old_line);
  let b = tokenize_words(new_line);
  let m = a.len();
  let n = b.len();

  let mut dp = vec![vec![0usize; n + 1]; m + 1];
  for i in (0..m).rev() {
    for j in (0..n).rev() {
      dp[i][j] = if a[i].text == b[j].text {
        dp[i + 1][j + 1] + 1
      } else {
        dp[i + 1][j].max(dp[i][j + 1])
      };
    }
  }

  let mut old_changed = Vec::new();
  let mut new_changed = Vec::new();
  let mut i = 0usize;
  let mut j = 0usize;
  while i < m || j < n {
    if i < m && j < n && a[i].text == b[j].text {
      i += 1;
      j += 1;
    } else if i < m && (j == n || dp[i + 1][j] >= dp[i][j + 1]) {
      push_merged_range(&mut old_changed, (a[i].start, a[i].end));
      i += 1;
    } else {
      push_merged_range(&mut new_changed, (b[j].start, b[j].end));
      j += 1;
    }
  }

  // Only keep intraline highlights if at least one non-whitespace token was shared.
  let shared = dp[0][0];
  if shared == 0 {
    return (Vec::new(), Vec::new());
  }
  (old_changed, new_changed)
}

fn push_merged_range(ranges: &mut Vec<(usize, usize)>, next: (usize, usize)) {
  if let Some(last) = ranges.last_mut()
    && last.1 == next.0
  {
    last.1 = next.1;
    return;
  }
  ranges.push(next);
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn computes_line_and_intraline_word_diff() {
    let before = "pub fn verify(sig: &[u8], expected: &[u8]) -> bool {\n  sig == expected\n}";
    let after = "use subtle::ConstantTimeEq;\n\npub fn verify(sig: &[u8], expected: &[u8]) -> bool {\n  bool::from(sig.ct_eq(expected))\n}";
    let rows = compute_diff(before, after, 1, 2, true);

    assert!(
      rows
        .iter()
        .any(|r| r.kind == DiffLineKind::Added && r.text.contains("ConstantTimeEq"))
    );
    let rem = rows
      .iter()
      .find(|r| r.kind == DiffLineKind::Removed && r.text.contains("sig == expected"))
      .expect("removed line");
    let add = rows
      .iter()
      .find(|r| r.kind == DiffLineKind::Added && r.text.contains("ct_eq"))
      .expect("added line");
    assert!(
      !rem.word_highlights.is_empty(),
      "expected intraline highlight on removed line"
    );
    assert!(
      !add.word_highlights.is_empty(),
      "expected intraline highlight on added line"
    );
  }

  #[test]
  fn parses_unified_patch_with_hunk_line_numbers() {
    let patch = "@@ -10,2 +10,2 @@\n fn a() {\n-  old_call();\n+  new_call();\n }\n";
    let rows = parse_unified_patch(patch, 1, 2, true);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].old_line, Some(10));
    assert_eq!(rows[1].kind, DiffLineKind::Removed);
    assert_eq!(rows[1].old_line, Some(11));
    assert_eq!(rows[2].kind, DiffLineKind::Added);
    assert_eq!(rows[2].new_line, Some(11));
    assert!(!rows[2].word_highlights.is_empty());
  }
}
