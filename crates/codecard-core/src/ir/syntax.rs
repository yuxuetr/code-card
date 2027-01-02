//! Structured IR syntax error analyzer & zero-dependency pre-parse scanner:
//! catches duplicate YAML/JSON keys, stray Markdown fences, YAML Tab indentation,
//! and unquoted `version: 0.1` before serde deserialization, plus extracts 1-based
//! `line`/`column` locations and `Did you mean "..."?` suggestions on parse errors.

use std::collections::BTreeMap;

use crate::diagnostics::{Diagnostic, DiagnosticCode, ValidationReport};
use crate::ir::IrError;
use crate::{IrFormat, detect_ir_format};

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
        "Unsupported IR version '{ver}'; supported versions: {}",
        crate::SUPPORTED_IR_VERSIONS
          .iter()
          .map(|v| format!("\"{v}\""))
          .collect::<Vec<_>>()
          .join(", ")
      ),
      Some(format!(
        "Set `version: \"{}\"` (or legacy `\"0.1\"`) at the top of the document.",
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

/// Zero-dependency pre-parse structural scanner that catches AI authoring hazards
/// before `serde` silently clobbers duplicate keys or emits opaque parse errors:
/// - Stray Markdown code fences (```` ```yaml ```` / ```` ```json ```` / trailing ```` ``` ````)
/// - YAML leading Tab (`\t`) indentation outside literal/folded block scalars
/// - Unquoted YAML float `version: 0.1`
/// - Duplicate keys in the same YAML mapping (block or inline flow) or JSON object
#[must_use]
pub fn prescan_ir_source(source: &str) -> Vec<Diagnostic> {
  let clean = source.strip_prefix('\u{feff}').unwrap_or(source);
  let mut diagnostics = Vec::new();
  let lines: Vec<&str> = clean.lines().collect();

  // 1. Detect stray Markdown fences pasted around the IR document.
  let first_non_empty = lines
    .iter()
    .enumerate()
    .find(|(_, line)| !line.trim().is_empty());
  let mut fenced_start = false;
  if let Some((idx, line)) = first_non_empty {
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") {
      fenced_start = true;
      let col = line.len().saturating_sub(trimmed.len()) + 1;
      diagnostics.push(
        Diagnostic::error(
          DiagnosticCode::IrSyntaxHygiene,
          None::<String>,
          "Stray Markdown code fence (```) detected at the start of IR source",
          Some("Remove the surrounding Markdown code fence (```yaml ... ```) or run `codecard validate --fix`."),
        )
        .with_location(Some(idx + 1), Some(col))
        .with_fixable(true),
      );
    }
  }
  if let Some((idx, line)) = lines
    .iter()
    .enumerate()
    .rev()
    .find(|(_, line)| !line.trim().is_empty())
  {
    let is_same_as_first = first_non_empty.is_some_and(|(first_idx, _)| first_idx == idx);
    let col0_fence = line.starts_with("```") && line.trim() == "```";
    if !is_same_as_first && (col0_fence || (fenced_start && line.trim() == "```")) {
      let col = line.len().saturating_sub(line.trim_start().len()) + 1;
      diagnostics.push(
        Diagnostic::error(
          DiagnosticCode::IrSyntaxHygiene,
          None::<String>,
          "Stray closing Markdown code fence (```) detected at the end of IR source",
          Some("Remove the trailing Markdown fence (```) or run `codecard validate --fix`."),
        )
        .with_location(Some(idx + 1), Some(col))
        .with_fixable(true),
      );
    }
  }

  // Determine effective source slice after an opening fence (if any) so we can still
  // report duplicate keys in the same pass.
  let effective_start_idx = if fenced_start {
    first_non_empty.map_or(0, |(idx, _)| idx + 1)
  } else {
    0
  };
  let effective_probe: String = lines
    .iter()
    .skip(effective_start_idx)
    .copied()
    .collect::<Vec<_>>()
    .join("\n");

  match detect_ir_format(&effective_probe) {
    IrFormat::Json => {
      if !fenced_start {
        scan_json_duplicate_keys(clean, &mut diagnostics);
      } else {
        scan_json_duplicate_keys_with_line_offset(
          &effective_probe,
          effective_start_idx,
          &mut diagnostics,
        );
      }
    }
    IrFormat::Yaml => {
      scan_yaml_hygiene_and_duplicates(&lines, effective_start_idx, fenced_start, &mut diagnostics);
    }
  }

  diagnostics
}

struct YamlMapScope {
  indent: usize,
  prefix: String,
  keys: BTreeMap<String, usize>,
}

fn scan_yaml_hygiene_and_duplicates(
  lines: &[&str],
  start_idx: usize,
  has_fences: bool,
  out: &mut Vec<Diagnostic>,
) {
  let mut scopes: Vec<YamlMapScope> = Vec::new();
  let mut block_scalar_parent_indent: Option<usize> = None;
  let mut flow_depth: usize = 0;

  for (idx, &raw_line) in lines.iter().enumerate().skip(start_idx) {
    let line_no = idx + 1;
    let trimmed = raw_line.trim();

    // Stop before a trailing closing fence when scanning fenced input.
    if has_fences && trimmed == "```" && raw_line.starts_with("```") {
      break;
    }

    // Inside a YAML literal (`|`) or folded (`>`) block scalar, arbitrary code content
    // (including Tabs in Makefiles, duplicate `key:` lines, or triple backticks) is valid.
    if let Some(parent_indent) = block_scalar_parent_indent {
      if trimmed.is_empty() {
        continue;
      }
      let leading_spaces = raw_line.bytes().take_while(|&b| b == b' ').count();
      if leading_spaces > parent_indent {
        continue;
      }
      block_scalar_parent_indent = None;
    }

    if trimmed.is_empty() || trimmed.starts_with('#') {
      continue;
    }
    if trimmed == "---" || trimmed == "..." {
      scopes.clear();
      continue;
    }

    // Check leading Tab indentation outside block scalars.
    let leading_ws_len = raw_line
      .bytes()
      .take_while(|&b| b == b' ' || b == b'\t')
      .count();
    if let Some(tab_pos) = raw_line.as_bytes()[..leading_ws_len]
      .iter()
      .position(|&b| b == b'\t')
    {
      out.push(
        Diagnostic::error(
          DiagnosticCode::IrSyntaxHygiene,
          None::<String>,
          format!(
            "YAML indentation contains a Tab (\\t) character at line {line_no}, column {}",
            tab_pos + 1
          ),
          Some("Replace leading Tab characters with 2 spaces (or run `codecard validate --fix`)."),
        )
        .with_location(Some(line_no), Some(tab_pos + 1))
        .with_fixable(true),
      );
      continue;
    }

    let indent = leading_ws_len;
    let rest = &raw_line[indent..];

    // Track multi-line flow structures (`{ ... }` / `[ ... ]`).
    if flow_depth > 0 {
      flow_depth = update_flow_depth(flow_depth, rest);
      continue;
    }

    // Handle YAML sequence items (`- ...` or bare `-`).
    if let Some(after_dash) = strip_yaml_list_marker(rest) {
      // Pop any previous list item's mapping scope deeper than this `-`.
      while scopes.last().is_some_and(|s| s.indent > indent) {
        scopes.pop();
      }
      let after_trimmed = after_dash.trim_start();
      if after_trimmed.is_empty() || after_trimmed.starts_with('#') {
        continue;
      }
      if after_trimmed.starts_with('{') || after_trimmed.starts_with('[') {
        let base_col = raw_line.len().saturating_sub(after_trimmed.len()) + 1;
        let prefix = scopes.last().map(|s| s.prefix.as_str()).unwrap_or("");
        scan_yaml_inline_flow_maps(after_trimmed, line_no, base_col, prefix, out);
        flow_depth = update_flow_depth(0, after_trimmed);
        continue;
      }
      let key_indent = raw_line.len().saturating_sub(after_trimmed.len());
      if let Some((key, value_part)) = parse_yaml_mapping_line(after_trimmed) {
        let parent_prefix = scopes.last().map(|s| s.prefix.clone()).unwrap_or_default();
        let full_prefix = if parent_prefix.is_empty() {
          key.clone()
        } else {
          format!("{parent_prefix}.{key}")
        };
        let mut keys = BTreeMap::new();
        keys.insert(key, line_no);
        scopes.push(YamlMapScope {
          indent: key_indent,
          prefix: full_prefix.clone(),
          keys,
        });
        handle_yaml_value(
          value_part,
          key_indent,
          line_no,
          raw_line,
          &full_prefix,
          &mut block_scalar_parent_indent,
          &mut flow_depth,
          out,
        );
      }
      continue;
    }

    // Regular block mapping line (`key: value`).
    if let Some((key, value_part)) = parse_yaml_mapping_line(rest) {
      while scopes.last().is_some_and(|s| s.indent > indent) {
        scopes.pop();
      }

      // Check top-level unquoted float `version: 0.1`.
      if indent == 0 && key == "version" {
        let val_clean = strip_yaml_inline_comment(value_part).trim();
        if !val_clean.is_empty()
          && !val_clean.starts_with('"')
          && !val_clean.starts_with('\'')
          && val_clean
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '_')
        {
          let val_col = raw_line.find(':').map(|p| p + 2).unwrap_or(indent + 1);
          out.push(
            Diagnostic::warning(
              DiagnosticCode::IrSyntaxHygiene,
              Some("version"),
              format!(
                "Unquoted numeric `version: {val_clean}` is parsed as a float in YAML; quote it as `version: \"{val_clean}\"`"
              ),
              Some(format!(
                "Change `version: {val_clean}` to `version: \"{val_clean}\"` (or run `codecard validate --fix`)."
              )),
            )
            .with_location(Some(line_no), Some(val_col))
            .with_fixable(true),
          );
        }
      }

      let full_path = if scopes.last().is_some_and(|s| s.indent == indent) {
        let parent_prefix = if scopes.len() >= 2 {
          scopes[scopes.len() - 2].prefix.as_str()
        } else {
          ""
        };
        let path = if parent_prefix.is_empty() {
          key.clone()
        } else {
          format!("{parent_prefix}.{key}")
        };
        if let Some(top) = scopes.last_mut() {
          if let Some(&first_line) = top.keys.get(&key) {
            out.push(
              Diagnostic::error(
                DiagnosticCode::DuplicateKey,
                Some(path.clone()),
                format!(
                  "Duplicate YAML key '{key}' (first defined on line {first_line}, repeated on line {line_no})"
                ),
                Some(format!(
                  "Remove or merge the duplicate '{key}' entry at line {line_no}; keep only one definition."
                )),
              )
              .with_location(Some(line_no), Some(indent + 1)),
            );
          } else {
            top.keys.insert(key, line_no);
          }
          top.prefix = path.clone();
        }
        path
      } else {
        let parent_prefix = scopes.last().map(|s| s.prefix.as_str()).unwrap_or("");
        let path = if parent_prefix.is_empty() {
          key.clone()
        } else {
          format!("{parent_prefix}.{key}")
        };
        let mut keys = BTreeMap::new();
        keys.insert(key, line_no);
        scopes.push(YamlMapScope {
          indent,
          prefix: path.clone(),
          keys,
        });
        path
      };

      handle_yaml_value(
        value_part,
        indent,
        line_no,
        raw_line,
        &full_path,
        &mut block_scalar_parent_indent,
        &mut flow_depth,
        out,
      );
    } else if rest.starts_with('{') || rest.starts_with('[') {
      let prefix = scopes.last().map(|s| s.prefix.as_str()).unwrap_or("");
      scan_yaml_inline_flow_maps(rest, line_no, indent + 1, prefix, out);
      flow_depth = update_flow_depth(0, rest);
    }
  }
}

