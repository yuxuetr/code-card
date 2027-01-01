//! Semantic anchor resolver supporting line numbers, line ranges, content substring
//! matching, and start/end content ranges with fuzzy closest-line hints on failure.

use crate::ir::Anchor;
use crate::ir::syntax::damerau_levenshtein;

/// Recorded when a semantic `match` or `range` anchor omits explicit `occurrence`
/// while matching more than one line/position in the code block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorAmbiguity {
  pub pattern: String,
  /// All matched 1-based display line numbers (in order of appearance).
  pub matched_lines: Vec<u32>,
  /// Total matches found in the searched region.
  pub match_count: usize,
  /// IR field name to disambiguate (`"occurrence"`, `"start_occurrence"`, or `"end_occurrence"`).
  pub occurrence_field: &'static str,
}

impl AnchorAmbiguity {
  /// Formats a concise human-readable diagnostic message listing every matched line.
  #[must_use]
  pub fn message(&self) -> String {
    let line_list = self
      .matched_lines
      .iter()
      .map(|n| format!("L{n}"))
      .collect::<Vec<_>>()
      .join(", ");
    format!(
      "Ambiguous anchor pattern '{}' matched {} times ({line_list}) without explicit `{}`; defaulted to 1st match",
      self.pattern, self.match_count, self.occurrence_field
    )
  }

  /// Formats an actionable remediation hint for AI Agents and authors.
  #[must_use]
  pub fn suggestion(&self) -> String {
    format!(
      "Use a longer unique substring or explicitly set `{}: 1` (1..={}) to disambiguate.",
      self.occurrence_field, self.match_count
    )
  }
}

/// A successfully resolved anchor mapped to 0-based line indices and optional inline token span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAnchor {
  /// 0-based inclusive start line index into the pane's source lines.
  pub start_line: usize,
  /// 0-based inclusive end line index into the pane's source lines.
  pub end_line: usize,
  /// Optional UTF-8 byte range `[start..end]` on `start_line` (populated for `Anchor::Match`).
  pub token_span: Option<(usize, usize)>,
  /// Populated when `occurrence` was omitted and the pattern matched `> 1` occurrences.
  pub ambiguity: Option<AnchorAmbiguity>,
}

/// Deterministic failure returned when an [`Anchor`] cannot be matched against source lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorError {
  pub message: String,
  pub suggestion: Option<String>,
}

