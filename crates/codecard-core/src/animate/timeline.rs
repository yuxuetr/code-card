//! SRT subtitle and TTS word/segment JSON timestamp binder (`Stage 2.4`).
//!
//! Parses standard `.srt` subtitles and common TTS/ASR JSON word-timestamp formats
//! (Whisper `segments`/`words`, Edge-TTS `start_ms`/`end_ms`, or explicit `cues` with
//! step IDs), aligns them deterministically onto a `SequenceCard` or [`Storyboard`],
//! and validates monotonicity, transition budgets, and minimum readable hold times.

use serde::Serialize;
use thiserror::Error;

use crate::diagnostics::{Diagnostic, DiagnosticCode};
use crate::ir::{Card, Document, SequenceStep, TransitionKind};
use crate::lint::parse_timestamp_ms;

use super::storyboard::{DEFAULT_STEP_DURATION_MS, Storyboard};

/// Minimum recommended dwell duration (ms) for a code step to remain readable in video.
pub const MIN_READABLE_STEP_MS: u64 = 600;

/// Errors returned when parsing `.srt` or TTS timestamp JSON inputs.
#[derive(Debug, Error)]
pub enum TimelineError {
  #[error("invalid SRT at block {block}: {message}")]
  InvalidSrt { block: usize, message: String },
  #[error("invalid TTS timestamp JSON: {0}")]
  InvalidJson(String),
  #[error("timeline input contains no cues")]
  EmptyCues,
  #[error("timeline binding requires a `sequence` card with at least 1 step")]
  NotSequence,
  #[error("timeline validation failed: {0}")]
  ValidationFailed(String),
}

/// One normalized cue parsed from an `.srt` file or TTS/ASR JSON payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TimelineCue {
  pub index: usize,
  /// Optional explicit target step ID parsed from JSON `"id"`/`"step"` or SRT `[step:<id>]`.
  pub step_id: Option<String>,
  pub start_ms: u64,
  pub end_ms: u64,
  pub text: String,
}

impl TimelineCue {
  /// Duration of this cue in milliseconds.
  #[must_use]
  pub const fn duration_ms(&self) -> u64 {
    self.end_ms.saturating_sub(self.start_ms)
  }
}

/// Resolved timing entry for one sequence step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepTiming {
  pub step_index: usize,
  pub step_id: String,
  pub start_ms: u64,
  pub duration_ms: u64,
  pub transition_ms: u32,
  pub bound_cue_text: Option<String>,
}

impl StepTiming {
  /// Exclusive end timestamp in milliseconds.
  #[must_use]
  pub const fn end_ms(&self) -> u64 {
    self.start_ms.saturating_add(self.duration_ms)
  }
}

/// Validated, deterministic timeline schedule ready to drive a [`Storyboard`] or video render.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TimelineSchedule {
  pub fps: u16,
  pub total_duration_ms: u64,
  pub total_frames: u32,
  pub steps: Vec<StepTiming>,
  pub diagnostics: Vec<Diagnostic>,
}

impl TimelineSchedule {
  /// Returns `true` when zero error-level diagnostics were emitted.
  #[must_use]
  pub fn is_valid(&self) -> bool {
    self
      .diagnostics
      .iter()
      .all(|d| d.severity != crate::diagnostics::DiagnosticSeverity::Error)
  }
}

/// Parses a standard SubRip (`.srt`) string into normalized [`TimelineCue`]s.
///
/// Supports UTF-8 BOM, CRLF/LF endings, comma or dot millisecond separators, multi-line
/// captions, and optional inline `[step:<step_id>]` binding tags.
pub fn parse_srt(input: &str) -> Result<Vec<TimelineCue>, TimelineError> {
  let cleaned = input.strip_prefix('\u{FEFF}').unwrap_or(input);
  let normalized = cleaned.replace("\r\n", "\n").replace('\r', "\n");
  let mut cues = Vec::new();
  let mut block_num = 0usize;

  for raw_block in normalized.split("\n\n") {
    let lines: Vec<&str> = raw_block
      .lines()
      .map(str::trim)
      .filter(|l| !l.is_empty())
      .collect();
    if lines.is_empty() {
      continue;
    }
    block_num += 1;

    // Allow either standard `<index>\n<start --> end>\n<text...>` or index-less `<start --> end>`.
    let (time_line_idx, cue_index) = if lines[0].contains("-->") {
      (0usize, block_num)
    } else if lines.len() >= 2 && lines[1].contains("-->") {
      let parsed_idx = lines[0].parse::<usize>().unwrap_or(block_num);
      (1usize, parsed_idx)
    } else {
      return Err(TimelineError::InvalidSrt {
        block: block_num,
        message: format!(
          "missing `HH:MM:SS,mmm --> HH:MM:SS,mmm` range near '{}'",
          lines[0]
        ),
      });
    };

    let (start_str, end_str) =
      lines[time_line_idx]
        .split_once("-->")
        .ok_or_else(|| TimelineError::InvalidSrt {
          block: block_num,
          message: "malformed timestamp separator".to_string(),
        })?;
    let start_ms =
      parse_timestamp_ms(start_str.trim()).ok_or_else(|| TimelineError::InvalidSrt {
        block: block_num,
        message: format!("invalid start timestamp '{}'", start_str.trim()),
      })?;
    // Strip optional WebVTT-like cue settings after end timestamp if present.
    let end_token = end_str.split_whitespace().next().unwrap_or("");
    let end_ms = parse_timestamp_ms(end_token).ok_or_else(|| TimelineError::InvalidSrt {
      block: block_num,
      message: format!("invalid end timestamp '{end_token}'"),
    })?;

    if end_ms <= start_ms {
      return Err(TimelineError::InvalidSrt {
        block: block_num,
        message: format!("end timestamp ({end_ms}ms) must be > start timestamp ({start_ms}ms)"),
      });
    }

    let raw_text = lines[time_line_idx + 1..].join(" ");
    let (step_id, text) = extract_step_tag(&raw_text);

    cues.push(TimelineCue {
      index: cue_index,
      step_id,
      start_ms,
      end_ms,
      text,
    });
  }

  if cues.is_empty() {
    return Err(TimelineError::EmptyCues);
  }

  for pair in cues.windows(2) {
    if pair[1].start_ms < pair[0].start_ms {
      return Err(TimelineError::InvalidSrt {
        block: pair[1].index,
        message: format!(
          "timestamps go backwards ({}ms < previous {}ms)",
          pair[1].start_ms, pair[0].start_ms
        ),
      });
    }
  }

  Ok(cues)
}