#[allow(clippy::too_many_arguments)]
fn handle_yaml_value(
  value_part: &str,
  key_indent: usize,
  line_no: usize,
  raw_line: &str,
  full_path: &str,
  block_scalar_parent_indent: &mut Option<usize>,
  flow_depth: &mut usize,
  out: &mut Vec<Diagnostic>,
) {
  let clean_val = strip_yaml_inline_comment(value_part).trim();
  if is_yaml_block_scalar_header(clean_val) {
    *block_scalar_parent_indent = Some(key_indent);
    return;
  }
  if clean_val.starts_with('{') || clean_val.starts_with('[') {
    let base_col = raw_line
      .find(clean_val)
      .map(|p| p + 1)
      .unwrap_or(key_indent + 1);
    scan_yaml_inline_flow_maps(clean_val, line_no, base_col, full_path, out);
    *flow_depth = update_flow_depth(0, clean_val);
  }
}

fn strip_yaml_list_marker(s: &str) -> Option<&str> {
  if s == "-" {
    return Some("");
  }
  if let Some(rest) = s.strip_prefix("- ") {
    return Some(rest);
  }
  if let Some(rest) = s.strip_prefix("-\t") {
    return Some(rest);
  }
  None
}

fn is_yaml_block_scalar_header(val: &str) -> bool {
  let mut chars = val.chars();
  let Some(first) = chars.next() else {
    return false;
  };
  if first != '|' && first != '>' {
    return false;
  }
  chars.all(|c| c == '-' || c == '+' || c.is_ascii_digit())
}

