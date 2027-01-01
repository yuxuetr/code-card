//! Strict validation command (`codecard validate`), recursive directory discovery,
//! ground-truth `--source-root` verification (`SOURCE_MISMATCH`), and `--explain <CODE>`.

use std::fs;
use std::path::{Component, Path, PathBuf};

use clap::Args;
use codecard_core::diagnostics::{
  Diagnostic, DiagnosticCode, DiagnosticSeverity, ValidationReport, all_diagnostic_codes,
  explain_diagnostic_code,
};
use codecard_core::ir::{Card, Document};
use codecard_core::lint::{
  FixAction, fix_document, fix_source_hygiene, validate_document_with_options,
  verify_document_render,
};
use codecard_core::text::TextEngine;
use codecard_core::{IrFormat, detect_ir_format};
use serde_json::json;

use crate::{ThemePolicy, format_report_human, load_and_bind_external_timeline, read_input};

#[derive(Debug, Args)]
pub(crate) struct ValidateArgs {
  /// One or more `.codecard.yaml` / `.codecard.json` files, directories (with `--recursive`), or `-` for stdin.
  pub inputs: Vec<PathBuf>,
  /// Recursively discover and validate all `*.codecard.*` / `*.codecard` files inside directory inputs.
  #[arg(short, long)]
  pub recursive: bool,
  /// Render every step (and sequence transition midpoints) to SVG and audit pure-vector invariants (`NaN`, duplicate `id`, `viewBox`, zero `<foreignObject>`).
  #[arg(long)]
  pub verify_render: bool,
  /// Repository root directory for ground-truth source verification (`SOURCE_MISMATCH` if card code/line_start diverges from real files).
  #[arg(long)]
  pub source_root: Option<PathBuf>,
  /// Print detailed definition, AI failure pattern, and repair steps for a diagnostic code (or `all`).
  #[arg(long, value_name = "CODE")]
  pub explain: Option<String>,
  /// Optional `.srt` subtitle file to bind and validate against `sequence` steps.
  #[arg(long)]
  pub srt: Option<PathBuf>,
  /// Optional TTS/ASR word or segment timestamp JSON to bind and validate against `sequence` steps.
  #[arg(long)]
  pub tts_json: Option<PathBuf>,
  /// Treat warnings as errors (exit non-zero if any warning exists).
  #[arg(long)]
  pub strict: bool,
  /// Apply safe lossless auto-fixes (stray Markdown fences, YAML Tabs, unquoted `version`, dead cover fields, orphan overrides, overflow wrapping, collisions).
  #[arg(long)]
  pub fix: bool,
  /// Output structured machine-readable JSON report.
  #[arg(long)]
  pub json: bool,
}