/// Resolves `anchor` against tab-expanded `lines` whose first line is numbered `line_start`.
pub fn resolve_anchor(
  anchor: &Anchor,
  lines: &[String],
  line_start: u32,
) -> Result<ResolvedAnchor, AnchorError> {
  if lines.is_empty() {
    return Err(AnchorError {
      message: "Cannot resolve anchor against empty code block".to_string(),
      suggestion: Some(
        "Provide non-empty code before adding focus, diff, fold, or annotations.".to_string(),
      ),
    });
  }

  let first_display = line_start.max(1);
  let last_display = first_display.saturating_add(lines.len().saturating_sub(1) as u32);

  match anchor {
    Anchor::Line { line } => {
      if *line < first_display || *line > last_display {
        return Err(AnchorError {
          message: format!(
            "Line {line} is out of bounds for displayed range L{first_display}..=L{last_display}"
          ),
          suggestion: Some(format!(
            "Use a line between {first_display} and {last_display}, or switch to `{{ match: \"...\" }}`."
          )),
        });
      }
      let idx = (*line - first_display) as usize;
      Ok(ResolvedAnchor {
        start_line: idx,
        end_line: idx,
        token_span: None,
        ambiguity: None,
      })
    }
    Anchor::Lines {
      lines: [start, end],
    } => {
      if start > end {
        return Err(AnchorError {
          message: format!("Inverted line range [{start}, {end}]: start must be <= end"),
          suggestion: Some(format!("Swap to `lines: [{end}, {start}]`.")),
        });
      }
      if *start < first_display || *end > last_display {
        return Err(AnchorError {
          message: format!(
            "Line range [{start}, {end}] is out of bounds for displayed range L{first_display}..=L{last_display}"
          ),
          suggestion: Some(format!(
            "Clamp lines within {first_display}..={last_display}, or use `range: {{ start_match, end_match }}`."
          )),
        });
      }
      Ok(ResolvedAnchor {
        start_line: (*start - first_display) as usize,
        end_line: (*end - first_display) as usize,
        token_span: None,
        ambiguity: None,
      })
    }
    Anchor::Match {
      pattern,
      occurrence,
    } => {
      if pattern.is_empty() {
        return Err(AnchorError {
          message: "Anchor `match` pattern cannot be empty".to_string(),
          suggestion: Some("Provide a non-empty code substring to match.".to_string()),
        });
      }
      let target_occurrence = occurrence.unwrap_or(1);
      if target_occurrence == 0 {
        return Err(AnchorError {
          message: "Anchor `occurrence` is 1-based and must be >= 1".to_string(),
          suggestion: Some("Set `occurrence: 1` or omit `occurrence`.".to_string()),
        });
      }

      let mut seen = 0usize;
      let mut resolved: Option<(usize, usize, usize)> = None;
      let mut matched_lines: Vec<u32> = Vec::new();
      for (line_idx, line) in lines.iter().enumerate() {
        let mut search_from = 0usize;
        while let Some(rel) = line[search_from..].find(pattern.as_str()) {
          seen += 1;
          let abs_start = search_from + rel;
          let abs_end = abs_start + pattern.len();
          let display_line = first_display.saturating_add(line_idx as u32);
          if matched_lines.last().copied() != Some(display_line) {
            matched_lines.push(display_line);
          }
          if seen == target_occurrence {
            resolved = Some((line_idx, abs_start, abs_end));
          }
          search_from = abs_end.max(abs_start + 1);
        }
      }

      if let Some((line_idx, abs_start, abs_end)) = resolved {
        let ambiguity = if occurrence.is_none() && seen > 1 {
          Some(AnchorAmbiguity {
            pattern: pattern.clone(),
            matched_lines,
            match_count: seen,
            occurrence_field: "occurrence",
          })
        } else {
          None
        };
        return Ok(ResolvedAnchor {
          start_line: line_idx,
          end_line: line_idx,
          token_span: Some((abs_start, abs_end)),
          ambiguity,
        });
      }

      let suggestion = if seen > 0 {
        Some(format!(
          "Pattern '{pattern}' matched {seen} time(s); use `occurrence <= {seen}`."
        ))
      } else {
        closest_line_hint(pattern, lines, first_display)
      };
      Err(AnchorError {
        message: format!(
          "Match target '{pattern}' (occurrence {target_occurrence}) was not found in {} line(s) of code",
          lines.len()
        ),
        suggestion,
      })
    }
    Anchor::Range { range } => {
      if range.start_match.is_empty() || range.end_match.is_empty() {
        return Err(AnchorError {
          message: "Anchor `range.start_match` and `range.end_match` must be non-empty".to_string(),
          suggestion: Some(
            "Provide non-empty substrings for both start_match and end_match.".to_string(),
          ),
        });
      }
      let target_start_occ = range.start_occurrence.unwrap_or(1);
      let target_end_occ = range.end_occurrence.unwrap_or(1);
      if target_start_occ == 0 || target_end_occ == 0 {
        return Err(AnchorError {
          message: "Anchor range occurrences are 1-based and must be >= 1".to_string(),
          suggestion: Some("Use `start_occurrence >= 1` and `end_occurrence >= 1`.".to_string()),
        });
      }

      let mut start_seen = 0usize;
      let mut start_idx = None;
      let mut start_matched_lines: Vec<u32> = Vec::new();
      for (idx, line) in lines.iter().enumerate() {
        if line.contains(range.start_match.as_str()) {
          start_seen += 1;
          start_matched_lines.push(first_display.saturating_add(idx as u32));
          if start_seen == target_start_occ {
            start_idx = Some(idx);
          }
        }
      }

      let Some(start_line) = start_idx else {
        return Err(AnchorError {
          message: format!(
            "Range start_match '{}' (occurrence {target_start_occ}) was not found in {} line(s) of code",
            range.start_match,
            lines.len()
          ),
          suggestion: closest_line_hint(&range.start_match, lines, first_display),
        });
      };

      let mut end_seen = 0usize;
      let mut end_idx = None;
      let mut end_matched_lines: Vec<u32> = Vec::new();
      for (idx, line) in lines.iter().enumerate().skip(start_line) {
        if line.contains(range.end_match.as_str()) {
          end_seen += 1;
          end_matched_lines.push(first_display.saturating_add(idx as u32));
          if end_seen == target_end_occ {
            end_idx = Some(idx);
          }
        }
      }

      let Some(end_line) = end_idx else {
        return Err(AnchorError {
          message: format!(
            "Range end_match '{}' (occurrence {target_end_occ}) was not found on or after L{}",
            range.end_match,
            first_display + start_line as u32
          ),
          suggestion: closest_line_hint(
            &range.end_match,
            &lines[start_line..],
            first_display + start_line as u32,
          ),
        });
      };

      let ambiguity = if range.start_occurrence.is_none() && start_seen > 1 {
        Some(AnchorAmbiguity {
          pattern: range.start_match.clone(),
          matched_lines: start_matched_lines,
          match_count: start_seen,
          occurrence_field: "start_occurrence",
        })
      } else if range.end_occurrence.is_none() && end_seen > 1 {
        Some(AnchorAmbiguity {
          pattern: range.end_match.clone(),
          matched_lines: end_matched_lines,
          match_count: end_seen,
          occurrence_field: "end_occurrence",
        })
      } else {
        None
      };

      Ok(ResolvedAnchor {
        start_line,
        end_line,
        token_span: None,
        ambiguity,
      })
    }
  }
}