/// Parses TTS / ASR JSON word or segment timestamps into normalized [`TimelineCue`]s.
///
/// Accepts:
/// - `{ "cues": [{ "id"?, "start_ms"|"start", "end_ms"|"end", "text"|"word" }] }`
/// - `{ "segments": [{ "start", "end", "text" }] }` (Whisper segments, seconds or ms)
/// - `{ "words": [{ "word"|"text", "start"|"start_ms", "end"|"end_ms" }] }` (Whisper/ElevenLabs/Deepgram)
/// - Top-level JSON array `[ { "word"|"text", "start"|"start_ms", "end"|"end_ms" }, ... ]`
pub fn parse_tts_json(input: &str) -> Result<Vec<TimelineCue>, TimelineError> {
  let root: serde_json::Value =
    serde_json::from_str(input).map_err(|e| TimelineError::InvalidJson(e.to_string()))?;

  let items = if let Some(arr) = root.as_array() {
    arr
  } else if let Some(arr) = root.get("cues").and_then(serde_json::Value::as_array) {
    arr
  } else if let Some(arr) = root.get("segments").and_then(serde_json::Value::as_array) {
    arr
  } else if let Some(arr) = root.get("words").and_then(serde_json::Value::as_array) {
    arr
  } else {
    return Err(TimelineError::InvalidJson(
      "expected a JSON array or object with `cues`, `segments`, or `words` array".to_string(),
    ));
  };

  let mut cues = Vec::with_capacity(items.len());
  for (idx, item) in items.iter().enumerate() {
    let Some(obj) = item.as_object() else {
      return Err(TimelineError::InvalidJson(format!(
        "entry [{idx}] must be a JSON object"
      )));
    };

    let start_ms = parse_json_time_ms(obj, "start_ms", "start", "offset_ms").ok_or_else(|| {
      TimelineError::InvalidJson(format!(
        "entry [{idx}] missing valid `start_ms` or `start` field"
      ))
    })?;
    let end_ms = if let Some(e) = parse_json_time_ms(obj, "end_ms", "end", "stop_ms") {
      e
    } else if let Some(dur) = parse_json_time_ms(obj, "duration_ms", "duration", "dur_ms") {
      start_ms.saturating_add(dur)
    } else {
      return Err(TimelineError::InvalidJson(format!(
        "entry [{idx}] missing valid `end_ms`, `end`, or `duration_ms` field"
      )));
    };

    if end_ms < start_ms {
      return Err(TimelineError::InvalidJson(format!(
        "entry [{idx}] has end ({end_ms}ms) < start ({start_ms}ms)"
      )));
    }

    let raw_text = obj
      .get("text")
      .or_else(|| obj.get("word"))
      .or_else(|| obj.get("token"))
      .and_then(serde_json::Value::as_str)
      .unwrap_or("")
      .trim()
      .to_string();

    let explicit_id = obj
      .get("step_id")
      .or_else(|| obj.get("step"))
      .or_else(|| obj.get("id"))
      .and_then(serde_json::Value::as_str)
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(String::from);

    let (tag_id, text) = extract_step_tag(&raw_text);
    cues.push(TimelineCue {
      index: idx + 1,
      step_id: explicit_id.or(tag_id),
      start_ms,
      end_ms: end_ms.max(start_ms + 1),
      text,
    });
  }

  if cues.is_empty() {
    return Err(TimelineError::EmptyCues);
  }

  for pair in cues.windows(2) {
    if pair[1].start_ms < pair[0].start_ms {
      return Err(TimelineError::InvalidJson(format!(
        "entry [{}] timestamp ({}ms) goes backwards before previous ({}ms)",
        pair[1].index - 1,
        pair[1].start_ms,
        pair[0].start_ms
      )));
    }
  }

  Ok(cues)
}