pub(crate) fn run_validate(
  args: ValidateArgs,
  policy: ThemePolicy,
  engine: &mut TextEngine,
) -> Result<Option<String>, String> {
  if let Some(ref code_query) = args.explain {
    return run_explain(code_query, args.json);
  }

  if args.inputs.is_empty() {
    return Err(
      "missing input path(s); pass one or more `.codecard.*` files, a directory with `--recursive`, `-` for stdin, or `--explain <CODE>`"
        .to_string(),
    );
  }

  let files = discover_ir_files(&args.inputs, args.recursive)?;
  if files.is_empty() {
    return Err("no `.codecard.*` / `.codecard` files found in the specified path(s)".to_string());
  }

  let is_batch = files.len() > 1 || args.recursive || args.inputs.iter().any(|p| p.is_dir());

  if !is_batch {
    let input = &files[0];
    let (report, _actions) = validate_one_file(input, &args, policy, engine)?;
    let passed = if args.strict {
      report.is_strict_ok()
    } else {
      report.ok
    };
    let rendered = if args.json {
      serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    } else {
      format_report_human(&report)
    };
    return if passed {
      Ok(Some(rendered))
    } else {
      Err(rendered)
    };
  }

  // Batch / directory validation mode.
  let mut file_results = Vec::with_capacity(files.len());
  let mut total_errors = 0usize;
  let mut total_warnings = 0usize;
  let mut passed_count = 0usize;
  let mut failed_count = 0usize;
  let mut human_lines = Vec::new();

  for path in &files {
    let (report, actions) = validate_one_file(path, &args, policy, engine)?;
    let passed = if args.strict {
      report.is_strict_ok()
    } else {
      report.ok
    };
    total_errors += report.error_count;
    total_warnings += report.warning_count;
    if passed {
      passed_count += 1;
    } else {
      failed_count += 1;
    }

    if !args.json {
      let badge = if passed { "PASS" } else { "FAIL" };
      human_lines.push(format!("[{badge}] {} — {}", path.display(), report.summary));
      if !passed {
        for diag in &report.diagnostics {
          let loc = diag
            .line
            .map(|l| format!(" (line {l})"))
            .unwrap_or_default();
          let field = diag
            .path
            .as_deref()
            .map(|p| format!(" [{p}]"))
            .unwrap_or_default();
          human_lines.push(format!(
            "  - {:?} {}{field}{loc}: {}",
            diag.severity, diag.code, diag.message
          ));
          if let Some(ref hint) = diag.suggestion {
            human_lines.push(format!("    hint: {hint}"));
          }
        }
      }
    }

    file_results.push(json!({
      "path": path.display().to_string(),
      "ok": passed,
      "error_count": report.error_count,
      "warning_count": report.warning_count,
      "summary": report.summary,
      "fixed_actions": actions.len(),
      "diagnostics": report.diagnostics,
    }));
  }

  let all_passed = failed_count == 0;
  let rendered = if args.json {
    serde_json::to_string_pretty(&json!({
      "ok": all_passed,
      "strict": args.strict,
      "verify_render": args.verify_render,
      "files_checked": files.len(),
      "files_passed": passed_count,
      "files_failed": failed_count,
      "total_errors": total_errors,
      "total_warnings": total_warnings,
      "files": file_results,
    }))
    .map_err(|e| e.to_string())?
  } else {
    human_lines.push(format!(
      "Validated {} file(s): {} passed, {} failed ({} error(s), {} warning(s))",
      files.len(),
      passed_count,
      failed_count,
      total_errors,
      total_warnings
    ));
    human_lines.join("\n")
  };

  if all_passed {
    Ok(Some(rendered))
  } else {
    Err(rendered)
  }
}

fn validate_one_file(
  input: &Path,
  args: &ValidateArgs,
  policy: ThemePolicy,
  engine: &mut TextEngine,
) -> Result<(ValidationReport, Vec<FixAction>), String> {
  let raw = read_input(input)?;
  let (working_raw, hygiene_actions) = if args.fix {
    fix_source_hygiene(&raw)
  } else {
    (raw.clone(), Vec::new())
  };

  let prescan_warnings: Vec<Diagnostic> = codecard_core::ir::prescan_ir_source(&working_raw)
    .into_iter()
    .filter(|d| d.severity == DiagnosticSeverity::Warning)
    .collect();

  let mut doc = match Document::parse_with_diagnostics(&working_raw) {
    Ok(mut d) => {
      policy.apply(&mut d, &working_raw);
      d
    }
    Err(report) => {
      if args.fix && !hygiene_actions.is_empty() && input != Path::new("-") {
        fs::write(input, &working_raw).map_err(|e| {
          format!(
            "failed to write hygiene-fixed IR '{}': {e}",
            input.display()
          )
        })?;
      }
      return Ok((report, hygiene_actions));
    }
  };

  let mut all_actions = hygiene_actions;
  let mut report = if args.fix {
    let fixed = fix_document(&mut doc, engine);
    all_actions.extend(fixed.actions);
    if !all_actions.is_empty() && input != Path::new("-") {
      let serialized = match detect_ir_format(&working_raw) {
        IrFormat::Json => doc.to_json_pretty().map_err(|e| e.to_string())?,
        IrFormat::Yaml => doc.to_yaml().map_err(|e| e.to_string())?,
      };
      fs::write(input, serialized)
        .map_err(|e| format!("failed to write fixed IR '{}': {e}", input.display()))?;
    }
    if args.verify_render
      && !fixed
        .report
        .diagnostics
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error)
    {
      let mut diags = fixed.report.diagnostics;
      diags.extend(verify_document_render(&doc, engine));
      ValidationReport::from_diagnostics(diags)
    } else {
      fixed.report
    }
  } else {
    validate_document_with_options(&doc, engine, args.verify_render)
  };

  let mut extra = Vec::new();
  if !args.fix {
    extra.extend(prescan_warnings);
  }
  extra.extend(report.diagnostics);

  if args.srt.is_some() || args.tts_json.is_some() {
    match load_and_bind_external_timeline(&doc, args.srt.as_deref(), args.tts_json.as_deref()) {
      Ok(schedule) => extra.extend(schedule.diagnostics),
      Err(err_diag) => extra.push(err_diag),
    }
  }

  if let Some(ref root) = args.source_root {
    extra.extend(verify_document_against_source_root(&doc, root));
  }

  report = ValidationReport::from_diagnostics(extra);
  Ok((report, all_actions))
}