fn strip_yaml_inline_comment(s: &str) -> &str {
  let bytes = s.as_bytes();
  let mut in_single = false;
  let mut in_double = false;
  let mut escaped = false;
  for (i, &b) in bytes.iter().enumerate() {
    if in_double {
      if escaped {
        escaped = false;
      } else if b == b'\\' {
        escaped = true;
      } else if b == b'"' {
        in_double = false;
      }
      continue;
    }
    if in_single {
      if b == b'\'' {
        in_single = false;
      }
      continue;
    }
    match b {
      b'"' => in_double = true,
      b'\'' => in_single = true,
      b'#' if i == 0 || bytes[i - 1].is_ascii_whitespace() => return &s[..i],
      _ => {}
    }
  }
  s
}

/// Parses a single YAML mapping line `key: value` outside quotes/flow brackets.
fn parse_yaml_mapping_line(s: &str) -> Option<(String, &str)> {
  let trimmed = s.trim_start();
  if trimmed.is_empty()
    || trimmed.starts_with('#')
    || trimmed.starts_with('{')
    || trimmed.starts_with('[')
  {
    return None;
  }
  let bytes = trimmed.as_bytes();
  if bytes[0] == b'"' || bytes[0] == b'\'' {
    let quote = bytes[0];
    let mut i = 1usize;
    let mut escaped = false;
    while i < bytes.len() {
      let b = bytes[i];
      if quote == b'"' && escaped {
        escaped = false;
      } else if quote == b'"' && b == b'\\' {
        escaped = true;
      } else if b == quote {
        let after_quote = &trimmed[i + 1..];
        let after_ws = after_quote.trim_start_matches([' ', '\t']);
        if let Some(after_colon) = after_ws.strip_prefix(':')
          && (after_colon.is_empty()
            || after_colon.starts_with(' ')
            || after_colon.starts_with('\t'))
        {
          let raw_key = &trimmed[1..i];
          if !raw_key.is_empty() {
            return Some((raw_key.to_string(), after_colon));
          }
        }
        return None;
      }
      i += 1;
    }
    return None;
  }

  for (i, &b) in bytes.iter().enumerate() {
    if b == b':' {
      let next_ok = i + 1 == bytes.len() || bytes[i + 1] == b' ' || bytes[i + 1] == b'\t';
      if next_ok {
        let key = trimmed[..i].trim();
        if !key.is_empty() && !key.contains('#') {
          return Some((key.to_string(), &trimmed[i + 1..]));
        }
      }
    }
  }
  None
}

