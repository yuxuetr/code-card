//! Structured IR syntax error analyzer: extracts 1-based `line`/`column` locations,
//! infers YAML/JSON paths, and generates high-confidence `Did you mean "..."?` hints
//! from `serde-saphyr` and `serde_json` parse errors.

use crate::diagnostics::{Diagnostic, DiagnosticCode, ValidationReport};
use crate::ir::IrError;

/// Converts an [`IrError`] and raw input source into a structured `IR_SCHEMA_ERROR` diagnostic.
#[must_use]
pub fn syntax_error_diagnostic(source: &str, err: &IrError) -> Diagnostic {
  match err {
    IrError::JsonParse(json_err) => {
      let msg = format!("JSON parse error: {json_err}");
      let line = (json_err.line() > 0).then_some(json_err.line());
      let column = (json_err.column() > 0).then_some(json_err.column());
      build_diagnostic(Some(source), msg, line, column)
    }
    IrError::YamlParse(yaml_msg) => {
      let msg = format!("YAML parse error: {yaml_msg}");
      let (line, column) = extract_location_from_message(&msg);
      build_diagnostic(Some(source), msg, line, column)
    }
    IrError::YamlSerialize(ser_msg) => Diagnostic::error(
      DiagnosticCode::IrSchemaError,
      None::<String>,
      format!("YAML serialize error: {ser_msg}"),
      Some("Check document values for non-serializable fields (e.g. NaN/Inf floats)."),
    ),
    IrError::UnsupportedVersion(ver) => Diagnostic::error(
      DiagnosticCode::IrSchemaError,
      Some("version"),
      format!(
        "Unsupported IR version '{ver}'; expected '{}'",
        crate::IR_VERSION
      ),
      Some(format!(
        "Set `version: \"{}\"` at the top of the document.",
        crate::IR_VERSION
      )),
    ),
  }
}

/// Wraps an [`IrError`] in a single-item [`ValidationReport`].
#[must_use]
pub fn syntax_error_report(source: &str, err: &IrError) -> ValidationReport {
  ValidationReport::from_diagnostics(vec![syntax_error_diagnostic(source, err)])
}

/// Extracts 1-based `(line, column)` from `serde-saphyr` or `serde_json` error messages.
#[must_use]
pub fn extract_location_from_message(message: &str) -> (Option<usize>, Option<usize>) {
  // 1. Match `line N, column M` / `line N column M` / `line N, col M`.
  let lower = message.to_ascii_lowercase();
  let bytes = lower.as_bytes();
  let needle = b"line ";
  let mut idx = 0;
  while idx + needle.len() < bytes.len() {
    if &bytes[idx..idx + needle.len()] == needle {
      let prev_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
      let start = idx + needle.len();
      let mut end = start;
      while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
      }
      if prev_ok
        && end > start
        && let Ok(line) = lower[start..end].parse::<usize>()
        && line > 0
      {
        let col = extract_column_after(&lower[end..]);
        return (Some(line), col);
      }
    }
    idx += 1;
  }

  // 2. Match snippet pointer `--> <source>:LINE:COL`.
  for line in message.lines() {
    let trimmed = line.trim();
    if let Some(after_arrow) = trimmed.strip_prefix("-->") {
      let mut parts = after_arrow.trim().rsplit(':');
      if let (Some(col_s), Some(line_s)) = (parts.next(), parts.next())
        && let Ok(line_no) = line_s.trim().parse::<usize>()
        && line_no > 0
      {
        let col_no = col_s.trim().parse::<usize>().ok().filter(|&c| c > 0);
        return (Some(line_no), col_no);
      }
    }
  }

  (None, None)
}

fn extract_column_after(rest: &str) -> Option<usize> {
  let trimmed = rest.trim_start_matches([',', ' ', ':']);
  let digits_start = trimmed
    .strip_prefix("column ")
    .or_else(|| trimmed.strip_prefix("col "))
    .or_else(|| trimmed.strip_prefix("col. "))?;
  let digits: String = digits_start
    .chars()
    .take_while(char::is_ascii_digit)
    .collect();
  digits.parse::<usize>().ok().filter(|&c| c > 0)
}

fn build_diagnostic(
  source: Option<&str>,
  message: String,
  line: Option<usize>,
  column: Option<usize>,
) -> Diagnostic {
  let suggestion = build_suggestion(&message);
  let path = infer_path_hint(&message, source, line);
  Diagnostic::error(DiagnosticCode::IrSchemaError, path, message, suggestion)
    .with_location(line, column)
}