/// Computes and validates a [`TimelineSchedule`] directly from a [`Document`]'s own
/// `at` / `duration_ms` fields (no external subtitle file).
pub fn schedule_from_document(doc: &Document) -> Result<TimelineSchedule, TimelineError> {
  let Card::Sequence(seq) = &doc.card else {
    return Err(TimelineError::NotSequence);
  };
  if seq.steps.is_empty() {
    return Err(TimelineError::NotSequence);
  }

  let explicit_ats: Vec<Option<u64>> = seq
    .steps
    .iter()
    .map(|s| s.at.as_deref().and_then(parse_timestamp_ms))
    .collect();

  let mut raw_steps = Vec::with_capacity(seq.steps.len());
  let mut cursor_ms = 0u64;
  for (idx, step) in seq.steps.iter().enumerate() {
    let start_ms = explicit_ats[idx].unwrap_or(cursor_ms);
    let duration_ms = if let Some(dur) = step.duration_ms {
      u64::from(dur)
    } else if let Some(next_at) = explicit_ats.get(idx + 1).copied().flatten()
      && next_at > start_ms
    {
      next_at - start_ms
    } else {
      DEFAULT_STEP_DURATION_MS
    };
    let transition_ms = effective_transition_ms(idx, step);
    raw_steps.push(StepTiming {
      step_index: idx,
      step_id: step.id.clone(),
      start_ms,
      duration_ms,
      transition_ms,
      bound_cue_text: None,
    });
    cursor_ms = start_ms.saturating_add(duration_ms);
  }

  Ok(validate_schedule(seq.fps, raw_steps))
}

/// Aligns external SRT or TTS [`TimelineCue`]s onto a `sequence` [`Document`] and returns
/// a validated [`TimelineSchedule`].
///
/// Alignment priority:
/// 1. Explicit cue `step_id` tags matching `step.id` (from JSON `"step_id"`/`"id"` or SRT `[step:<id>]`);
/// 2. Direct 1-to-1 cue-to-step mapping when `cues.len() == steps.len()`;
/// 3. Contiguous equal-count cue grouping across `steps` when `cues.len() > steps.len()` (e.g.
///    word-level Whisper/Edge-TTS timestamps), ensuring full narration coverage with zero gaps.
pub fn bind_cues_to_document(
  doc: &Document,
  cues: &[TimelineCue],
) -> Result<TimelineSchedule, TimelineError> {
  let Card::Sequence(seq) = &doc.card else {
    return Err(TimelineError::NotSequence);
  };
  if seq.steps.is_empty() {
    return Err(TimelineError::NotSequence);
  }
  if cues.is_empty() {
    return Err(TimelineError::EmptyCues);
  }

  let n_steps = seq.steps.len();
  let mut step_timings = Vec::with_capacity(n_steps);

  // Check if cues carry explicit `step_id` annotations matching sequence step IDs.
  let explicit_matches: Vec<Option<&TimelineCue>> = seq
    .steps
    .iter()
    .map(|step| {
      cues
        .iter()
        .find(|c| c.step_id.as_deref() == Some(step.id.as_str()))
    })
    .collect();
  let has_any_explicit = explicit_matches.iter().any(Option::is_some);

  if has_any_explicit {
    let mut cursor_ms = 0u64;
    for (idx, step) in seq.steps.iter().enumerate() {
      let (start_ms, end_ms, cue_text) = if let Some(cue) = explicit_matches[idx] {
        (cue.start_ms, cue.end_ms, Some(cue.text.clone()))
      } else {
        // Infer from next matched cue or fall back to step's own duration.
        let next_start = explicit_matches[idx + 1..]
          .iter()
          .flatten()
          .next()
          .map(|c| c.start_ms);
        let dur = step
          .duration_ms
          .map(u64::from)
          .or_else(|| next_start.and_then(|ns| ns.checked_sub(cursor_ms)))
          .filter(|&d| d > 0)
          .unwrap_or(DEFAULT_STEP_DURATION_MS);
        (cursor_ms, cursor_ms.saturating_add(dur), None)
      };

      // Extend step's hold to seamlessly meet the next step's start when contiguous narration has gaps.
      let next_explicit_start = explicit_matches
        .get(idx + 1)
        .copied()
        .flatten()
        .map(|c| c.start_ms);
      let resolved_end = match next_explicit_start {
        Some(ns) if ns > end_ms => ns,
        _ => end_ms,
      };
      let duration_ms = resolved_end.saturating_sub(start_ms);

      step_timings.push(StepTiming {
        step_index: idx,
        step_id: step.id.clone(),
        start_ms,
        duration_ms,
        transition_ms: effective_transition_ms(idx, step),
        bound_cue_text: cue_text,
      });
      cursor_ms = start_ms.saturating_add(duration_ms);
    }
  } else if cues.len() >= n_steps {
    // Partition cues monotonically across steps (exact 1:1 when `cues.len() == n_steps`).
    let total_cues = cues.len();
    for (idx, step) in seq.steps.iter().enumerate() {
      let c_start = (idx * total_cues) / n_steps;
      let c_end = (((idx + 1) * total_cues) / n_steps)
        .max(c_start + 1)
        .min(total_cues);
      let start_ms = cues[c_start].start_ms;
      let end_ms = if idx + 1 < n_steps {
        let next_start_idx = c_end.min(total_cues - 1);
        cues[next_start_idx].start_ms.max(cues[c_end - 1].end_ms)
      } else {
        cues[c_end - 1].end_ms
      };
      let duration_ms = end_ms.saturating_sub(start_ms);
      let text = cues[c_start..c_end]
        .iter()
        .map(|c| c.text.as_str())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

      step_timings.push(StepTiming {
        step_index: idx,
        step_id: step.id.clone(),
        start_ms,
        duration_ms,
        transition_ms: effective_transition_ms(idx, step),
        bound_cue_text: (!text.is_empty()).then_some(text),
      });
    }
  } else {
    // Fewer cues than steps: bind available cues in order, then subdivide remaining time or
    // append default durations for tail steps.
    let mut cursor_ms = 0u64;
    for (idx, step) in seq.steps.iter().enumerate() {
      let (start_ms, duration_ms, text) = if let Some(cue) = cues.get(idx) {
        let end_ms = cues
          .get(idx + 1)
          .map_or(cue.end_ms, |next| next.start_ms.max(cue.end_ms));
        (
          cue.start_ms,
          end_ms.saturating_sub(cue.start_ms),
          (!cue.text.is_empty()).then_some(cue.text.clone()),
        )
      } else {
        let dur = step
          .duration_ms
          .map(u64::from)
          .unwrap_or(DEFAULT_STEP_DURATION_MS);
        (cursor_ms, dur, None)
      };
      step_timings.push(StepTiming {
        step_index: idx,
        step_id: step.id.clone(),
        start_ms,
        duration_ms,
        transition_ms: effective_transition_ms(idx, step),
        bound_cue_text: text,
      });
      cursor_ms = start_ms.saturating_add(duration_ms);
    }
  }

  // Clamp transition_ms gracefully if an external cue happens to be shorter than default 650ms
  // ONLY inside binding? No: validate explicitly so callers/AI know when a step is too short!
  Ok(validate_schedule(seq.fps, step_timings))
}