fn update_flow_depth(mut depth: usize, s: &str) -> usize {
  let clean = strip_yaml_inline_comment(s);
  let bytes = clean.as_bytes();
  let mut in_single = false;
  let mut in_double = false;
  let mut escaped = false;
  for &b in bytes {
    if in_double {
      if escaped {
        escaped = false;
      } else if b == b'\\' {
        escaped = true;
      } else if b == b'"' {
        in_double = false;
      }
      continue;
    }
    if in_single {
      if b == b'\'' {
        in_single = false;
      }
      continue;
    }
    match b {
      b'"' => in_double = true,
      b'\'' => in_single = true,
      b'{' | b'[' => depth += 1,
      b'}' | b']' => depth = depth.saturating_sub(1),
      _ => {}
    }
  }
  depth
}

/// Detects duplicate keys inside single-line YAML inline flow mappings `{ a: 1, a: 2 }`.
fn scan_yaml_inline_flow_maps(
  s: &str,
  line_no: usize,
  base_col: usize,
  prefix: &str,
  out: &mut Vec<Diagnostic>,
) {
  let clean = strip_yaml_inline_comment(s);
  let bytes = clean.as_bytes();
  let mut i = 0usize;
  while i < bytes.len() {
    if bytes[i] == b'{' {
      let mut keys: BTreeMap<String, usize> = BTreeMap::new();
      let mut j = i + 1;
      let mut depth = 0usize;
      let mut in_single = false;
      let mut in_double = false;
      let mut escaped = false;
      let mut entry_start = j;

      while j < bytes.len() {
        let b = bytes[j];
        if in_double {
          if escaped {
            escaped = false;
          } else if b == b'\\' {
            escaped = true;
          } else if b == b'"' {
            in_double = false;
          }
          j += 1;
          continue;
        }
        if in_single {
          if b == b'\'' {
            in_single = false;
          }
          j += 1;
          continue;
        }
        match b {
          b'"' => in_double = true,
          b'\'' => in_single = true,
          b'{' | b'[' => depth += 1,
          b']' => depth = depth.saturating_sub(1),
          b',' if depth == 0 => {
            check_inline_flow_entry(
              &clean[entry_start..j],
              line_no,
              base_col + entry_start,
              prefix,
              &mut keys,
              out,
            );
            entry_start = j + 1;
          }
          b'}' => {
            if depth == 0 {
              check_inline_flow_entry(
                &clean[entry_start..j],
                line_no,
                base_col + entry_start,
                prefix,
                &mut keys,
                out,
              );
              break;
            }
            depth -= 1;
          }
          _ => {}
        }
        j += 1;
      }
      i += 1;
    } else {
      i += 1;
    }
  }
}