fn run_explain(code_query: &str, as_json: bool) -> Result<Option<String>, String> {
  if code_query.trim().eq_ignore_ascii_case("all") {
    let all = all_diagnostic_codes();
    if as_json {
      return Ok(Some(
        serde_json::to_string_pretty(&json!({
          "ok": true,
          "count": all.len(),
          "codes": all,
        }))
        .map_err(|e| e.to_string())?,
      ));
    }
    let mut out = vec![format!(
      "CodeCard Standard Diagnostic Codes ({} total):\n",
      all.len()
    )];
    for info in all {
      let fix_tag = if info.fixable { " [--fix]" } else { "" };
      out.push(format!(
        "{:<26} ({:<13}){fix_tag}\n  Summary: {}\n  Fix:     {}",
        info.code, info.default_severity, info.summary, info.how_to_fix
      ));
    }
    return Ok(Some(out.join("\n")));
  }

  let Some(info) = explain_diagnostic_code(code_query) else {
    let available = all_diagnostic_codes()
      .iter()
      .map(|i| i.code)
      .collect::<Vec<_>>()
      .join(", ");
    return Err(format!(
      "unknown diagnostic code '{code_query}'. Available codes: {available}"
    ));
  };

  if as_json {
    return Ok(Some(
      serde_json::to_string_pretty(&json!({
        "ok": true,
        "diagnostic": info,
      }))
      .map_err(|e| e.to_string())?,
    ));
  }

  Ok(Some(format!(
    "{}\n  Default severity : {}\n  Auto-fix (--fix) : {}\n  Summary          : {}\n  Common AI error  : {}\n  How to fix       : {}",
    info.code,
    info.default_severity,
    if info.fixable { "yes" } else { "no" },
    info.summary,
    info.ai_failure_pattern,
    info.how_to_fix,
  )))
}

/// Discovers `.codecard.yaml`, `.codecard.yml`, `.codecard.json`, and `.codecard` files
/// from explicit paths and (when `recursive` is true) nested directories.
pub(crate) fn discover_ir_files(
  inputs: &[PathBuf],
  recursive: bool,
) -> Result<Vec<PathBuf>, String> {
  let mut out = Vec::new();
  for path in inputs {
    if path == Path::new("-") {
      out.push(path.clone());
      continue;
    }
    if path.is_dir() {
      collect_dir_ir_files(path, recursive, &mut out)?;
    } else {
      out.push(path.clone());
    }
  }
  out.sort();
  out.dedup();
  Ok(out)
}

fn collect_dir_ir_files(dir: &Path, recursive: bool, out: &mut Vec<PathBuf>) -> Result<(), String> {
  let entries =
    fs::read_dir(dir).map_err(|e| format!("failed to read directory '{}': {e}", dir.display()))?;
  let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
  paths.sort();

  for p in paths {
    if p.is_dir() {
      if recursive {
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if matches!(name, ".git" | "target" | "node_modules" | "_site") {
          continue;
        }
        collect_dir_ir_files(&p, true, out)?;
      }
    } else if p.is_file() && is_codecard_ir_file(&p) {
      out.push(p);
    }
  }
  Ok(())
}