/// Validates a list of [`StepTiming`] entries for monotonicity, overlaps, transition budgets,
/// and minimum readable dwell time (`MIN_READABLE_STEP_MS`).
#[must_use]
pub fn validate_schedule(fps: u16, steps: Vec<StepTiming>) -> TimelineSchedule {
  let mut diagnostics = Vec::new();

  for (idx, step) in steps.iter().enumerate() {
    let path = format!("card.steps[{idx}]");
    if step.duration_ms == 0 {
      diagnostics.push(Diagnostic::error(
        DiagnosticCode::InvalidTimeline,
        Some(format!("{path}.duration_ms")),
        format!("Step '{}' has zero duration (0ms)", step.step_id),
        Some("Ensure each cue spans > 0ms or set an explicit `duration_ms`."),
      ));
    } else if step.duration_ms < MIN_READABLE_STEP_MS {
      diagnostics.push(Diagnostic::warning(
        DiagnosticCode::InvalidTimeline,
        Some(format!("{path}.duration_ms")),
        format!(
          "Step '{}' duration ({}ms) is below the {}ms readability floor",
          step.step_id, step.duration_ms, MIN_READABLE_STEP_MS
        ),
        Some(
          "Merge short subtitle cues or lengthen the step duration so viewers can read the code.",
        ),
      ));
    }

    if u64::from(step.transition_ms) >= step.duration_ms && step.duration_ms > 0 {
      diagnostics.push(Diagnostic::error(
        DiagnosticCode::InvalidTimeline,
        Some(format!("{path}.transition_ms")),
        format!(
          "Step '{}' `transition_ms` ({}ms) must be shorter than step duration ({}ms)",
          step.step_id, step.transition_ms, step.duration_ms
        ),
        Some("Reduce `transition_ms` or extend the step's bound cue duration."),
      ));
    }

    if idx > 0 {
      let prev = &steps[idx - 1];
      if step.start_ms < prev.start_ms {
        diagnostics.push(Diagnostic::error(
          DiagnosticCode::InvalidTimeline,
          Some(format!("{path}.at")),
          format!(
            "Step '{}' start ({}ms) goes backwards before previous step '{}' ({}ms)",
            step.step_id, step.start_ms, prev.step_id, prev.start_ms
          ),
          Some("Ensure timestamps increase monotonically across steps."),
        ));
      } else if step.start_ms < prev.end_ms() {
        diagnostics.push(Diagnostic::error(
          DiagnosticCode::InvalidTimeline,
          Some(format!("{path}.at")),
          format!(
            "Step '{}' start ({}ms) overlaps previous step '{}' end ({}ms)",
            step.step_id,
            step.start_ms,
            prev.step_id,
            prev.end_ms()
          ),
          Some("Remove overlapping subtitle ranges or shorten the previous step's duration."),
        ));
      }
    }
  }

  let total_duration_ms = steps.last().map_or(0, StepTiming::end_ms);
  let total_frames = compute_total_frames(total_duration_ms, fps);

  TimelineSchedule {
    fps,
    total_duration_ms,
    total_frames,
    steps,
    diagnostics,
  }
}

