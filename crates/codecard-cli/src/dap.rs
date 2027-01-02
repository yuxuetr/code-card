//! Pure-Rust standard stdio Debug Adapter Protocol (DAP) trace recorder.
//!
//! Speaks standard `Content-Length: <bytes>\r\n\r\n<UTF-8 JSON>` DAP frames over a
//! spawned adapter's stdin/stdout with zero extra crates. Compatible with standard
//! adapters such as Go (`dlv dap`), Rust / C / C++ (`lldb-dap`), and Python
//! (`python3 -m debugpy.adapter`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use codecard_core::source::infer_language_from_path;
use serde_json::{Map, Value, json};

const DAP_RECV_TIMEOUT: Duration = Duration::from_secs(10);
const DAP_MAX_EVENTS: usize = 4000;
const TONES: [&str; 4] = ["info", "accent", "warning", "success"];

/// Options for recording an execution trace through any standard stdio DAP adapter.
pub(crate) struct DapRecordOptions {
  pub script: PathBuf,
  pub dap_cmd: String,
  pub dap_program: Option<PathBuf>,
  pub dap_launch_json: Option<String>,
  pub fn_name: Option<String>,
  pub args: Option<String>,
  pub watch: Vec<String>,
  pub visuals: Vec<String>,
  pub title: Option<String>,
}

#[derive(Debug, Clone)]
struct VisualBinding {
  kind: String,
  var_name: String,
  ptrs: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct FrameSnapshot {
  scalars: BTreeMap<String, String>,
  raw_nums: BTreeMap<String, i64>,
  visuals: Vec<Value>,
}

/// Splits a command string into argv tokens supporting single and double quotes.
pub(crate) fn split_command_line(raw: &str) -> Result<Vec<String>, String> {
  let mut parts = Vec::new();
  let mut current = String::new();
  let mut in_single = false;
  let mut in_double = false;
  let mut escaped = false;
  let mut has_token = false;

  for ch in raw.chars() {
    if escaped {
      current.push(ch);
      escaped = false;
      has_token = true;
      continue;
    }
    if in_single {
      if ch == '\'' {
        in_single = false;
      } else {
        current.push(ch);
      }
      continue;
    }
    if in_double {
      if ch == '\\' {
        escaped = true;
      } else if ch == '"' {
        in_double = false;
      } else {
        current.push(ch);
      }
      continue;
    }
    match ch {
      '\\' => {
        escaped = true;
        has_token = true;
      }
      '\'' => {
        in_single = true;
        has_token = true;
      }
      '"' => {
        in_double = true;
        has_token = true;
      }
      c if c.is_whitespace() => {
        if has_token {
          parts.push(std::mem::take(&mut current));
          has_token = false;
        }
      }
      other => {
        current.push(other);
        has_token = true;
      }
    }
  }

  if in_single || in_double {
    return Err(format!("unterminated quote in `--dap-cmd`: {raw}"));
  }
  if has_token {
    parts.push(current);
  }
  if parts.is_empty() {
    return Err("`--dap-cmd` must specify a DAP adapter executable".to_string());
  }
  Ok(parts)
}

/// Encodes and writes one standard DAP `Content-Length` framed JSON message.
pub(crate) fn write_dap_message<W: Write>(writer: &mut W, msg: &Value) -> Result<(), String> {
  let payload = serde_json::to_vec(msg).map_err(|e| format!("failed to encode DAP JSON: {e}"))?;
  let header = format!("Content-Length: {}\r\n\r\n", payload.len());
  writer
    .write_all(header.as_bytes())
    .and_then(|_| writer.write_all(&payload))
    .and_then(|_| writer.flush())
    .map_err(|e| format!("failed to write DAP message: {e}"))
}

/// Reads one standard DAP `Content-Length` framed JSON message.
/// Returns `Ok(None)` on clean EOF between messages.
pub(crate) fn read_dap_message<R: BufRead>(reader: &mut R) -> Result<Option<Value>, String> {
  let mut content_length: Option<usize> = None;
  let mut line = String::new();
  let mut saw_any_header = false;

  loop {
    line.clear();
    let n = reader
      .read_line(&mut line)
      .map_err(|e| format!("failed to read DAP header: {e}"))?;
    if n == 0 {
      if saw_any_header {
        return Err("unexpected EOF while reading DAP message headers".to_string());
      }
      return Ok(None);
    }
    let trimmed = line.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
      if saw_any_header {
        break;
      }
      continue;
    }
    saw_any_header = true;
    if let Some((name, val)) = trimmed.split_once(':')
      && name.trim().eq_ignore_ascii_case("content-length")
    {
      let parsed = val
        .trim()
        .parse::<usize>()
        .map_err(|_| format!("invalid DAP Content-Length header '{}'", val.trim()))?;
      content_length = Some(parsed);
    }
  }

  let len =
    content_length.ok_or_else(|| "missing Content-Length header in DAP message".to_string())?;
  let mut buf = vec![0u8; len];
  reader
    .read_exact(&mut buf)
    .map_err(|e| format!("failed to read DAP payload ({len} bytes): {e}"))?;
  let val: Value =
    serde_json::from_slice(&buf).map_err(|e| format!("invalid JSON in DAP payload: {e}"))?;
  Ok(Some(val))
}

struct DapClient {
  child: Child,
  stdin: std::process::ChildStdin,
  rx: Receiver<Result<Value, String>>,
  stderr_handle: Option<thread::JoinHandle<String>>,
  pending_events: VecDeque<Value>,
  pending_responses: BTreeMap<u64, Value>,
  next_seq: u64,
}

impl DapClient {
  fn spawn(cmd_argv: &[String]) -> Result<Self, String> {
    let Some((exe, args)) = cmd_argv.split_first() else {
      return Err("empty `--dap-cmd`".to_string());
    };
    let mut child = Command::new(exe)
      .args(args)
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped())
      .spawn()
      .map_err(|e| format!("failed to launch DAP adapter '{exe}': {e}"))?;