fn build_suggestion(message: &str) -> Option<String> {
  if let Some((unknown, candidates)) = parse_unknown_field_or_variant(message) {
    let cand_refs: Vec<&str> = candidates.iter().map(String::as_str).collect();
    if let Some(best) = suggest_closest(&unknown, &cand_refs) {
      return Some(format!(
        "Did you mean \"{best}\"? Valid options: {}",
        cand_refs.join(", ")
      ));
    }
    if !cand_refs.is_empty() {
      return Some(format!(
        "Remove or rename \"{unknown}\". Valid options: {}",
        cand_refs.join(", ")
      ));
    }
  }

  if let Some(missing) = parse_missing_field(message) {
    return Some(format!("Add the required field `{missing}`."));
  }

  if message.contains("untagged enum Anchor") {
    return Some(
      "Use one of: `{ line: 12 }`, `{ lines: [10, 14] }`, `{ match: \"snippet\" }`, or `{ range: { start_match: \"...\", end_match: \"...\" } }`."
        .to_string(),
    );
  }

  if message.contains("untagged enum Backdrop") {
    return Some(
      "Use a built-in backdrop preset (`\"sunset\"`, `\"ocean\"`, `\"aurora\"`, `\"midnight\"`, `\"peach\"`, `\"slate\"`, `\"mint\"`, `\"lavender\"`, `\"hyper\"`, `\"ember\"`) or a custom linear gradient `{ angle: 135, stops: [{ color: \"#0ea5e9\" }, { color: \"#6366f1\" }] }`."
        .to_string(),
    );
  }

  Some("Check YAML/JSON syntax and verify fields against `codecard schema`.".to_string())
}

fn infer_path_hint(message: &str, source: Option<&str>, line: Option<usize>) -> Option<String> {
  if let Some((unknown, _)) = parse_unknown_field_or_variant(message) {
    if let (Some(src), Some(line_no)) = (source, line)
      && let Some(parent) = infer_yaml_parent_key(src, line_no)
    {
      return Some(format!("{parent}.{unknown}"));
    }
    return Some(unknown);
  }
  if let Some(missing) = parse_missing_field(message) {
    return Some(missing);
  }
  None
}

fn infer_yaml_parent_key(source: &str, error_line: usize) -> Option<String> {
  let lines: Vec<&str> = source.lines().collect();
  if error_line == 0 || error_line > lines.len() {
    return None;
  }
  let target_line = lines[error_line - 1];
  let target_indent = target_line.len() - target_line.trim_start().len();
  if target_indent == 0 {
    return None;
  }

  for prev in lines[..error_line - 1].iter().rev() {
    let trimmed = prev.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
      continue;
    }
    let indent = prev.len() - prev.trim_start().len();
    if indent < target_indent {
      let clean = trimmed.trim_start_matches("- ").trim_start();
      if let Some((key, _)) = clean.split_once(':') {
        let key = key.trim().trim_matches(['"', '\'']);
        if !key.is_empty() {
          return Some(key.to_string());
        }
      }
    }
  }
  None
}

/// Parses serde's `unknown field \`foo\`, expected one of \`a\`, \`b\`` or
/// `unknown variant \`foo\`, expected one of \`a\`, \`b\`` messages.
fn parse_unknown_field_or_variant(message: &str) -> Option<(String, Vec<String>)> {
  let rest = message
    .split_once("unknown field `")
    .or_else(|| message.split_once("unknown variant `"))
    .map(|(_, after)| after)?;
  let (unknown, after_unknown) = rest.split_once('`')?;

  let mut candidates = Vec::new();
  if let Some((_, expected_part)) = after_unknown.split_once("expected ") {
    // Restrict to the first line and stop before trailing location info or snippet footers.
    let first_line = expected_part.lines().next().unwrap_or(expected_part);
    let expected_slice = first_line
      .split(" at line ")
      .next()
      .unwrap_or(first_line)
      .split(" (")
      .next()
      .unwrap_or(first_line);
    let mut parts = expected_slice.split('`');
    // Skip text before first backtick, then take every odd piece.
    let _ = parts.next();
    while let Some(cand) = parts.next() {
      if !cand.is_empty() && cand != unknown && !candidates.iter().any(|c| c == cand) {
        candidates.push(cand.to_string());
      }
      let _ = parts.next();
    }
  }

  Some((unknown.to_string(), candidates))
}

fn parse_missing_field(message: &str) -> Option<String> {
  let (_, after) = message.split_once("missing field `")?;
  let (field, _) = after.split_once('`')?;
  Some(field.to_string())
}