fn is_codecard_ir_file(path: &Path) -> bool {
  let name = path
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or("")
    .to_ascii_lowercase();
  name.ends_with(".codecard.yaml")
    || name.ends_with(".codecard.yml")
    || name.ends_with(".codecard.json")
    || name.ends_with(".codecard")
}

/// Verifies every code snippet with a declared `filename` against real files under
/// `source_root`, emitting `SOURCE_MISMATCH` if the file is missing, `line_start` drifted,
/// or snippet lines were tampered/hallucinated.
pub(crate) fn verify_document_against_source_root(
  doc: &Document,
  source_root: &Path,
) -> Vec<Diagnostic> {
  let mut out = Vec::new();
  let mut blocks: Vec<(String, Option<&str>, u32, &str)> = Vec::new();

  match &doc.card {
    Card::Single(c) => blocks.push((
      "card".to_string(),
      c.filename.as_deref(),
      c.line_start,
      &c.code,
    )),
    Card::Split(s) => {
      blocks.push((
        "card.left".to_string(),
        s.left.filename.as_deref(),
        s.left.line_start,
        &s.left.code,
      ));
      blocks.push((
        "card.right".to_string(),
        s.right.filename.as_deref(),
        s.right.line_start,
        &s.right.code,
      ));
    }
    Card::Diff(d) => {
      if let Some(after) = d.after.as_deref() {
        blocks.push((
          "card.after".to_string(),
          d.filename.as_deref(),
          d.line_start,
          after,
        ));
      }
    }
    Card::Sequence(seq) => {
      for (idx, step) in seq.steps.iter().enumerate() {
        if step.cover.is_some() {
          continue;
        }
        if let Some(code) = step.code.as_deref() {
          blocks.push((
            format!("card.steps[{idx}]"),
            seq.resolved_filename(idx),
            seq.line_start,
            code,
          ));
        }
      }
    }
  }

  for (path_prefix, filename_opt, line_start, code) in blocks {
    let Some(filename) = filename_opt.map(str::trim).filter(|s| !s.is_empty()) else {
      continue;
    };
    let rel = Path::new(filename);
    if rel.is_absolute()
      || rel.components().any(|c| {
        matches!(
          c,
          Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
      })
    {
      out.push(Diagnostic::error(
        DiagnosticCode::SourceMismatch,
        Some(format!("{path_prefix}.filename")),
        format!(
          "Unsafe relative source filename '{filename}' cannot be verified under `--source-root`"
        ),
        Some("Use a clean repository-relative path like `src/main.rs`."),
      ));
      continue;
    }

    let real_path = source_root.join(rel);
    let real_raw = match fs::read_to_string(&real_path) {
      Ok(raw) => raw,
      Err(_) => {
        out.push(Diagnostic::error(
          DiagnosticCode::SourceMismatch,
          Some(format!("{path_prefix}.filename")),
          format!(
            "Referenced source file '{filename}' does not exist under source root '{}'",
            source_root.display()
          ),
          Some(format!(
            "Verify `{filename}` exists under `--source-root`, or re-extract with `codecard from-file`."
          )),
        ));
        continue;
      }
    };

    let card_lines = normalize_lines(code);
    if card_lines.is_empty() {
      continue;
    }
    let real_lines = normalize_lines(&real_raw);
    let dedented_card = dedent_lines(&card_lines);

    let start_1 = line_start.max(1) as usize;
    let start_0 = start_1 - 1;
    let end_0 = start_0 + card_lines.len();

    let exact_at_declared =
      end_0 <= real_lines.len() && dedent_lines(&real_lines[start_0..end_0]) == dedented_card;
    if exact_at_declared {
      continue;
    }

    // Search the real file to distinguish `line_start` drift from tampered/hallucinated lines.
    let mut found_at: Option<usize> = None;
    if card_lines.len() <= real_lines.len() {
      for idx in 0..=(real_lines.len() - card_lines.len()) {
        if dedent_lines(&real_lines[idx..idx + card_lines.len()]) == dedented_card {
          found_at = Some(idx + 1);
          break;
        }
      }
    }

    if let Some(actual_line) = found_at {
      let actual_end = actual_line + card_lines.len() - 1;
      out.push(Diagnostic::error(
        DiagnosticCode::SourceMismatch,
        Some(format!("{path_prefix}.line_start")),
        format!(
          "Code snippet matches '{filename}' at L{actual_line}..=L{actual_end}, not declared `line_start: {start_1}`"
        ),
        Some(format!(
          "Update `line_start: {actual_line}` or re-extract via `codecard from-file {filename} --lines {actual_line}..={actual_end}`."
        )),
      ));
    } else {
      let declared_end = start_1 + card_lines.len() - 1;
      let detail = if end_0 <= real_lines.len() {
        let real_slice = dedent_lines(&real_lines[start_0..end_0]);
        dedented_card
          .iter()
          .zip(real_slice.iter())
          .enumerate()
          .find(|(_, (a, b))| a != b)
          .map(|(offset, (got, exp))| {
            format!(
              " (first diff at L{}: card has '{}', file has '{}')",
              start_1 + offset,
              got.trim(),
              exp.trim()
            )
          })
          .unwrap_or_default()
      } else {
        format!(
          " (card spans L{start_1}..=L{declared_end}, but '{filename}' only has {} lines)",
          real_lines.len()
        )
      };
      out.push(Diagnostic::error(
        DiagnosticCode::SourceMismatch,
        Some(format!("{path_prefix}.code")),
        format!("Code snippet does not match real source file '{filename}'{detail}"),
        Some(format!(
          "Re-extract verbatim code via `codecard from-file {filename} --lines {start_1}..={declared_end}`."
        )),
      ));
    }
  }

  out
}

fn normalize_lines(text: &str) -> Vec<String> {
  let trimmed = text.strip_suffix('\n').unwrap_or(text);
  let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
  if trimmed.is_empty() {
    return Vec::new();
  }
  trimmed
    .split('\n')
    .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
    .collect()
}

fn dedent_lines(lines: &[String]) -> Vec<String> {
  let min_indent = lines
    .iter()
    .filter(|l| !l.trim().is_empty())
    .map(|l| l.bytes().take_while(|&b| b == b' ' || b == b'\t').count())
    .min()
    .unwrap_or(0);
  lines
    .iter()
    .map(|l| {
      if l.trim().is_empty() {
        String::new()
      } else if l.len() >= min_indent {
        l[min_indent..].trim_end().to_string()
      } else {
        l.trim_end().to_string()
      }
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{Cli, run};
  use clap::Parser;

  #[test]
  fn cli_validate_supports_recursive_verify_render_source_root_and_explain() {
    let tmp = std::env::temp_dir().join(format!("codecard-cli-val-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(tmp.join("src")).expect("mkdir src");
    fs::create_dir_all(tmp.join("cards/nested")).expect("mkdir cards");

    // Real source file under source_root.
    fs::write(
      tmp.join("src/worker.rs"),
      "pub fn init() {}\n\npub fn run_job(x: i32) -> i32 {\n  let doubled = x * 2;\n  doubled + 1\n}\n",
    )
    .expect("write src");

    // 1. Clean card matching real file at line_start: 3 (dedented!).
    let good_card = tmp.join("cards/nested/good.codecard.yaml");
    fs::write(
      &good_card,
      r#"version: "0.1"
meta:
  slug: "worker-job"
  title: "Run Job"
card:
  kind: "single"
  filename: "src/worker.rs"
  language: "rust"
  line_start: 3
  code: |
    pub fn run_job(x: i32) -> i32 {
      let doubled = x * 2;
      doubled + 1
    }
"#,
    )
    .expect("write good card");

    // Green: --recursive --strict --verify-render --source-root --json passes cleanly!
    let cli_ok = Cli::try_parse_from([
      "codecard",
      "validate",
      tmp.join("cards").to_str().expect("utf8"),
      "--recursive",
      "--strict",
      "--verify-render",
      "--source-root",
      tmp.to_str().expect("utf8"),
      "--json",
    ])
    .expect("parse ok");
    let out_ok = run(cli_ok).expect("must pass").expect("json out");
    let val_ok: serde_json::Value = serde_json::from_str(&out_ok).expect("json");
    assert_eq!(val_ok["ok"], true);
    assert_eq!(val_ok["files_checked"], 1);
    assert_eq!(val_ok["files_passed"], 1);

    // 2. Red: tampered line in card triggers SOURCE_MISMATCH!
    let bad_card = tmp.join("cards/nested/tampered.codecard.yaml");
    fs::write(
      &bad_card,
      r#"version: "0.1"
meta:
  slug: "worker-tampered"
  title: "Tampered"
card:
  kind: "single"
  filename: "src/worker.rs"
  language: "rust"
  line_start: 3
  code: |
    pub fn run_job(x: i32) -> i32 {
      let doubled = x * 999;
      doubled + 1
    }
"#,
    )
    .expect("write bad card");

    let cli_bad = Cli::try_parse_from([
      "codecard",
      "validate",
      bad_card.to_str().expect("utf8"),
      "--source-root",
      tmp.to_str().expect("utf8"),
      "--json",
    ])
    .expect("parse bad");
    let err_out = run(cli_bad).expect_err("tampered code must fail SOURCE_MISMATCH");
    assert!(
      err_out.contains("SOURCE_MISMATCH"),
      "expected SOURCE_MISMATCH, got:\n{err_out}"
    );

    // 3. Red: line_start drift triggers SOURCE_MISMATCH pointing to actual L3!
    let drift_card = tmp.join("cards/nested/drift.codecard.yaml");
    fs::write(
      &drift_card,
      r#"version: "0.1"
meta:
  slug: "worker-drift"
  title: "Drifted Line Start"
card:
  kind: "single"
  filename: "src/worker.rs"
  language: "rust"
  line_start: 1
  code: |
    pub fn run_job(x: i32) -> i32 {
      let doubled = x * 2;
      doubled + 1
    }
"#,
    )
    .expect("write drift card");
    let cli_drift = Cli::try_parse_from([
      "codecard",
      "validate",
      drift_card.to_str().expect("utf8"),
      "--source-root",
      tmp.to_str().expect("utf8"),
      "--json",
    ])
    .expect("parse drift");
    let drift_err = run(cli_drift).expect_err("line drift must fail SOURCE_MISMATCH");
    assert!(drift_err.contains("SOURCE_MISMATCH") && drift_err.contains("L3"));

    // 4. --explain works for single code and `all` in both text and JSON.
    let cli_exp = Cli::try_parse_from([
      "codecard",
      "validate",
      "--explain",
      "AMBIGUOUS_ANCHOR",
      "--json",
    ])
    .expect("parse explain");
    let exp_out = run(cli_exp).expect("explain ok").expect("json");
    assert!(exp_out.contains("AMBIGUOUS_ANCHOR") && exp_out.contains("occurrence"));

    let cli_exp_all =
      Cli::try_parse_from(["codecard", "validate", "--explain", "all"]).expect("parse explain all");
    let exp_all = run(cli_exp_all).expect("explain all ok").expect("text");
    assert!(exp_all.contains("SOURCE_MISMATCH") && exp_all.contains("DUPLICATE_KEY"));

    // 5. --fix repairs fenced + unquoted version + leading YAML Tab in-place!
    let messy = tmp.join("cards/messy.codecard.yaml");
    fs::write(
      &messy,
      "```yaml\nversion: 0.1\nmeta:\n\tslug: \"healed\"\n  title: \"Healed\"\ncard:\n  kind: \"single\"\n  language: \"rust\"\n  code: |\n    fn main() {}\n```\n",
    )
    .expect("write messy");
    let cli_fix = Cli::try_parse_from([
      "codecard",
      "validate",
      messy.to_str().expect("utf8"),
      "--fix",
      "--strict",
      "--verify-render",
      "--json",
    ])
    .expect("parse fix");
    let fix_out = run(cli_fix).expect("fix must heal messy IR").expect("json");
    let fix_val: serde_json::Value = serde_json::from_str(&fix_out).expect("json");
    assert_eq!(fix_val["ok"], true);
    assert_eq!(fix_val["warning_count"], 0);

    let _ = fs::remove_dir_all(&tmp);
  }
}