    let stdin = child
      .stdin
      .take()
      .ok_or_else(|| "failed to acquire DAP adapter stdin".to_string())?;
    let stdout = child
      .stdout
      .take()
      .ok_or_else(|| "failed to acquire DAP adapter stdout".to_string())?;
    let stderr = child.stderr.take();

    let (tx, rx) = mpsc::channel::<Result<Value, String>>();
    thread::spawn(move || {
      let mut reader = BufReader::new(stdout);
      loop {
        match read_dap_message(&mut reader) {
          Ok(Some(msg)) => {
            if tx.send(Ok(msg)).is_err() {
              break;
            }
          }
          Ok(None) => break,
          Err(err) => {
            let _ = tx.send(Err(err));
            break;
          }
        }
      }
    });

    let stderr_handle = stderr.map(|mut err_pipe| {
      thread::spawn(move || {
        let mut buf = String::new();
        let _ = err_pipe.read_to_string(&mut buf);
        buf
      })
    });

    Ok(Self {
      child,
      stdin,
      rx,
      stderr_handle,
      pending_events: VecDeque::new(),
      pending_responses: BTreeMap::new(),
      next_seq: 1,
    })
  }

  fn send_request_async(&mut self, command: &str, arguments: Value) -> Result<u64, String> {
    let seq = self.next_seq;
    self.next_seq = self.next_seq.saturating_add(1);
    let mut req = json!({
      "seq": seq,
      "type": "request",
      "command": command,
    });
    if !arguments.is_null()
      && let Some(obj) = req.as_object_mut()
    {
      obj.insert("arguments".to_string(), arguments);
    }
    write_dap_message(&mut self.stdin, &req)?;
    Ok(seq)
  }

  fn pump_one(&mut self, timeout: Duration) -> Result<Option<Value>, String> {
    match self.rx.recv_timeout(timeout) {
      Ok(Ok(msg)) => Ok(Some(msg)),
      Ok(Err(err)) => Err(err),
      Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
      Err(mpsc::RecvTimeoutError::Disconnected) => Ok(None),
    }
  }

  fn wait_response(&mut self, request_seq: u64, command: &str) -> Result<Value, String> {
    if let Some(resp) = self.pending_responses.remove(&request_seq) {
      return Self::check_response(resp, command);
    }
    loop {
      let Some(msg) = self.pump_one(DAP_RECV_TIMEOUT)? else {
        return Err(format!(
          "timed out waiting for DAP `{command}` response (seq {request_seq})"
        ));
      };
      match msg.get("type").and_then(Value::as_str) {
        Some("response") => {
          let rseq = msg.get("request_seq").and_then(Value::as_u64).unwrap_or(0);
          if rseq == request_seq {
            return Self::check_response(msg, command);
          }
          self.pending_responses.insert(rseq, msg);
        }
        Some("event") => {
          self.pending_events.push_back(msg);
        }
        _ => {}
      }
    }
  }

  fn check_response(resp: Value, command: &str) -> Result<Value, String> {
    let ok = resp
      .get("success")
      .and_then(Value::as_bool)
      .unwrap_or(false);
    if !ok {
      let message = resp
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("request failed");
      return Err(format!("DAP `{command}` failed: {message}"));
    }
    Ok(resp.get("body").cloned().unwrap_or_else(|| json!({})))
  }

  fn request(&mut self, command: &str, arguments: Value) -> Result<Value, String> {
    let seq = self.send_request_async(command, arguments)?;
    self.wait_response(seq, command)
  }

  fn wait_for_initialized_or_response(&mut self, launch_seq: u64) -> Result<bool, String> {
    if self.take_initialized_event() {
      return Ok(false);
    }
    loop {
      let Some(msg) = self.pump_one(DAP_RECV_TIMEOUT)? else {
        return Ok(false);
      };
      match msg.get("type").and_then(Value::as_str) {
        Some("event") => {
          if msg.get("event").and_then(Value::as_str) == Some("initialized") {
            return Ok(false);
          }
          self.pending_events.push_back(msg);
        }
        Some("response") => {
          let rseq = msg.get("request_seq").and_then(Value::as_u64).unwrap_or(0);
          if rseq == launch_seq {
            Self::check_response(msg, "launch")?;
            return Ok(true);
          }
          self.pending_responses.insert(rseq, msg);
        }
        _ => {}
      }
    }
  }

  fn take_initialized_event(&mut self) -> bool {
    if let Some(pos) = self
      .pending_events
      .iter()
      .position(|e| e.get("event").and_then(Value::as_str) == Some("initialized"))
    {
      let _ = self.pending_events.remove(pos);
      true
    } else {
      false
    }
  }

  fn next_event(&mut self, timeout: Duration) -> Result<Option<Value>, String> {
    if let Some(ev) = self.pending_events.pop_front() {
      return Ok(Some(ev));
    }
    loop {
      let Some(msg) = self.pump_one(timeout)? else {
        return Ok(None);
      };
      match msg.get("type").and_then(Value::as_str) {
        Some("event") => return Ok(Some(msg)),
        Some("response") => {
          let rseq = msg.get("request_seq").and_then(Value::as_u64).unwrap_or(0);
          self.pending_responses.insert(rseq, msg);
        }
        _ => {}
      }
    }
  }

  fn shutdown(mut self) -> String {
    let _ = self.send_request_async(
      "disconnect",
      json!({ "restart": false, "terminateDebuggee": true }),
    );
    let _ = self.child.kill();
    let _ = self.child.wait();
    self
      .stderr_handle
      .take()
      .and_then(|h| h.join().ok())
      .unwrap_or_default()
  }
}