/// Applies a validated [`TimelineSchedule`] directly onto a [`Storyboard`], updating every
/// step's `start_ms`, `duration_ms`, and overall `total_duration_ms`.
pub fn apply_schedule_to_storyboard(
  storyboard: &mut Storyboard,
  schedule: &TimelineSchedule,
) -> Result<(), TimelineError> {
  if !schedule.is_valid() {
    let summary = schedule
      .diagnostics
      .iter()
      .map(|d| d.message.as_str())
      .collect::<Vec<_>>()
      .join("; ");
    return Err(TimelineError::ValidationFailed(summary));
  }
  for timing in &schedule.steps {
    if let Some(step) = storyboard.steps.get_mut(timing.step_index) {
      step.start_ms = timing.start_ms;
      step.duration_ms = timing.duration_ms;
      step.transition_ms = timing.transition_ms;
    }
  }
  storyboard.total_duration_ms = schedule.total_duration_ms;
  storyboard.fps = schedule.fps;
  Ok(())
}

/// Writes a [`TimelineSchedule`]'s resolved timestamps (`at: "MM:SS.mmm"` and `duration_ms`)
/// back into a `sequence` [`Document`] for reproducible saving.
pub fn apply_schedule_to_document(
  doc: &mut Document,
  schedule: &TimelineSchedule,
) -> Result<(), TimelineError> {
  let Card::Sequence(ref mut seq) = doc.card else {
    return Err(TimelineError::NotSequence);
  };
  if !schedule.is_valid() {
    let summary = schedule
      .diagnostics
      .iter()
      .map(|d| d.message.as_str())
      .collect::<Vec<_>>()
      .join("; ");
    return Err(TimelineError::ValidationFailed(summary));
  }
  for timing in &schedule.steps {
    if let Some(step) = seq.steps.get_mut(timing.step_index) {
      step.at = Some(format_timestamp_ms(timing.start_ms));
      step.duration_ms = Some(timing.duration_ms.min(u64::from(u32::MAX)) as u32);
    }
  }
  Ok(())
}

/// Estimates natural spoken dwell duration in milliseconds for a bilingual (CJK + Latin)
/// step narration script, enforcing a readable minimum floor (`>= 1200ms` when non-empty).
#[must_use]
pub fn estimate_narration_duration_ms(narration: &str) -> u64 {
  let trimmed = narration.trim();
  if trimmed.is_empty() {
    return MIN_READABLE_STEP_MS;
  }

  let mut cjk_chars = 0u64;
  let mut latin_words = 0u64;
  let mut in_latin_word = false;
  let mut pause_ms = 0u64;

  for ch in trimmed.chars() {
    if is_cjk_char(ch) {
      cjk_chars += 1;
      in_latin_word = false;
    } else if ch.is_alphanumeric() || ch == '\'' || ch == '-' {
      if !in_latin_word {
        latin_words += 1;
        in_latin_word = true;
      }
    } else {
      in_latin_word = false;
      match ch {
        '。' | '！' | '？' | '.' | '!' | '?' | '；' | ';' => pause_ms += 220,
        '，' | '、' | ',' | ':' | '：' => pause_ms += 100,
        _ => {}
      }
    }
  }

  // ~4.2 CJK chars/sec (240 ms/char), ~2.5 English words/sec (400 ms/word), + 450 ms breathing room.
  let raw_ms = cjk_chars
    .saturating_mul(240)
    .saturating_add(latin_words.saturating_mul(400))
    .saturating_add(pause_ms)
    .saturating_add(450);

  raw_ms.clamp(MIN_READABLE_STEP_MS.max(1200), 60_000)
}

fn is_cjk_char(ch: char) -> bool {
  let cp = ch as u32;
  matches!(
    cp,
    0x3040..=0x30FF
      | 0x3400..=0x4DBF
      | 0x4E00..=0x9FFF
      | 0xAC00..=0xD7AF
      | 0xF900..=0xFAFF
  )
}

/// Formats milliseconds into canonical SubRip (`.srt`) timestamp syntax (`"HH:MM:SS,mmm"`).
#[must_use]
pub fn format_srt_timestamp_ms(ms: u64) -> String {
  let hours = ms / 3_600_000;
  let minutes = (ms / 60_000) % 60;
  let secs = (ms / 1_000) % 60;
  let rem = ms % 1_000;
  format!("{hours:02}:{minutes:02}:{secs:02},{rem:03}")
}