fn check_inline_flow_entry(
  entry: &str,
  line_no: usize,
  col_hint: usize,
  prefix: &str,
  keys: &mut BTreeMap<String, usize>,
  out: &mut Vec<Diagnostic>,
) {
  let trimmed = entry.trim();
  if let Some((key, _)) = parse_yaml_mapping_line(trimmed) {
    if let Some(&first_col) = keys.get(&key) {
      let path = if prefix.is_empty() {
        key.clone()
      } else {
        format!("{prefix}.{key}")
      };
      out.push(
        Diagnostic::error(
          DiagnosticCode::DuplicateKey,
          Some(path),
          format!(
            "Duplicate inline YAML key '{key}' on line {line_no} (first at column {first_col}, repeated at column {col_hint})"
          ),
          Some(format!(
            "Remove the duplicate '{key}' key in the inline mapping on line {line_no}."
          )),
        )
        .with_location(Some(line_no), Some(col_hint)),
      );
    } else {
      keys.insert(key, col_hint);
    }
  }
}

/// Zero-dependency recursive-descent JSON scanner that detects duplicate keys in any object
/// with exact 1-based line and column locations.
fn scan_json_duplicate_keys(source: &str, out: &mut Vec<Diagnostic>) {
  scan_json_duplicate_keys_with_line_offset(source, 0, out);
}