fn parse_visual_bindings(raw_list: &[String]) -> Result<Vec<VisualBinding>, String> {
  let mut out = Vec::with_capacity(raw_list.len());
  for raw in raw_list {
    let Some((kind_raw, rest_raw)) = raw.split_once(':') else {
      return Err(format!(
        "invalid --visual spec '{raw}'; expected kind:var or kind:var(p1,p2)"
      ));
    };
    let kind = kind_raw.trim().to_ascii_lowercase();
    if !matches!(
      kind.as_str(),
      "array" | "matrix" | "stack" | "queue" | "map" | "list" | "tree"
    ) {
      return Err(format!("unsupported visual kind '{kind}' in '{raw}'"));
    }
    let rest = rest_raw.trim();
    let (var_name, ptrs) = if let Some((name, after)) = rest.split_once('(')
      && let Some(inner) = after.strip_suffix(')')
    {
      let ptrs = inner
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();
      (name.trim().to_string(), ptrs)
    } else {
      (rest.to_string(), Vec::new())
    };
    if var_name.is_empty() {
      return Err(format!("missing variable name in --visual spec '{raw}'"));
    }
    out.push(VisualBinding {
      kind,
      var_name,
      ptrs,
    });
  }
  Ok(out)
}

fn extract_source_slice(full_source: &str, fn_name: Option<&str>) -> (u32, u32, String) {
  let lines: Vec<&str> = full_source.lines().collect();
  let total = lines.len().max(1);
  let Some(name) = fn_name.map(str::trim).filter(|s| !s.is_empty()) else {
    return (1, total as u32, full_source.to_string());
  };

  let start_idx = lines
    .iter()
    .position(|line| matches_function_header(line, name));
  let Some(start_idx) = start_idx else {
    return (1, total as u32, full_source.to_string());
  };

  // Python-style indentation block if header ends with `:`.
  if lines[start_idx].trim_end().ends_with(':') {
    let base_indent = leading_indent(lines[start_idx]);
    let mut end_idx = start_idx;
    for (idx, line) in lines.iter().enumerate().skip(start_idx + 1) {
      if line.trim().is_empty() {
        continue;
      }
      if leading_indent(line) <= base_indent {
        break;
      }
      end_idx = idx;
    }
    let mut sliced = lines[start_idx..=end_idx].join("\n");
    sliced.push('\n');
    return ((start_idx + 1) as u32, (end_idx + 1) as u32, sliced);
  }

  // Brace-delimited block (Rust, Go, C/C++, Java, JS/TS, Swift, Kotlin).
  let mut depth = 0i32;
  let mut saw_brace = false;
  let mut end_idx = start_idx;
  for (idx, line) in lines.iter().enumerate().skip(start_idx) {
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
      if in_single {
        if ch == '\\' {
          let _ = chars.next();
        } else if ch == '\'' {
          in_single = false;
        }
        continue;
      }
      if in_double {
        if ch == '\\' {
          let _ = chars.next();
        } else if ch == '"' {
          in_double = false;
        }
        continue;
      }
      if ch == '/' && chars.peek() == Some(&'/') {
        break;
      }
      match ch {
        '\'' => in_single = true,
        '"' => in_double = true,
        '{' => {
          depth += 1;
          saw_brace = true;
        }
        '}' => {
          depth -= 1;
        }
        _ => {}
      }
    }
    end_idx = idx;
    if saw_brace && depth <= 0 {
      break;
    }
  }

  let mut sliced = lines[start_idx..=end_idx].join("\n");
  sliced.push('\n');
  ((start_idx + 1) as u32, (end_idx + 1) as u32, sliced)
}

fn leading_indent(line: &str) -> usize {
  line
    .bytes()
    .take_while(|&b| b == b' ' || b == b'\t')
    .count()
}

fn matches_function_header(line: &str, name: &str) -> bool {
  let trimmed = line.trim();
  if trimmed.starts_with("//") || trimmed.starts_with('#') || trimmed.starts_with("/*") {
    return false;
  }
  let Some(pos) = trimmed.find(name) else {
    return false;
  };
  let before = &trimmed[..pos];
  let after = &trimmed[pos + name.len()..];
  let before_ok = before.is_empty()
    || before
      .chars()
      .last()
      .is_some_and(|c| !c.is_alphanumeric() && c != '_');
  let after_trimmed = after.trim_start();
  let after_ok = after_trimmed.starts_with('(') || after_trimmed.starts_with('<');
  if !before_ok || !after_ok {
    return false;
  }
  // Avoid matching plain function calls like `binarySearch(...)` at statement start unless
  // a declaration keyword/type precedes it.
  let has_decl_prefix = before.contains("fn ")
    || before.contains("func ")
    || before.contains("def ")
    || before.contains("function ")
    || before.contains("void ")
    || before.contains("int ")
    || before.contains("long ")
    || before.contains("bool ")
    || before.contains("auto ")
    || before.contains("pub ")
    || before.contains("static ")
    || before.contains("async ")
    || before.contains("export ");
  let looks_like_def_line = trimmed.ends_with('{') || trimmed.ends_with(':');
  has_decl_prefix || looks_like_def_line
}

fn normalize_path_str(path: &Path) -> String {
  fs::canonicalize(path)
    .unwrap_or_else(|_| path.to_path_buf())
    .to_string_lossy()
    .replace('\\', "/")
}

fn paths_match(frame_path: &str, target_abs: &str, target_filename: &str) -> bool {
  if frame_path.is_empty() {
    return false;
  }
  let norm_frame = normalize_path_str(Path::new(frame_path));
  if norm_frame == target_abs {
    return true;
  }
  if Path::new(&norm_frame)
    .file_name()
    .and_then(|s| s.to_str())
    .is_some_and(|f| f == target_filename)
    && !frame_path.contains('/')
    && !frame_path.contains('\\')
  {
    return true;
  }
  false
}

fn format_dap_scalar(raw: &str) -> String {
  let trimmed = raw.trim();
  let unquoted = trimmed
    .strip_prefix('"')
    .and_then(|s| s.strip_suffix('"'))
    .or_else(|| {
      trimmed
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
    })
    .unwrap_or(trimmed);
  if unquoted.chars().count() <= 24 {
    unquoted.to_string()
  } else {
    let mut s: String = unquoted.chars().take(21).collect();
    s.push_str("...");
    s
  }
}