/// Derives a validated [`TimelineSchedule`] and matching narration [`TimelineCue`]s directly
/// from `SequenceStep.narration` scripts (respecting explicit `at`/`duration_ms` overrides).
pub fn cues_from_narration(
  doc: &Document,
) -> Result<(TimelineSchedule, Vec<TimelineCue>), TimelineError> {
  let Card::Sequence(seq) = &doc.card else {
    return Err(TimelineError::NotSequence);
  };
  if seq.steps.is_empty() {
    return Err(TimelineError::NotSequence);
  }

  let explicit_ats: Vec<Option<u64>> = seq
    .steps
    .iter()
    .map(|s| s.at.as_deref().and_then(parse_timestamp_ms))
    .collect();

  let mut step_timings = Vec::with_capacity(seq.steps.len());
  let mut cues = Vec::new();
  let mut cursor_ms = 0u64;

  for (idx, step) in seq.steps.iter().enumerate() {
    let start_ms = explicit_ats[idx].unwrap_or(cursor_ms);
    let transition_ms = effective_transition_ms(idx, step);
    let narration = step
      .narration
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(ToOwned::to_owned);

    let duration_ms = if let Some(dur) = step.duration_ms {
      u64::from(dur)
    } else if let Some(next_at) = explicit_ats.get(idx + 1).copied().flatten()
      && next_at > start_ms
    {
      next_at - start_ms
    } else if let Some(ref text) = narration {
      estimate_narration_duration_ms(text).max(u64::from(transition_ms).saturating_add(400))
    } else {
      DEFAULT_STEP_DURATION_MS
    };

    if let Some(ref text) = narration {
      cues.push(TimelineCue {
        index: cues.len() + 1,
        step_id: Some(step.id.clone()),
        start_ms,
        end_ms: start_ms.saturating_add(duration_ms),
        text: text.clone(),
      });
    }

    step_timings.push(StepTiming {
      step_index: idx,
      step_id: step.id.clone(),
      start_ms,
      duration_ms,
      transition_ms,
      bound_cue_text: narration,
    });
    cursor_ms = start_ms.saturating_add(duration_ms);
  }

  let schedule = validate_schedule(seq.fps, step_timings);
  Ok((schedule, cues))
}

/// Serializes normalized [`TimelineCue`]s into standard SubRip (`.srt`) format.
///
/// When `include_step_tags` is `true`, prefixes each cue with `[step:<id>]` for lossless
/// re-binding via [`parse_srt`] + [`bind_cues_to_document`].
#[must_use]
pub fn export_srt(cues: &[TimelineCue], include_step_tags: bool) -> String {
  use std::fmt::Write as _;

  let mut out = String::new();
  for (idx, cue) in cues.iter().enumerate() {
    let _ = writeln!(out, "{}", idx + 1);
    let _ = writeln!(
      out,
      "{} --> {}",
      format_srt_timestamp_ms(cue.start_ms),
      format_srt_timestamp_ms(cue.end_ms)
    );
    if include_step_tags && let Some(ref step_id) = cue.step_id {
      let _ = writeln!(out, "[step:{step_id}] {}", cue.text);
    } else {
      let _ = writeln!(out, "{}", cue.text);
    }
    out.push('\n');
  }
  out
}

/// Exports a machine-readable TTS synthesis manifest JSON aligned to `schedule` & `cues`,
/// directly consumable by external TTS engines (`edge-tts`, `say`, OpenAI TTS, Piper, CosyVoice)
/// and round-trip parseable by [`parse_tts_json`].
#[must_use]
pub fn export_tts_manifest_json(
  doc: &Document,
  schedule: &TimelineSchedule,
  cues: &[TimelineCue],
) -> String {
  let cue_rows: Vec<serde_json::Value> = cues
    .iter()
    .map(|c| {
      serde_json::json!({
        "index": c.index,
        "id": c.step_id,
        "start_ms": c.start_ms,
        "end_ms": c.end_ms,
        "duration_ms": c.duration_ms(),
        "text": c.text,
      })
    })
    .collect();
  serde_json::to_string_pretty(&serde_json::json!({
    "slug": doc.meta.slug,
    "title": doc.meta.title,
    "fps": schedule.fps,
    "total_duration_ms": schedule.total_duration_ms,
    "cues": cue_rows,
  }))
  .unwrap_or_else(|_| "{}".to_string())
}

/// Formats milliseconds into canonical CodeCard IR timestamp syntax (`"MM:SS.mmm"` or `"HH:MM:SS.mmm"`).
#[must_use]
pub fn format_timestamp_ms(ms: u64) -> String {
  let total_secs = ms / 1000;
  let millis = ms % 1000;
  let secs = total_secs % 60;
  let total_mins = total_secs / 60;
  let mins = total_mins % 60;
  let hours = total_mins / 60;
  if hours > 0 {
    format!("{hours:02}:{mins:02}:{secs:02}.{millis:03}")
  } else {
    format!("{mins:02}:{secs:02}.{millis:03}")
  }
}

/// Computes total discrete frame count for `total_duration_ms` at `fps` (at least 1 frame when > 0ms).
#[must_use]
pub fn compute_total_frames(total_duration_ms: u64, fps: u16) -> u32 {
  if total_duration_ms == 0 || fps == 0 {
    return 0;
  }
  let raw = ((total_duration_ms as f64) * f64::from(fps) / 1000.0).round() as u64;
  raw.max(1).min(u64::from(u32::MAX)) as u32
}

fn effective_transition_ms(idx: usize, step: &SequenceStep) -> u32 {
  if step.transition == TransitionKind::Cut
    || (idx == 0 && step.transition != TransitionKind::Typewriter)
  {
    0
  } else {
    step.transition_ms
  }
}

fn extract_step_tag(raw: &str) -> (Option<String>, String) {
  let trimmed = raw.trim();
  if let Some(start) = trimmed.find("[step:")
    && let Some(rel_end) = trimmed[start..].find(']')
  {
    let end = start + rel_end;
    let id = trimmed[start + 6..end].trim();
    let mut rest = String::with_capacity(trimmed.len());
    rest.push_str(trimmed[..start].trim_end());
    let after = trimmed[end + 1..].trim_start();
    if !rest.is_empty() && !after.is_empty() {
      rest.push(' ');
    }
    rest.push_str(after);
    if !id.is_empty() {
      return (Some(id.to_string()), rest);
    }
  }
  (None, trimmed.to_string())
}