/// Computes restricted Damerau-Levenshtein (OSA) edit distance (ASCII case-insensitive).
#[must_use]
pub fn damerau_levenshtein(a: &str, b: &str) -> usize {
  let a_chars: Vec<char> = a.chars().map(|c| c.to_ascii_lowercase()).collect();
  let b_chars: Vec<char> = b.chars().map(|c| c.to_ascii_lowercase()).collect();
  let m = a_chars.len();
  let n = b_chars.len();
  if m == 0 {
    return n;
  }
  if n == 0 {
    return m;
  }

  let mut d = vec![vec![0usize; n + 1]; m + 1];
  for (i, row) in d.iter_mut().enumerate() {
    row[0] = i;
  }
  for (j, cell) in d[0].iter_mut().enumerate() {
    *cell = j;
  }

  for i in 1..=m {
    for j in 1..=n {
      let cost = usize::from(a_chars[i - 1] != b_chars[j - 1]);
      let mut best = (d[i - 1][j] + 1)
        .min(d[i][j - 1] + 1)
        .min(d[i - 1][j - 1] + cost);
      if i > 1 && j > 1 && a_chars[i - 1] == b_chars[j - 2] && a_chars[i - 2] == b_chars[j - 1] {
        best = best.min(d[i - 2][j - 2] + 1);
      }
      d[i][j] = best;
    }
  }
  d[m][n]
}

/// Suggests the single best candidate matching `input`, prioritizing exact case-insensitive
/// hits, common AI field synonyms, and bounded Damerau-Levenshtein distance.
#[must_use]
pub fn suggest_closest<'a>(input: &str, candidates: &[&'a str]) -> Option<&'a str> {
  if candidates.is_empty() {
    return None;
  }
  let lowered = input.trim().to_ascii_lowercase();
  if lowered.is_empty() {
    return None;
  }

  if let Some(&exact) = candidates.iter().find(|c| c.eq_ignore_ascii_case(&lowered)) {
    return Some(exact);
  }

  for &(alias, targets) in AI_SYNONYM_MAP {
    if lowered == alias {
      for &target in targets {
        if let Some(&found) = candidates.iter().find(|&&c| c == target) {
          return Some(found);
        }
      }
    }
  }

  let mut best: Option<(&'a str, usize)> = None;
  for &cand in candidates {
    let dist = damerau_levenshtein(&lowered, cand);
    let max_len = lowered.len().max(cand.len());
    let max_dist = match max_len {
      0..=3 => 1,
      4..=6 => 2,
      _ => 3,
    };
    if dist <= max_dist && dist * 2 <= cand.len() + 1 {
      let replace = match best {
        None => true,
        Some((prev_cand, prev_dist)) => {
          let cand_len_diff = cand.len().abs_diff(lowered.len());
          let prev_len_diff = prev_cand.len().abs_diff(lowered.len());
          dist < prev_dist
            || (dist == prev_dist
              && (cand_len_diff < prev_len_diff
                || (cand_len_diff == prev_len_diff && cand.len() < prev_cand.len())))
        }
      };
      if replace {
        best = Some((cand, dist));
      }
    }
  }
  best.map(|(cand, _)| cand)
}

const AI_SYNONYM_MAP: &[(&str, &[&str])] = &[
  ("type", &["kind", "mode"]),
  ("lang", &["language"]),
  ("file", &["filename"]),
  ("file_name", &["filename"]),
  ("source", &["code"]),
  ("content", &["code"]),
  ("snippet", &["code"]),
  ("text", &["label", "code", "title"]),
  ("name", &["label", "title", "slug"]),
  ("highlight", &["focus"]),
  ("highlights", &["focus", "items"]),
  ("emphasis", &["focus"]),
  ("callouts", &["annotations"]),
  ("notes", &["annotations"]),
  ("opacity", &["dim_opacity"]),
  ("color", &["tone", "tokens"]),
  ("style", &["mode", "chrome", "preset"]),
  ("start_line", &["line_start"]),
  ("from", &["before", "start_match"]),
  ("to", &["after", "end_match"]),
  ("duration", &["duration_ms"]),
  ("frames", &["steps"]),
  ("slides", &["steps"]),
  ("window", &["chrome"]),
  ("background", &["backdrop", "transparent"]),
  ("wallpaper", &["backdrop"]),
  ("gradient", &["backdrop"]),
  ("pc", &["cursor"]),
  ("exec_line", &["cursor"]),
  ("current_line", &["cursor"]),
  ("data_structures", &["visual"]),
  ("structures", &["visual"]),
  ("dock", &["visual", "terminal"]),
  ("widgets", &["items"]),
  ("complexity", &["badges"]),
  ("pills", &["badges"]),
];