fn parse_inline_list(raw: &str, limit: usize) -> Option<Vec<String>> {
  let trimmed = raw.trim();
  let inner = trimmed
    .strip_prefix('[')
    .and_then(|s| s.strip_suffix(']'))
    .or_else(|| trimmed.strip_prefix('{').and_then(|s| s.strip_suffix('}')))?;
  if inner.trim().is_empty() {
    return Some(Vec::new());
  }
  Some(
    inner
      .split(',')
      .take(limit)
      .map(format_dap_scalar)
      .collect(),
  )
}

fn extract_child_index(name: &str) -> Option<usize> {
  let trimmed = name.trim().trim_start_matches('[').trim_end_matches(']');
  trimmed.parse::<usize>().ok()
}

fn read_dap_indexed_children(
  client: &mut DapClient,
  var_ref: i64,
  limit: usize,
  allow_null: bool,
) -> Result<Vec<Value>, String> {
  let body = client.request("variables", json!({ "variablesReference": var_ref }))?;
  let vars = body
    .get("variables")
    .and_then(Value::as_array)
    .cloned()
    .unwrap_or_default();
  let mut indexed: Vec<(usize, Value)> = Vec::new();
  let mut fallback_pos = 0usize;
  for var in vars {
    let name = var.get("name").and_then(Value::as_str).unwrap_or("");
    if matches!(name, "len" | "cap" | "length" | "__len__" | "raw") {
      continue;
    }
    let val_str = var.get("value").and_then(Value::as_str).unwrap_or("");
    let idx = extract_child_index(name).unwrap_or_else(|| {
      let cur = fallback_pos;
      fallback_pos += 1;
      cur
    });
    let item = if allow_null
      && matches!(
        val_str.trim().to_ascii_lowercase().as_str(),
        "null" | "none" | "nil" | "nullptr"
      ) {
      Value::Null
    } else {
      Value::String(format_dap_scalar(val_str))
    };
    indexed.push((idx, item));
  }
  indexed.sort_by_key(|(idx, _)| *idx);
  Ok(indexed.into_iter().take(limit).map(|(_, v)| v).collect())
}

fn read_dap_matrix_rows(
  client: &mut DapClient,
  var_ref: i64,
) -> Result<Option<Vec<Vec<String>>>, String> {
  let body = client.request("variables", json!({ "variablesReference": var_ref }))?;
  let vars = body
    .get("variables")
    .and_then(Value::as_array)
    .cloned()
    .unwrap_or_default();
  let mut rows: Vec<(usize, Vec<String>)> = Vec::new();
  for var in vars {
    let name = var.get("name").and_then(Value::as_str).unwrap_or("");
    let Some(idx) = extract_child_index(name) else {
      continue;
    };
    let child_ref = var
      .get("variablesReference")
      .and_then(Value::as_i64)
      .unwrap_or(0);
    let cells = if child_ref > 0 {
      read_dap_indexed_children(client, child_ref, 10, false)?
        .into_iter()
        .map(|v| v.as_str().unwrap_or("null").to_string())
        .collect()
    } else if let Some(inline) =
      parse_inline_list(var.get("value").and_then(Value::as_str).unwrap_or(""), 10)
    {
      inline
    } else {
      continue;
    };
    rows.push((idx, cells));
  }
  rows.sort_by_key(|(idx, _)| *idx);
  let out: Vec<Vec<String>> = rows.into_iter().take(8).map(|(_, r)| r).collect();
  Ok((!out.is_empty()).then_some(out))
}

fn read_dap_map_entries(client: &mut DapClient, var_ref: i64) -> Result<Vec<Value>, String> {
  let body = client.request("variables", json!({ "variablesReference": var_ref }))?;
  let vars = body
    .get("variables")
    .and_then(Value::as_array)
    .cloned()
    .unwrap_or_default();
  let mut entries = Vec::new();
  for var in vars.into_iter().take(12) {
    let name = var.get("name").and_then(Value::as_str).unwrap_or("");
    let val = var.get("value").and_then(Value::as_str).unwrap_or("");
    if name.is_empty() || matches!(name, "len" | "length") {
      continue;
    }
    entries.push(json!({
      "key": format_dap_scalar(name),
      "value": format_dap_scalar(val),
    }));
  }
  Ok(entries)
}