fn parse_json_time_ms(
  obj: &serde_json::Map<String, serde_json::Value>,
  ms_key: &str,
  sec_key: &str,
  alt_ms_key: &str,
) -> Option<u64> {
  if let Some(v) = obj.get(ms_key).or_else(|| obj.get(alt_ms_key)) {
    return value_as_ms(v, true);
  }
  if let Some(v) = obj.get(sec_key) {
    return value_as_ms(v, false);
  }
  None
}

fn value_as_ms(v: &serde_json::Value, is_already_ms: bool) -> Option<u64> {
  if let Some(s) = v.as_str() {
    return parse_timestamp_ms(s);
  }
  if is_already_ms {
    v.as_u64()
      .or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f.round() as u64))
  } else {
    v.as_f64()
      .filter(|f| *f >= 0.0)
      .map(|secs| (secs * 1000.0).round() as u64)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::animate::build_storyboard;
  use crate::diagnostics::DiagnosticSeverity;
  use crate::text::{TextEngine, TextRenderMode};

  const FIXTURE_VIDEO: &str =
    include_str!("../../../../fixtures/video-auth-refactor.codecard.json");

  #[test]
  fn parses_standard_srt_with_bom_crlf_and_step_tags() {
    let srt = "\u{FEFF}1\r\n00:00:00,000 --> 00:00:02,800\r\n[step:vulnerable] 先来看一段存在时序漏洞的代码\r\n\r\n2\r\n00:00:02,800 --> 00:00:06,400\r\n[step:refactor_ct_eq] 改用 subtle::ConstantTimeEq\r\n恒定时间比较\r\n\r\n3\r\n00:00:06,400 --> 00:00:09,500\r\n[step:verify_test] 最后跑单测验证零泄露\r\n";

    let cues = parse_srt(srt).expect("parse valid srt");
    assert_eq!(cues.len(), 3);
    assert_eq!(cues[0].step_id.as_deref(), Some("vulnerable"));
    assert_eq!(cues[0].start_ms, 0);
    assert_eq!(cues[0].end_ms, 2_800);
    assert_eq!(cues[1].step_id.as_deref(), Some("refactor_ct_eq"));
    assert_eq!(cues[1].start_ms, 2_800);
    assert_eq!(cues[1].end_ms, 6_400);
    assert!(cues[1].text.contains("ConstantTimeEq"));
    assert_eq!(cues[2].end_ms, 9_500);
  }

  #[test]
  fn rejects_inverted_and_malformed_srt_blocks() {
    let bad_inverted = "1\n00:00:05,000 --> 00:00:03,000\n倒挂结束时间\n";
    assert!(parse_srt(bad_inverted).is_err());

    let bad_backwards =
      "1\n00:00:04,000 --> 00:00:06,000\n第一段\n\n2\n00:00:02,000 --> 00:00:05,000\n时间倒流\n";
    assert!(parse_srt(bad_backwards).is_err());
  }

  #[test]
  fn parses_whisper_seconds_and_edge_tts_ms_json_and_binds_to_document() {
    let whisper_json = r#"{
      "words": [
        { "word": "First", "start": 0.0, "end": 0.8 },
        { "word": "check", "start": 0.8, "end": 1.6 },
        { "word": "timing", "start": 1.6, "end": 2.6 },
        { "word": "Next", "start": 2.6, "end": 3.5 },
        { "word": "use", "start": 3.5, "end": 4.4 },
        { "word": "ct_eq", "start": 4.4, "end": 5.8 },
        { "word": "Finally", "start": 5.8, "end": 6.9 },
        { "word": "run", "start": 6.9, "end": 7.7 },
        { "word": "tests", "start": 7.7, "end": 8.9 }
      ]
    }"#;
    let cues = parse_tts_json(whisper_json).expect("parse whisper words");
    assert_eq!(cues.len(), 9);
    assert_eq!(cues[0].start_ms, 0);
    assert_eq!(cues[8].end_ms, 8_900);

    let mut doc = Document::parse(FIXTURE_VIDEO).expect("parse video doc");
    let sched = bind_cues_to_document(&doc, &cues).expect("bind cues");
    assert!(
      sched.is_valid(),
      "unexpected errors: {:?}",
      sched.diagnostics
    );
    assert_eq!(sched.steps.len(), 3);
    assert_eq!(sched.steps[0].start_ms, 0);
    assert_eq!(sched.steps[1].start_ms, 2_600);
    assert_eq!(sched.steps[2].start_ms, 5_800);
    assert_eq!(sched.total_duration_ms, 8_900);
    assert_eq!(sched.total_frames, 267);

    // Round-trip writeback into Document preserves canonical timestamps.
    apply_schedule_to_document(&mut doc, &sched).expect("apply to doc");
    let Card::Sequence(ref seq) = doc.card else {
      panic!("expected sequence");
    };
    assert_eq!(seq.steps[1].at.as_deref(), Some("00:02.600"));
    assert_eq!(seq.steps[1].duration_ms, Some(3_200));

    // Also verify Edge-TTS millisecond array format.
    let ms_json = r#"[
      { "id": "vulnerable", "start_ms": 0, "end_ms": 2500, "text": "漏洞演示" },
      { "id": "refactor_ct_eq", "start_ms": 2500, "end_ms": 6000, "text": "重构修复" },
      { "id": "verify_test", "start_ms": 6000, "end_ms": 9000, "text": "单测验证" }
    ]"#;
    let ms_cues = parse_tts_json(ms_json).expect("parse ms array");
    let ms_sched = bind_cues_to_document(&doc, &ms_cues).expect("bind ms cues");
    assert!(ms_sched.is_valid());
    assert_eq!(ms_sched.total_duration_ms, 9_000);
  }

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn detects_unreadable_short_steps_and_applies_valid_schedule_to_storyboard() {
    let doc = Document::parse(FIXTURE_VIDEO).expect("parse video");
    let short_srt = "1\n00:00:00,000 --> 00:00:00,400\n太短\n\n2\n00:00:00,400 --> 00:00:00,800\n也很短\n\n3\n00:00:00,800 --> 00:00:03,000\n正常\n";
    let cues = parse_srt(short_srt).expect("parse short srt");
    let sched = bind_cues_to_document(&doc, &cues).expect("bind");

    // Step 0 is 400ms (< 600ms warning), Step 1 is 400ms <= 650ms transition_ms (error!).
    assert!(sched.diagnostics.iter().any(
      |d| d.severity == DiagnosticSeverity::Warning && d.code == DiagnosticCode::InvalidTimeline
    ));
    assert!(!sched.is_valid());

    let mut engine = TextEngine::with_default_fonts();
    let mut sb =
      build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");
    assert!(apply_schedule_to_storyboard(&mut sb, &sched).is_err());

    // Valid SRT applies cleanly and updates storyboard duration.
    let good_srt = "1\n00:00:00,000 --> 00:00:02,000\n第一步\n\n2\n00:00:02,000 --> 00:00:05,000\n第二步\n\n3\n00:00:05,000 --> 00:00:08,000\n第三步\n";
    let good_sched = bind_cues_to_document(&doc, &parse_srt(good_srt).expect("srt")).expect("bind");
    assert!(good_sched.is_valid());
    apply_schedule_to_storyboard(&mut sb, &good_sched).expect("apply valid schedule");
    assert_eq!(sb.total_duration_ms, 8_000);
    assert_eq!(sb.steps[1].start_ms, 2_000);
    assert_eq!(sb.steps[2].duration_ms, 3_000);
  }

  #[test]
  fn narration_estimates_bilingual_pacing_and_roundtrips_srt_and_tts_manifest() {
    let en_ms =
      estimate_narration_duration_ms("Lock the mutex briefly, clone the snapshot, then drop.");
    let zh_ms =
      estimate_narration_duration_ms("在局部作用域内拷贝快照并立即释放锁，避免跨越异步挂起点。");
    assert!(
      (3_500..=7_000).contains(&en_ms),
      "unexpected en_ms: {en_ms}"
    );
    assert!(
      (5_500..=10_000).contains(&zh_ms),
      "unexpected zh_ms: {zh_ms}"
    );
    assert!(estimate_narration_duration_ms("Hi") >= 1_200);

    let yaml = r#"version: "0.1"
meta:
  slug: "narration-demo"
  title: "Narration-Driven Pacing"
card:
  kind: "sequence"
  language: "rust"
  steps:
    - id: "lock_scope"
      title: "Step 1 · Snapshot inside block"
      narration: "先在局部作用域内拷贝快照并立即释放互斥锁。"
      code: |
        let snap = { let g = mu.lock()?; g.clone() };
        tx.send(snap).await?;
      focus:
        items:
          - target: { match: "let snap =" }
    - id: "send_async"
      title: "Step 2 · Await without holding lock"
      narration: "Now safely await async I/O without holding the MutexGuard."
      focus:
        items:
          - target: { match: "tx.send(snap).await?;" }
"#;
    let doc = Document::parse(yaml).expect("parse narration doc");
    let (sched, cues) = cues_from_narration(&doc).expect("cues_from_narration");
    assert!(sched.is_valid(), "schedule errors: {:?}", sched.diagnostics);
    assert_eq!(cues.len(), 2);
    assert_eq!(cues[0].start_ms, 0);
    assert_eq!(cues[1].start_ms, cues[0].end_ms);
    assert!(cues[0].duration_ms() >= 4_000);
    assert!(cues[1].duration_ms() >= 3_500);

    let srt = export_srt(&cues, true);
    assert!(srt.contains("00:00:00,000 -->"));
    let parsed_back = parse_srt(&srt).expect("round-trip SRT parse");
    assert_eq!(parsed_back.len(), 2);
    assert_eq!(parsed_back[0].step_id.as_deref(), Some("lock_scope"));
    assert_eq!(parsed_back[1].text, cues[1].text);

    let manifest = export_tts_manifest_json(&doc, &sched, &cues);
    let parsed_tts = parse_tts_json(&manifest).expect("round-trip TTS JSON parse");
    assert_eq!(parsed_tts.len(), 2);
    assert_eq!(parsed_tts[1].step_id.as_deref(), Some("send_async"));
  }
}