/// Converts single-digit numeric badges `"1"`..`"9"` into circled glyphs `"①"`..`"⑨"`,
/// leaving custom badges (`"!"`, `"✓"`, `"A"`) untouched.
#[must_use]
pub fn prettify_badge(raw: &str) -> String {
  match raw.trim() {
    "1" => "①".to_string(),
    "2" => "②".to_string(),
    "3" => "③".to_string(),
    "4" => "④".to_string(),
    "5" => "⑤".to_string(),
    "6" => "⑥".to_string(),
    "7" => "⑦".to_string(),
    "8" => "⑧".to_string(),
    "9" => "⑨".to_string(),
    other => other.to_string(),
  }
}

/// Finds the single closest source line to `needle` for actionable `ANCHOR_NOT_FOUND` hints.
fn closest_line_hint(needle: &str, lines: &[String], first_display: u32) -> Option<String> {
  let needle_trim = needle.trim();
  if needle_trim.is_empty() {
    return None;
  }
  let needle_tokens: Vec<&str> = needle_trim
    .split(|c: char| !c.is_alphanumeric() && c != '_')
    .filter(|t| !t.is_empty())
    .collect();

  let mut best: Option<(usize, f64)> = None;
  for (idx, line) in lines.iter().enumerate() {
    let trimmed = line.trim();
    if trimmed.is_empty() {
      continue;
    }

    // Blend token overlap with normalized edit distance for reliable code similarity.
    let token_hits = needle_tokens
      .iter()
      .filter(|tok| trimmed.contains(*tok))
      .count();
    let token_score = if needle_tokens.is_empty() {
      0.0
    } else {
      token_hits as f64 / needle_tokens.len() as f64
    };

    let dist = damerau_levenshtein(needle_trim, trimmed) as f64;
    let max_len = needle_trim
      .chars()
      .count()
      .max(trimmed.chars().count())
      .max(1) as f64;
    let edit_score = (1.0 - dist / max_len).max(0.0);
    let score = token_score * 0.65 + edit_score * 0.35;

    if best.is_none_or(|(_, prev_score)| score > prev_score) {
      best = Some((idx, score));
    }
  }

  let (idx, score) = best?;
  if score < 0.15 {
    return Some(format!(
      "Available lines span L{first_display}..=L{}.",
      first_display + lines.len().saturating_sub(1) as u32
    ));
  }
  let display_no = first_display + idx as u32;
  Some(format!(
    "Closest line (L{display_no}): '{}'",
    lines[idx].trim()
  ))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ir::AnchorRange;

  fn sample_lines() -> Vec<String> {
    vec![
      "pub async fn send_metric(state: &AppState) -> Result<()> {".to_string(),
      "  let payload = {".to_string(),
      "    let mut guard = state.counter.lock()?;".to_string(),
      "    guard.snapshot()".to_string(),
      "  };".to_string(),
      "  state.tx.send(payload).await?;".to_string(),
      "  Ok(())".to_string(),
      "}".to_string(),
    ]
  }

  #[test]
  fn resolves_all_four_anchor_forms_with_line_start_offset() {
    let lines = sample_lines();
    let line_start = 18;

    let r1 = resolve_anchor(&Anchor::Line { line: 20 }, &lines, line_start).expect("line");
    assert_eq!(r1.start_line, 2);
    assert_eq!(r1.end_line, 2);

    let r2 = resolve_anchor(&Anchor::Lines { lines: [19, 22] }, &lines, line_start).expect("lines");
    assert_eq!((r2.start_line, r2.end_line), (1, 4));

    let r3 = resolve_anchor(
      &Anchor::Match {
        pattern: "guard.snapshot()".to_string(),
        occurrence: None,
      },
      &lines,
      line_start,
    )
    .expect("match");
    assert_eq!(r3.start_line, 3);
    assert!(r3.ambiguity.is_none());
    let (bs, be) = r3.token_span.expect("token span");
    assert_eq!(&lines[3][bs..be], "guard.snapshot()");

    let r4 = resolve_anchor(
      &Anchor::Range {
        range: AnchorRange {
          start_match: "let payload = {".to_string(),
          end_match: "};".to_string(),
          start_occurrence: None,
          end_occurrence: None,
        },
      },
      &lines,
      line_start,
    )
    .expect("range");
    assert_eq!((r4.start_line, r4.end_line), (1, 4));
    assert!(r4.ambiguity.is_none());
  }

  #[test]
  fn flags_ambiguous_anchor_when_occurrence_omitted_and_clears_when_explicit() {
    let lines = vec![
      "fn work(x: i32) -> i32 {".to_string(),
      "  if x < 0 { return -1; }".to_string(),
      "  if x == 0 { return 0; }".to_string(),
      "  return x * 2;".to_string(),
      "}".to_string(),
    ];
    let amb = resolve_anchor(
      &Anchor::Match {
        pattern: "return".to_string(),
        occurrence: None,
      },
      &lines,
      10,
    )
    .expect("still resolves 1st match");
    assert_eq!(amb.start_line, 1);
    let info = amb.ambiguity.expect("must report ambiguity");
    assert_eq!(info.match_count, 3);
    assert_eq!(info.matched_lines, vec![11, 12, 13]);
    assert_eq!(info.occurrence_field, "occurrence");

    let explicit = resolve_anchor(
      &Anchor::Match {
        pattern: "return".to_string(),
        occurrence: Some(1),
      },
      &lines,
      10,
    )
    .expect("explicit occurrence");
    assert_eq!(explicit.start_line, 1);
    assert!(explicit.ambiguity.is_none());

    let unique = resolve_anchor(
      &Anchor::Match {
        pattern: "return x * 2;".to_string(),
        occurrence: None,
      },
      &lines,
      10,
    )
    .expect("unique substring");
    assert_eq!(unique.start_line, 3);
    assert!(unique.ambiguity.is_none());
  }

  #[test]
  fn returns_closest_line_hint_when_match_fails() {
    let lines = sample_lines();
    let err = resolve_anchor(
      &Anchor::Match {
        pattern: "state.tx.send_async(payload)".to_string(),
        occurrence: None,
      },
      &lines,
      18,
    )
    .expect_err("must fail");
    let hint = err.suggestion.as_deref().unwrap_or("");
    assert!(
      hint.contains("L23"),
      "expected closest line L23, got: {hint}"
    );
    assert!(hint.contains("state.tx.send(payload).await?;"));
  }

  #[test]
  fn rejects_out_of_bounds_and_inverted_line_ranges() {
    let lines = sample_lines();
    assert!(resolve_anchor(&Anchor::Line { line: 10 }, &lines, 18).is_err());
    assert!(resolve_anchor(&Anchor::Line { line: 99 }, &lines, 18).is_err());
    assert!(resolve_anchor(&Anchor::Lines { lines: [22, 19] }, &lines, 18).is_err());
  }

  #[test]
  fn prettifies_numeric_badges() {
    assert_eq!(prettify_badge("1"), "①");
    assert_eq!(prettify_badge("9"), "⑨");
    assert_eq!(prettify_badge("!"), "!");
    assert_eq!(prettify_badge("✓"), "✓");
  }
}