fn scan_json_duplicate_keys_with_line_offset(
  source: &str,
  line_offset: usize,
  out: &mut Vec<Diagnostic>,
) {
  let mut scanner = JsonDupScanner {
    bytes: source.as_bytes(),
    pos: 0,
    line: 1 + line_offset,
    col: 1,
    path: Vec::new(),
    out,
  };
  let _ = scanner.parse_value();
}

struct JsonDupScanner<'a> {
  bytes: &'a [u8],
  pos: usize,
  line: usize,
  col: usize,
  path: Vec<String>,
  out: &'a mut Vec<Diagnostic>,
}

impl JsonDupScanner<'_> {
  fn peek(&self) -> Option<u8> {
    self.bytes.get(self.pos).copied()
  }

  fn bump(&mut self) -> Option<u8> {
    let b = self.peek()?;
    self.pos += 1;
    if b == b'\n' {
      self.line += 1;
      self.col = 1;
    } else {
      self.col += 1;
    }
    Some(b)
  }

  fn skip_ws(&mut self) {
    while let Some(b) = self.peek() {
      if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
        let _ = self.bump();
      } else {
        break;
      }
    }
  }

  fn parse_value(&mut self) -> Option<()> {
    self.skip_ws();
    match self.peek()? {
      b'{' => self.parse_object(),
      b'[' => self.parse_array(),
      b'"' => self.parse_string().map(|_| ()),
      b'-' | b'0'..=b'9' => {
        while let Some(b) = self.peek() {
          if b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E') {
            let _ = self.bump();
          } else {
            break;
          }
        }
        Some(())
      }
      b't' | b'f' | b'n' => {
        while let Some(b) = self.peek() {
          if b.is_ascii_alphabetic() {
            let _ = self.bump();
          } else {
            break;
          }
        }
        Some(())
      }
      _ => None,
    }
  }

  fn parse_string(&mut self) -> Option<String> {
    if self.bump()? != b'"' {
      return None;
    }
    let mut s = String::new();
    while let Some(b) = self.bump() {
      match b {
        b'"' => return Some(s),
        b'\\' => {
          let esc = self.bump()?;
          match esc {
            b'"' => s.push('"'),
            b'\\' => s.push('\\'),
            b'/' => s.push('/'),
            b'b' => s.push('\u{0008}'),
            b'f' => s.push('\u{000c}'),
            b'n' => s.push('\n'),
            b'r' => s.push('\r'),
            b't' => s.push('\t'),
            b'u' => {
              let mut hex = [0u8; 4];
              for slot in &mut hex {
                *slot = self.bump()?;
              }
              if let Ok(hex_str) = std::str::from_utf8(&hex)
                && let Ok(code) = u32::from_str_radix(hex_str, 16)
                && let Some(ch) = char::from_u32(code)
              {
                s.push(ch);
              }
            }
            other => s.push(char::from(other)),
          }
        }
        other => s.push(char::from(other)),
      }
    }
    None
  }

  fn parse_object(&mut self) -> Option<()> {
    if self.bump()? != b'{' {
      return None;
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    self.skip_ws();
    if self.peek() == Some(b'}') {
      let _ = self.bump();
      return Some(());
    }
    loop {
      self.skip_ws();
      let key_line = self.line;
      let key_col = self.col;
      let key = self.parse_string()?;
      self.path.push(key.clone());
      if let Some(&first_line) = seen.get(&key) {
        let full_path = self.path.join(".");
        self.out.push(
          Diagnostic::error(
            DiagnosticCode::DuplicateKey,
            Some(full_path),
            format!(
              "Duplicate JSON key '{key}' (first defined on line {first_line}, repeated on line {key_line})"
            ),
            Some(format!(
              "Remove or merge the duplicate '{key}' entry at line {key_line}; keep only one definition."
            )),
          )
          .with_location(Some(key_line), Some(key_col)),
        );
      } else {
        seen.insert(key, key_line);
      }

      self.skip_ws();
      if self.bump()? != b':' {
        self.path.pop();
        return None;
      }
      self.parse_value()?;
      self.path.pop();
      self.skip_ws();
      match self.peek()? {
        b',' => {
          let _ = self.bump();
        }
        b'}' => {
          let _ = self.bump();
          return Some(());
        }
        _ => return None,
      }
    }
  }

  fn parse_array(&mut self) -> Option<()> {
    if self.bump()? != b'[' {
      return None;
    }
    self.skip_ws();
    if self.peek() == Some(b']') {
      let _ = self.bump();
      return Some(());
    }
    let mut idx = 0usize;
    loop {
      self.path.push(format!("[{idx}]"));
      self.parse_value()?;
      self.path.pop();
      idx += 1;
      self.skip_ws();
      match self.peek()? {
        b',' => {
          let _ = self.bump();
        }
        b']' => {
          let _ = self.bump();
          return Some(());
        }
        _ => return None,
      }
    }
  }
}