fn capture_dap_frame_snapshot(
  client: &mut DapClient,
  frame_id: i64,
  visuals_spec: &[VisualBinding],
) -> Result<FrameSnapshot, String> {
  let scopes_body = client.request("scopes", json!({ "frameId": frame_id }))?;
  let scopes = scopes_body
    .get("scopes")
    .and_then(Value::as_array)
    .cloned()
    .unwrap_or_default();

  let mut raw_vars: BTreeMap<String, (String, i64)> = BTreeMap::new();
  for scope in scopes {
    let expensive = scope
      .get("expensive")
      .and_then(Value::as_bool)
      .unwrap_or(false);
    if expensive {
      continue;
    }
    let scope_ref = scope
      .get("variablesReference")
      .and_then(Value::as_i64)
      .unwrap_or(0);
    if scope_ref <= 0 {
      continue;
    }
    let vars_body = client.request("variables", json!({ "variablesReference": scope_ref }))?;
    for var in vars_body
      .get("variables")
      .and_then(Value::as_array)
      .into_iter()
      .flatten()
    {
      let Some(name) = var.get("name").and_then(Value::as_str) else {
        continue;
      };
      if name.is_empty() || raw_vars.contains_key(name) {
        continue;
      }
      let val_str = var
        .get("value")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
      let var_ref = var
        .get("variablesReference")
        .and_then(Value::as_i64)
        .unwrap_or(0);
      raw_vars.insert(name.to_string(), (val_str, var_ref));
    }
  }

  let mut snap = FrameSnapshot::default();
  for (name, (val_str, var_ref)) in &raw_vars {
    if *var_ref == 0 && !val_str.trim().is_empty() {
      let formatted = format_dap_scalar(val_str);
      if let Ok(num) = formatted.parse::<i64>() {
        snap.raw_nums.insert(name.clone(), num);
      }
      snap.scalars.insert(name.clone(), formatted);
    }
  }

  for binding in visuals_spec {
    let Some((val_str, var_ref)) = raw_vars.get(&binding.var_name) else {
      continue;
    };
    let var_ref = *var_ref;
    match binding.kind.as_str() {
      "array" => {
        let values: Vec<String> = if var_ref > 0 {
          read_dap_indexed_children(client, var_ref, 16, false)?
            .into_iter()
            .map(|v| v.as_str().unwrap_or("null").to_string())
            .collect()
        } else if let Some(inline) = parse_inline_list(val_str, 16) {
          inline
        } else {
          continue;
        };
        let mut ptrs = Vec::new();
        for (idx_p, pname) in binding.ptrs.iter().take(6).enumerate() {
          if let Some(&pv) = snap.raw_nums.get(pname)
            && pv >= 0
            && (pv as usize) < values.len()
          {
            ptrs.push(json!({
              "name": pname,
              "index": pv,
              "tone": TONES[idx_p % TONES.len()],
            }));
          }
        }
        let mut item = json!({
          "kind": "array",
          "label": binding.var_name,
          "values": values,
          "show_indices": true,
        });
        if !ptrs.is_empty()
          && let Some(obj) = item.as_object_mut()
        {
          obj.insert("pointers".to_string(), Value::Array(ptrs));
        }
        snap.visuals.push(item);
      }
      "matrix" => {
        if var_ref > 0
          && let Some(rows) = read_dap_matrix_rows(client, var_ref)?
        {
          let mut item = json!({
            "kind": "matrix",
            "label": binding.var_name,
            "rows": rows,
          });
          if binding.ptrs.len() >= 2
            && let (Some(&ri), Some(&ci)) = (
              snap.raw_nums.get(&binding.ptrs[0]),
              snap.raw_nums.get(&binding.ptrs[1]),
            )
            && ri >= 0
            && ci >= 0
            && (ri as usize) < rows.len()
            && (ci as usize) < rows[ri as usize].len()
            && let Some(obj) = item.as_object_mut()
          {
            obj.insert("active".to_string(), json!({ "row": ri, "col": ci }));
          }
          snap.visuals.push(item);
        }
      }
      "stack" | "queue" => {
        let items: Vec<String> = if var_ref > 0 {
          read_dap_indexed_children(client, var_ref, 12, false)?
            .into_iter()
            .map(|v| v.as_str().unwrap_or("null").to_string())
            .collect()
        } else if let Some(inline) = parse_inline_list(val_str, 12) {
          inline
        } else {
          continue;
        };
        snap.visuals.push(json!({
          "kind": binding.kind,
          "label": binding.var_name,
          "items": items,
        }));
      }
      "map" => {
        if var_ref > 0 {
          let entries = read_dap_map_entries(client, var_ref)?;
          snap.visuals.push(json!({
            "kind": "map",
            "label": binding.var_name,
            "entries": entries,
          }));
        }
      }
      "list" => {
        let nodes: Vec<String> = if var_ref > 0 {
          read_dap_indexed_children(client, var_ref, 10, false)?
            .into_iter()
            .map(|v| v.as_str().unwrap_or("null").to_string())
            .collect()
        } else if let Some(inline) = parse_inline_list(val_str, 10) {
          inline
        } else {
          continue;
        };
        let mut ptrs = Vec::new();
        for (idx_p, pname) in binding.ptrs.iter().take(4).enumerate() {
          if let Some(&pv) = snap.raw_nums.get(pname)
            && pv >= 0
            && (pv as usize) < nodes.len()
          {
            ptrs.push(json!({
              "name": pname,
              "index": pv,
              "tone": TONES[idx_p % TONES.len()],
            }));
          }
        }
        let mut item = json!({
          "kind": "list",
          "label": binding.var_name,
          "nodes": nodes,
          "show_null": true,
        });
        if !ptrs.is_empty()
          && let Some(obj) = item.as_object_mut()
        {
          obj.insert("pointers".to_string(), Value::Array(ptrs));
        }
        snap.visuals.push(item);
      }
      "tree" if var_ref > 0 => {
        let nodes = read_dap_indexed_children(client, var_ref, 15, true)?;
        let mut ptrs = Vec::new();
        let mut active_edges = Vec::new();
        for (idx_p, pname) in binding.ptrs.iter().take(4).enumerate() {
          if let Some(&pv) = snap.raw_nums.get(pname)
            && pv >= 0
            && (pv as usize) < nodes.len()
            && !nodes[pv as usize].is_null()
          {
            ptrs.push(json!({
              "name": pname,
              "index": pv,
              "tone": TONES[idx_p % TONES.len()],
            }));
            let p_idx = pv as usize;
            if p_idx > 0 && !nodes[(p_idx - 1) / 2].is_null() && !active_edges.contains(&p_idx) {
              active_edges.push(p_idx);
            }
          }
        }
        let mut item = json!({
          "kind": "tree",
          "label": binding.var_name,
          "nodes": nodes,
          "show_indices": true,
        });
        if !ptrs.is_empty()
          && let Some(obj) = item.as_object_mut()
        {
          obj.insert("pointers".to_string(), Value::Array(ptrs));
        }
        if !active_edges.is_empty()
          && let Some(obj) = item.as_object_mut()
        {
          active_edges.truncate(2);
          obj.insert("active_edges".to_string(), json!(active_edges));
        }
        snap.visuals.push(item);
      }
      _ => {}
    }
  }

  Ok(snap)
}

fn pick_step_vars(
  scalars: &BTreeMap<String, String>,
  watch: &[String],
  visual_names: &BTreeSet<String>,
) -> Map<String, Value> {
  let mut out = Map::new();
  if !watch.is_empty() {
    for name in watch {
      if let Some(val) = scalars.get(name) {
        out.insert(name.clone(), Value::String(val.clone()));
      }
    }
  } else {
    for (name, val) in scalars
      .iter()
      .filter(|(k, _)| !k.starts_with('_') && !visual_names.contains(*k))
      .take(4)
    {
      out.insert(name.clone(), Value::String(val.clone()));
    }
  }
  out
}

fn flush_pending_step(
  pending_line: &mut Option<u32>,
  snap: &FrameSnapshot,
  line_start: u32,
  line_end: u32,
  watch: &[String],
  visual_names: &BTreeSet<String>,
  events: &mut Vec<Value>,
) {
  let Some(ln) = pending_line.take() else {
    return;
  };
  if ln < line_start || ln > line_end || events.len() >= DAP_MAX_EVENTS {
    return;
  }
  let mut step = Map::new();
  step.insert("line".to_string(), json!(ln));
  let vars = pick_step_vars(&snap.scalars, watch, visual_names);
  if !vars.is_empty() {
    step.insert("vars".to_string(), Value::Object(vars));
  }
  if !snap.visuals.is_empty() {
    step.insert("visual".to_string(), Value::Array(snap.visuals.clone()));
  }
  events.push(Value::Object(step));
}

/// Runs a complete stdio DAP recording session against an unmodified source file
/// and returns a standard `trace.jsonl` stream ready for `compile_trace_jsonl`.
pub(crate) fn record_dap_trace(opts: &DapRecordOptions) -> Result<String, String> {
  if !opts.script.is_file() {
    return Err(format!(
      "source file '{}' does not exist",
      opts.script.display()
    ));
  }
  let cmd_argv = split_command_line(&opts.dap_cmd)?;
  let visuals_spec = parse_visual_bindings(&opts.visuals)?;
  let visual_names: BTreeSet<String> = visuals_spec.iter().map(|v| v.var_name.clone()).collect();

  let full_source = fs::read_to_string(&opts.script)
    .map_err(|e| format!("failed to read '{}': {e}", opts.script.display()))?;
  let (line_start, line_end, display_code) =
    extract_source_slice(&full_source, opts.fn_name.as_deref());
  let script_abs = normalize_path_str(&opts.script);
  let display_filename = opts
    .script
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or("source")
    .to_string();
  let language = infer_language_from_path(&opts.script);

  let mut launch_args = Map::new();
  let program_path = opts
    .dap_program
    .as_deref()
    .map(normalize_path_str)
    .unwrap_or_else(|| script_abs.clone());
  launch_args.insert("program".to_string(), Value::String(program_path));
  launch_args.insert("stopOnEntry".to_string(), Value::Bool(true));

  if let Some(ref raw_args) = opts.args
    && !raw_args.trim().is_empty()
  {
    let parsed: Value = serde_json::from_str(raw_args.trim())
      .map_err(|e| format!("invalid JSON for `--args` in DAP mode: {e}"))?;
    let argv: Vec<Value> = match parsed {
      Value::Array(arr) => arr
        .into_iter()
        .map(|v| match v {
          Value::String(s) => Value::String(s),
          other => Value::String(other.to_string()),
        })
        .collect(),
      other => vec![Value::String(other.to_string())],
    };
    launch_args.insert("args".to_string(), Value::Array(argv));
  }

  if let Some(ref extra_json) = opts.dap_launch_json
    && !extra_json.trim().is_empty()
  {
    let extra: Value = serde_json::from_str(extra_json.trim())
      .map_err(|e| format!("invalid JSON in `--dap-launch-json`: {e}"))?;
    let Some(extra_obj) = extra.as_object() else {
      return Err("`--dap-launch-json` must be a JSON object".to_string());
    };
    for (k, v) in extra_obj {
      launch_args.insert(k.clone(), v.clone());
    }
  }

  let mut client = DapClient::spawn(&cmd_argv)?;
  let session_res: Result<Vec<Value>, String> = (|| {
    let _init_caps = client.request(
      "initialize",
      json!({
        "clientID": "codecard",
        "clientName": "CodeCard",
        "adapterID": "codecard",
        "linesStartAt1": true,
        "columnsStartAt1": true,
        "pathFormat": "path",
        "supportsVariableType": true,
      }),
    )?;

    let launch_seq = client.send_request_async("launch", Value::Object(launch_args))?;
    let launch_done = client.wait_for_initialized_or_response(launch_seq)?;

    let bp_line = if opts.fn_name.is_some() && line_end > line_start {
      line_start + 1
    } else {
      line_start
    };
    let _ = client.request(
      "setBreakpoints",
      json!({
        "source": { "path": script_abs, "name": display_filename },
        "breakpoints": [{ "line": bp_line }],
      }),
    )?;
    let _ = client.request("configurationDone", json!({}))?;
    if !launch_done {
      let _ = client.wait_response(launch_seq, "launch")?;
    }

    let mut events = Vec::new();
    let mut pending_line: Option<u32> = None;
    let mut last_snap = FrameSnapshot::default();
    let mut entered_target = false;

    while let Some(ev) = client.next_event(DAP_RECV_TIMEOUT)? {
      let ev_name = ev.get("event").and_then(Value::as_str).unwrap_or("");
      match ev_name {
        "terminated" | "exited" => {
          flush_pending_step(
            &mut pending_line,
            &last_snap,
            line_start,
            line_end,
            &opts.watch,
            &visual_names,
            &mut events,
          );
          break;
        }
        "stopped" => {
          let thread_id = ev
            .get("body")
            .and_then(|b| b.get("threadId"))
            .and_then(Value::as_i64)
            .unwrap_or(1);
          let st_body = client.request(
            "stackTrace",
            json!({ "threadId": thread_id, "startFrame": 0, "levels": 5 }),
          )?;
          let top_frame = st_body
            .get("stackFrames")
            .and_then(Value::as_array)
            .and_then(|a| a.first());
          let Some(frame) = top_frame else {
            let _ = client.request("continue", json!({ "threadId": thread_id }));
            continue;
          };
          let frame_id = frame.get("id").and_then(Value::as_i64).unwrap_or(0);
          let frame_line = frame.get("line").and_then(Value::as_u64).unwrap_or(0) as u32;
          let frame_path = frame
            .get("source")
            .and_then(|s| s.get("path").or_else(|| s.get("name")))
            .and_then(Value::as_str)
            .unwrap_or("");
          let in_target = paths_match(frame_path, &script_abs, &display_filename)
            && frame_line >= line_start
            && frame_line <= line_end;

          if in_target {
            entered_target = true;
            let snap = capture_dap_frame_snapshot(&mut client, frame_id, &visuals_spec)?;
            if pending_line.is_some() {
              flush_pending_step(
                &mut pending_line,
                &snap,
                line_start,
                line_end,
                &opts.watch,
                &visual_names,
                &mut events,
              );
            }
            last_snap = snap;
            pending_line = Some(frame_line);
            if events.len() >= DAP_MAX_EVENTS {
              break;
            }
            let _ = client.request("next", json!({ "threadId": thread_id }))?;
          } else {
            if pending_line.is_some() {
              flush_pending_step(
                &mut pending_line,
                &last_snap,
                line_start,
                line_end,
                &opts.watch,
                &visual_names,
                &mut events,
              );
            }
            if entered_target {
              break;
            }
            let _ = client.request("continue", json!({ "threadId": thread_id }))?;
          }
        }
        _ => {}
      }
    }

    Ok(events)
  })();

  let stderr = client.shutdown();
  let mut events = session_res.map_err(|err| {
    let trimmed = stderr.trim();
    if trimmed.is_empty() {
      err
    } else {
      format!("{err} (adapter stderr: {trimmed})")
    }
  })?;

  if events.is_empty() {
    return Err(format!(
      "DAP trace recorder captured 0 execution steps for '{}'; verify `--dap-cmd`, `--dap-program`, and `--fn` hit executable lines",
      opts.script.display()
    ));
  }

  let title = opts.title.clone().unwrap_or_else(|| match &opts.fn_name {
    Some(f) => format!("{f}() Execution Trace"),
    None => format!("{display_filename} Trace"),
  });
  let meta = json!({
    "kind": "meta",
    "filename": display_filename,
    "language": language,
    "line_start": line_start,
    "title": title,
    "code": display_code,
  });

  let mut lines_out = Vec::with_capacity(events.len() + 1);
  lines_out.push(serde_json::to_string(&meta).map_err(|e| e.to_string())?);
  for (idx, st) in events.iter_mut().enumerate() {
    let ln = st.get("line").and_then(Value::as_u64).unwrap_or(1);
    if let Some(obj) = st.as_object_mut() {
      obj.insert(
        "title".to_string(),
        Value::String(format!("Step {} · L{ln}", idx + 1)),
      );
    }
    lines_out.push(serde_json::to_string(st).map_err(|e| e.to_string())?);
  }
  lines_out.push(String::new());
  Ok(lines_out.join("\n"))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::Cursor;

  #[test]
  fn dap_framing_and_command_splitting_roundtrip() {
    let argv = split_command_line(r#"dlv dap --listen "stdio" '--log-dest' /tmp/dap.log"#)
      .expect("split cmd");
    assert_eq!(
      argv,
      vec![
        "dlv",
        "dap",
        "--listen",
        "stdio",
        "--log-dest",
        "/tmp/dap.log"
      ]
    );
    assert!(split_command_line("dlv 'unclosed").is_err());

    let msg = json!({ "seq": 1, "type": "request", "command": "initialize" });
    let mut wire = Vec::new();
    write_dap_message(&mut wire, &msg).expect("write dap");
    let text = String::from_utf8(wire.clone()).expect("utf8");
    assert!(text.starts_with("Content-Length: "));
    assert!(text.contains("\r\n\r\n"));

    let mut cursor = Cursor::new(wire);
    let decoded = read_dap_message(&mut cursor)
      .expect("read dap")
      .expect("msg");
    assert_eq!(decoded, msg);
    assert!(read_dap_message(&mut cursor).expect("eof").is_none());
  }

  /// Spawns a real standalone subprocess stdio DAP server implementing Content-Length
  /// framing + full DAP lifecycle (`initialize`/`initialized`/`launch`/`setBreakpoints`/
  /// `configurationDone`/`stopped`/`stackTrace`/`scopes`/`variables`/`next`/`terminated`/
  /// `disconnect`) against a real Go source file, then compiles and strictly validates
  /// the resulting `.codecard.yaml` across all 24 gates + `--verify-render` + `--source-root`.
  #[test]
  fn dap_record_end_to_end_with_real_subprocess_stdio_dap_server() {
    let python_bin = ["python3", "python"].into_iter().find(|bin| {
      Command::new(bin)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    });
    let Some(python_bin) = python_bin else {
      return;
    };

    let tmp = std::env::temp_dir().join(format!("codecard-cli-dap-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    let go_path = tmp.join("bsearch.go");
    let go_src = "\
package main

func binarySearch(nums []int, target int) int {
  lo, hi := 0, len(nums)-1
  for lo <= hi {
    mid := (lo + hi) / 2
    if nums[mid] == target {
      return mid
    }
    if nums[mid] < target {
      lo = mid + 1
    } else {
      hi = mid - 1
    }
  }
  return -1
}
";
    fs::write(&go_path, go_src).expect("write go");

    let adapter_path = tmp.join("mock_dap_server.py");
    let adapter_code = r#"
import json, sys

seq = 1
def send(msg):
    global seq
    msg["seq"] = seq
    seq += 1
    raw = json.dumps(msg).encode("utf-8")
    sys.stdout.buffer.write(f"Content-Length: {len(raw)}\r\n\r\n".encode("ascii") + raw)
    sys.stdout.buffer.flush()

def recv():
    length = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        s = line.decode("ascii").strip()
        if not s:
            if length is not None:
                break
            continue
        if s.lower().startswith("content-length:"):
            length = int(s.split(":", 1)[1].strip())
    body = sys.stdin.buffer.read(length)
    return json.loads(body.decode("utf-8"))

source_path = None
steps = [
    (4,  {"lo": "0", "hi": "5"}),
    (6,  {"lo": "0", "mid": "2", "hi": "5"}),
    (11, {"lo": "0", "mid": "2", "hi": "5"}),
    (6,  {"lo": "3", "mid": "4", "hi": "5"}),
    (13, {"lo": "3", "mid": "4", "hi": "5"}),
    (6,  {"lo": "3", "mid": "3", "hi": "3"}),
    (8,  {"lo": "3", "mid": "3", "hi": "3"}),
]
step_idx = 0
nums_vals = ["1", "3", "5", "7", "9", "11"]

while True:
    req = recv()
    if req is None:
        break
    cmd = req.get("command")
    rseq = req.get("seq", 0)
    args = req.get("arguments") or {}

    if cmd == "initialize":
        send({"type": "response", "request_seq": rseq, "success": True, "command": cmd, "body": {"supportsConfigurationDoneRequest": True}})
        send({"type": "event", "event": "initialized"})
    elif cmd == "launch":
        source_path = args.get("program")
        send({"type": "response", "request_seq": rseq, "success": True, "command": cmd, "body": {}})
    elif cmd == "setBreakpoints":
        src = args.get("source") or {}
        if src.get("path"):
            source_path = src["path"]
        send({"type": "response", "request_seq": rseq, "success": True, "command": cmd, "body": {"breakpoints": [{"verified": True}]}})
    elif cmd == "configurationDone":
        send({"type": "response", "request_seq": rseq, "success": True, "command": cmd, "body": {}})
        send({"type": "event", "event": "stopped", "body": {"reason": "breakpoint", "threadId": 1}})
    elif cmd == "stackTrace":
        ln = steps[min(step_idx, len(steps) - 1)][0]
        send({"type": "response", "request_seq": rseq, "success": True, "command": cmd, "body": {
            "stackFrames": [{"id": 100 + step_idx, "name": "binarySearch", "line": ln, "column": 1, "source": {"path": source_path}}]
        }})
    elif cmd == "scopes":
        send({"type": "response", "request_seq": rseq, "success": True, "command": cmd, "body": {
            "scopes": [{"name": "Locals", "variablesReference": 1000 + step_idx, "expensive": False}]
        }})
    elif cmd == "variables":
        vref = args.get("variablesReference", 0)
        if vref >= 1000 and vref < 2000:
            cur = steps[min(vref - 1000, len(steps) - 1)][1]
            vlist = [{"name": k, "value": v, "variablesReference": 0} for k, v in cur.items()]
            vlist.append({"name": "nums", "value": "[]int len: 6", "variablesReference": 2001})
            send({"type": "response", "request_seq": rseq, "success": True, "command": cmd, "body": {"variables": vlist}})
        elif vref == 2001:
            vlist = [{"name": f"[{i}]", "value": val, "variablesReference": 0} for i, val in enumerate(nums_vals)]
            send({"type": "response", "request_seq": rseq, "success": True, "command": cmd, "body": {"variables": vlist}})
        else:
            send({"type": "response", "request_seq": rseq, "success": True, "command": cmd, "body": {"variables": []}})
    elif cmd == "next":
        send({"type": "response", "request_seq": rseq, "success": True, "command": cmd, "body": {}})
        step_idx += 1
        if step_idx < len(steps):
            send({"type": "event", "event": "stopped", "body": {"reason": "step", "threadId": 1}})
        else:
            send({"type": "event", "event": "terminated", "body": {}})
    elif cmd == "continue":
        send({"type": "response", "request_seq": rseq, "success": True, "command": cmd, "body": {}})
        send({"type": "event", "event": "terminated", "body": {}})
    elif cmd == "disconnect":
        send({"type": "response", "request_seq": rseq, "success": True, "command": cmd, "body": {}})
        break
"#;
    fs::write(&adapter_path, adapter_code).expect("write adapter");

    let dap_cmd = format!(r#"{python_bin} "{}""#, adapter_path.display());
    let out_yaml = tmp.join("bsearch_go.codecard.yaml");
    let summary = crate::trace::run_trace(
      crate::trace::TraceCommand::Record(Box::new(crate::trace::TraceRecordArgs {
        script: go_path.clone(),
        runtime: crate::trace::TraceRuntimeArg::Auto,
        fn_name: Some("binarySearch".to_string()),
        args: None,
        watch: Some("lo,mid,hi".to_string()),
        visuals: vec!["array:nums(lo,mid,hi)".to_string()],
        python: None,
        node: None,
        dap_cmd: Some(dap_cmd),
        dap_program: Some(go_path.clone()),
        dap_launch_json: Some(r#"{"mode":"debug"}"#.to_string()),
        emit_trace: None,
        slug: Some("go-dap-bsearch".to_string()),
        title: Some("Binary Search · Stdio DAP Go Trace".to_string()),
        preset: Some("video-16x9".to_string()),
        backdrop: Some("midnight".to_string()),
        max_steps: Some(6),
        dedup: true,
        with_cover: false,
        step_duration_ms: None,
        format: crate::IrFormatArg::Yaml,
        output: Some(out_yaml.clone()),
        json: false,
      })),
      None,
      None,
    )
    .expect("DAP trace record ok")
    .expect("summary");
    assert!(summary.contains("emitted step(s)"), "unexpected: {summary}");
    assert_eq!(fs::read_to_string(&go_path).expect("re-read go"), go_src);

    let compiled_raw = fs::read_to_string(&out_yaml).expect("read yaml");
    assert!(
      compiled_raw.contains("func binarySearch(nums []int, target int) int"),
      "expected extracted Go function verbatim:\n{compiled_raw}"
    );
    let mut engine = codecard_core::text::TextEngine::with_default_fonts();
    let report =
      codecard_core::lint::validate_source_with_options(&compiled_raw, &mut engine, true);
    assert!(
      report.is_strict_ok(),
      "DAP-recorded Go IR must pass 24 strict gates + verify-render: {:?}",
      report.diagnostics
    );

    let doc = codecard_core::ir::Document::from_yaml(&compiled_raw).expect("parse yaml");
    let src_diags = crate::validate::verify_document_against_source_root(&doc, &tmp);
    assert!(
      src_diags.is_empty(),
      "DAP-recorded Go IR must match real file under --source-root: {src_diags:?}"
    );

    let _ = fs::remove_dir_all(&tmp);
  }
}