/// Applies safe, lossless raw-text hygiene fixes before YAML/JSON parsing:
/// 1. Strips stray opening/closing Markdown code fences (```` ```yaml ```` / ```` ``` ````)
/// 2. Converts leading Tab (`\t`) indentation on YAML structural lines to 2 spaces
///    (preserving Tabs inside `code: |` / `>` block scalars)
/// 3. Quotes unquoted top-level numeric `version: 1.0` / `0.1` -> `version: "1.0"` / `"0.1"`
#[must_use]
pub fn fix_ir_source_hygiene(source: &str) -> (String, Vec<crate::lint::FixAction>) {
  let has_trailing_nl = source.ends_with('\n');
  let clean = source.strip_prefix('\u{feff}').unwrap_or(source);
  let mut lines: Vec<String> = clean.lines().map(ToOwned::to_owned).collect();
  let mut actions = Vec::new();

  // 1. Strip stray opening/closing Markdown code fences.
  let first_idx = lines.iter().position(|l| !l.trim().is_empty());
  let mut stripped_open = false;
  if let Some(idx) = first_idx
    && lines[idx].trim_start().starts_with("```")
  {
    lines.remove(idx);
    stripped_open = true;
    actions.push(crate::lint::FixAction {
      code: DiagnosticCode::IrSyntaxHygiene,
      path: format!("line {}", idx + 1),
      description: "Stripped stray opening Markdown code fence (```)".to_string(),
    });
  }
  if let Some(last_idx) = lines.iter().rposition(|l| !l.trim().is_empty()) {
    let line = &lines[last_idx];
    let col0_fence = line.starts_with("```") && line.trim() == "```";
    if col0_fence || (stripped_open && line.trim() == "```") {
      lines.remove(last_idx);
      actions.push(crate::lint::FixAction {
        code: DiagnosticCode::IrSyntaxHygiene,
        path: format!("line {}", last_idx + 1),
        description: "Stripped stray closing Markdown code fence (```)".to_string(),
      });
    }
  }

  let joined_probe = lines.join("\n");
  if detect_ir_format(&joined_probe) == IrFormat::Yaml {
    let mut block_scalar_parent_indent: Option<usize> = None;
    let mut flow_depth: usize = 0;
    let mut tab_lines_fixed = 0usize;

    for line in &mut lines {
      let trimmed = line.trim();
      if let Some(parent_indent) = block_scalar_parent_indent {
        if trimmed.is_empty() {
          continue;
        }
        let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
        if leading_spaces > parent_indent {
          continue;
        }
        block_scalar_parent_indent = None;
      }
      if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "---" || trimmed == "..." {
        continue;
      }

      // 2. Replace leading Tabs outside block scalars with 2 spaces per Tab.
      let leading_ws_len = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
      if line.as_bytes()[..leading_ws_len].contains(&b'\t') {
        let fixed_ws = line[..leading_ws_len].replace('\t', "  ");
        *line = format!("{fixed_ws}{}", &line[leading_ws_len..]);
        tab_lines_fixed += 1;
      }

      let indent = line.bytes().take_while(|&b| b == b' ').count();
      let rest = &line[indent..];
      if flow_depth > 0 {
        flow_depth = update_flow_depth(flow_depth, rest);
        continue;
      }

      // 3. Quote unquoted top-level numeric `version: 0.1` -> `version: "0.1"` and track block scalars at any indent.
      if let Some((key, val_part)) = parse_yaml_mapping_line(rest) {
        if indent == 0 && key == "version" {
          let comment_split = strip_yaml_inline_comment(val_part);
          let val_clean = comment_split.trim();
          if !val_clean.is_empty()
            && !val_clean.starts_with('"')
            && !val_clean.starts_with('\'')
            && val_clean
              .chars()
              .all(|c| c.is_ascii_digit() || c == '.' || c == '_')
          {
            let val_owned = val_clean.to_string();
            let trailing_comment = val_part[comment_split.len()..].trim_start().to_string();
            let new_line = if trailing_comment.is_empty() {
              format!("version: \"{val_owned}\"")
            } else {
              format!("version: \"{val_owned}\" {trailing_comment}")
            };
            *line = new_line;
            actions.push(crate::lint::FixAction {
              code: DiagnosticCode::IrSyntaxHygiene,
              path: "version".to_string(),
              description: format!(
                "Quoted numeric YAML `version: {val_owned}` as `version: \"{val_owned}\"`"
              ),
            });
            continue;
          }
        }
        let clean_val = strip_yaml_inline_comment(val_part).trim();
        if is_yaml_block_scalar_header(clean_val) {
          block_scalar_parent_indent = Some(indent);
        } else if clean_val.starts_with('{') || clean_val.starts_with('[') {
          flow_depth = update_flow_depth(0, clean_val);
        }
      } else if let Some(after_dash) = strip_yaml_list_marker(rest) {
        let after_trimmed = after_dash.trim_start();
        let key_indent = line.len().saturating_sub(after_trimmed.len());
        if let Some((_, val_part)) = parse_yaml_mapping_line(after_trimmed) {
          let clean_val = strip_yaml_inline_comment(val_part).trim();
          if is_yaml_block_scalar_header(clean_val) {
            block_scalar_parent_indent = Some(key_indent);
          } else if clean_val.starts_with('{') || clean_val.starts_with('[') {
            flow_depth = update_flow_depth(0, clean_val);
          }
        } else if after_trimmed.starts_with('{') || after_trimmed.starts_with('[') {
          flow_depth = update_flow_depth(0, after_trimmed);
        }
      } else if rest.starts_with('{') || rest.starts_with('[') {
        flow_depth = update_flow_depth(0, rest);
      }
    }

    if tab_lines_fixed > 0 {
      actions.push(crate::lint::FixAction {
        code: DiagnosticCode::IrSyntaxHygiene,
        path: "yaml".to_string(),
        description: format!(
          "Replaced leading Tab indentation with 2 spaces on {tab_lines_fixed} YAML line(s)"
        ),
      });
    }
  }

  let mut out = lines.join("\n");
  if has_trailing_nl && !out.is_empty() {
    out.push('\n');
  }
  (out, actions)
}
