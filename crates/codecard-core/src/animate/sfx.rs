//! Pure-Rust procedural PCM/WAV sound-effect synthesizer (`--sfx none|subtle|mechanical`).
//!
//! Generates lightweight, royalty-free 16-bit 44.1 kHz mono WAV audio directly from a
//! [`Storyboard`] with zero external crates and zero subprocess dependencies (fully
//! `wasm32-unknown-unknown` compatible):
//! - Aligns crisp keystroke clicks/taps precisely to `TransitionKind::Typewriter` character
//!   reveal timestamps (with deterministic subtle pitch variation and anti-buzz spacing).
//! - Aligns gentle chime / whoosh cues to multi-step transition boundaries.

use std::f32::consts::TAU;

use serde::{Deserialize, Serialize};

use crate::ir::TransitionKind;
use crate::layout::PaneRow;

use super::storyboard::Storyboard;

/// Standard output audio sample rate (44.1 kHz, universally supported by FFmpeg/NLEs).
pub const SFX_SAMPLE_RATE: u32 = 44_100;

/// Procedural sound-effect style preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SfxPreset {
  #[default]
  None,
  /// Soft damped wooden key taps + gentle warm harmonic step chimes.
  Subtle,
  /// Crisp tactile mechanical switch click + low-end keycap thock + two-tone step chime.
  Mechanical,
}

impl SfxPreset {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::None => "none",
      Self::Subtle => "subtle",
      Self::Mechanical => "mechanical",
    }
  }

  /// Parses CLI / MCP SFX preset names.
  #[must_use]
  pub fn parse_name(raw: &str) -> Option<Self> {
    match raw.trim().to_ascii_lowercase().as_str() {
      "none" | "off" | "mute" => Some(Self::None),
      "subtle" | "soft" => Some(Self::Subtle),
      "mechanical" | "mech" | "click" => Some(Self::Mechanical),
      _ => None,
    }
  }
}

/// Scheduled procedural audio event on the storyboard timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SfxEventKind {
  Keystroke { variant: u32 },
  StepTransition,
}

/// Timestamped sound event aligned to a [`Storyboard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SfxEvent {
  pub time_ms: u64,
  pub kind: SfxEventKind,
}

/// Synthesized RIFF/WAVE binary and scheduling metadata.
#[derive(Debug, Clone)]
pub struct SfxSynthResult {
  pub wav_bytes: Vec<u8>,
  pub sample_rate: u32,
  pub duration_ms: u64,
  pub event_count: usize,
}

/// Extracts deterministic [`SfxEvent`]s aligned to every typewriter keystroke and step switch.
#[must_use]
pub fn schedule_storyboard_sfx(storyboard: &Storyboard) -> Vec<SfxEvent> {
  let mut events = Vec::new();
  const MIN_KEY_GAP_MS: u64 = 42;

  for (idx, step) in storyboard.steps.iter().enumerate() {
    if idx > 0 {
      events.push(SfxEvent {
        time_ms: step.start_ms,
        kind: SfxEventKind::StepTransition,
      });
    }

    if step.transition == TransitionKind::Typewriter && step.transition_ms > 0 {
      let total_chars = count_step_visible_chars(step);
      if total_chars > 0 {
        let dur_ms = u64::from(step.transition_ms);
        let mut last_key_ms: Option<u64> = None;
        for ch_idx in 0..total_chars {
          let offset_ms = ((ch_idx as u64) * dur_ms) / (total_chars as u64);
          let t_ms = step.start_ms.saturating_add(offset_ms);
          if last_key_ms.is_none_or(|prev| t_ms >= prev.saturating_add(MIN_KEY_GAP_MS)) {
            events.push(SfxEvent {
              time_ms: t_ms,
              kind: SfxEventKind::Keystroke {
                variant: (ch_idx as u32).wrapping_mul(2_654_435_761),
              },
            });
            last_key_ms = Some(t_ms);
          }
        }
      }
    }
  }

  events.sort_by_key(|e| e.time_ms);
  events
}

fn count_step_visible_chars(step: &super::storyboard::StoryboardStep) -> usize {
  let Some(pane) = step.layout.panes.first() else {
    return step.code.chars().filter(|c| !c.is_whitespace()).count();
  };
  let mut count = 0usize;
  for row in &pane.rows {
    if let PaneRow::Code(c) = row {
      for run in &c.runs {
        count += run.text.chars().filter(|ch| !ch.is_whitespace()).count();
      }
    }
  }
  count
}

/// Synthesizes a 16-bit 44.1 kHz mono RIFF/WAVE track for `storyboard` under `preset`.
///
/// Returns `None` when `preset == SfxPreset::None`.
#[must_use]
pub fn synthesize_storyboard_sfx(
  storyboard: &Storyboard,
  preset: SfxPreset,
) -> Option<SfxSynthResult> {
  if preset == SfxPreset::None {
    return None;
  }

  let duration_ms = storyboard.total_duration_ms.max(200);
  let total_samples = (duration_ms
    .saturating_mul(u64::from(SFX_SAMPLE_RATE))
    .div_ceil(1000))
  .max(1) as usize;
  let mut mix = vec![0.0f32; total_samples];
  let events = schedule_storyboard_sfx(storyboard);

  for ev in &events {
    let start_sample = ((ev.time_ms.saturating_mul(u64::from(SFX_SAMPLE_RATE))) / 1000) as usize;
    if start_sample >= mix.len() {
      continue;
    }
    match ev.kind {
      SfxEventKind::Keystroke { variant } => {
        render_keystroke(&mut mix, start_sample, preset, variant);
      }
      SfxEventKind::StepTransition => {
        render_step_chime(&mut mix, start_sample, preset);
      }
    }
  }

  let wav_bytes = encode_pcm16_mono_wav(&mix, SFX_SAMPLE_RATE);
  Some(SfxSynthResult {
    wav_bytes,
    sample_rate: SFX_SAMPLE_RATE,
    duration_ms,
    event_count: events.len(),
  })
}

fn render_keystroke(mix: &mut [f32], start: usize, preset: SfxPreset, variant: u32) {
  let sr = SFX_SAMPLE_RATE as f32;
  // Deterministic +-6% pitch offset so consecutive keystrokes sound organic.
  let jitter = 0.94 + ((variant & 0xFF) as f32 / 255.0) * 0.12;
  let mut lcg = variant ^ 0x9E37_79B9;
  let mut next_noise = || -> f32 {
    lcg = lcg.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    ((lcg >> 16) as f32 / 32_768.0) - 1.0
  };

  match preset {
    SfxPreset::None => {}
    SfxPreset::Subtle => {
      // Soft damped macOS-style wooden key tap (~18 ms).
      let len = (sr * 0.018) as usize;
      for i in 0..len {
        let Some(slot) = mix.get_mut(start + i) else {
          break;
        };
        let t = i as f32 / sr;
        let env = (-t * 240.0).exp() * (t * 2000.0).min(1.0);
        let freq = (520.0 - 260.0 * (t / 0.018).min(1.0)) * jitter;
        let body = (TAU * freq * t).sin();
        let transient = next_noise() * (-t * 950.0).exp() * 0.28;
        *slot += (body * 0.72 + transient) * env * 0.16;
      }
    }
    SfxPreset::Mechanical => {
      // Crisp tactile mechanical switch: snappy 4ms click + 24ms low-end housing thock.
      let len = (sr * 0.028) as usize;
      for i in 0..len {
        let Some(slot) = mix.get_mut(start + i) else {
          break;
        };
        let t = i as f32 / sr;
        let attack = (t * 4000.0).min(1.0);
        let click = (TAU * 2_450.0 * jitter * t).sin() * (-t * 680.0).exp() * 0.45;
        let burst = next_noise() * (-t * 900.0).exp() * 0.35;
        let thock = (TAU * 185.0 * jitter * t).sin() * (-t * 145.0).exp() * 0.65;
        *slot += (click + burst + thock) * attack * 0.24;
      }
    }
  }
}

fn render_step_chime(mix: &mut [f32], start: usize, preset: SfxPreset) {
  let sr = SFX_SAMPLE_RATE as f32;
  match preset {
    SfxPreset::None => {}
    SfxPreset::Subtle => {
      // Warm gentle harmonic rise (~110 ms).
      let len = (sr * 0.11) as usize;
      for i in 0..len {
        let Some(slot) = mix.get_mut(start + i) else {
          break;
        };
        let t = i as f32 / sr;
        let env = (-t * 32.0).exp() * (t * 180.0).min(1.0);
        let f1 = 523.25; // C5
        let f2 = 659.25; // E5
        let sig = (TAU * f1 * t).sin() * 0.65 + (TAU * f2 * t).sin() * 0.35;
        *slot += sig * env * 0.14;
      }
    }
    SfxPreset::Mechanical => {
      // Crisp two-tone confirmation click-chime (~85 ms).
      let len = (sr * 0.085) as usize;
      for i in 0..len {
        let Some(slot) = mix.get_mut(start + i) else {
          break;
        };
        let t = i as f32 / sr;
        let env = (-t * 42.0).exp() * (t * 350.0).min(1.0);
        let base = if t < 0.025 { 440.0 } else { 660.0 };
        let sig = (TAU * base * t).sin() * 0.7 + (TAU * (base * 2.0) * t).sin() * 0.3;
        *slot += sig * env * 0.18;
      }
    }
  }
}

/// Encodes mono floating-point audio samples (`-1.0..=1.0`, soft-limited via `tanh`) into a
/// standard 44-byte header + 16-bit signed little-endian PCM RIFF/WAVE binary.
#[must_use]
pub fn encode_pcm16_mono_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
  let data_bytes = (samples.len() as u32).saturating_mul(2);
  let riff_size = 36u32.saturating_add(data_bytes);
  let byte_rate = sample_rate.saturating_mul(2);

  let mut out = Vec::with_capacity(44 + data_bytes as usize);
  out.extend_from_slice(b"RIFF");
  out.extend_from_slice(&riff_size.to_le_bytes());
  out.extend_from_slice(b"WAVE");
  out.extend_from_slice(b"fmt ");
  out.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
  out.extend_from_slice(&1u16.to_le_bytes()); // audio format = 1 (PCM)
  out.extend_from_slice(&1u16.to_le_bytes()); // num channels = 1 (mono)
  out.extend_from_slice(&sample_rate.to_le_bytes());
  out.extend_from_slice(&byte_rate.to_le_bytes());
  out.extend_from_slice(&2u16.to_le_bytes()); // block align = 2 bytes
  out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample = 16
  out.extend_from_slice(b"data");
  out.extend_from_slice(&data_bytes.to_le_bytes());

  for &s in samples {
    let limited = (s * 1.15).tanh() * 0.85;
    let pcm = (limited * 32_767.0).round().clamp(-32_768.0, 32_767.0) as i16;
    out.extend_from_slice(&pcm.to_le_bytes());
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::animate::build_storyboard;
  use crate::ir::Document;
  use crate::text::{TextEngine, TextRenderMode};

  #[cfg(feature = "bundled-fonts")]
  #[test]
  fn synthesizes_valid_wav_aligned_to_typewriter_and_step_switches() {
    let yaml = r#"version: "0.1"
meta:
  slug: "sfx-demo"
  title: "SFX Alignment Test"
canvas:
  preset: "ppt-16x9"
card:
  kind: "sequence"
  language: "rust"
  steps:
    - id: "s1"
      duration_ms: 1500
      transition: "typewriter"
      transition_ms: 900
      code: |
        fn main() {
          println!("hello");
        }
    - id: "s2"
      duration_ms: 1500
      transition: "magic-move"
      transition_ms: 500
      code: |
        fn main() {
          println!("hello, world!");
        }
"#;
    let mut engine = TextEngine::with_default_fonts();
    let doc = Document::from_yaml(yaml).expect("parse sfx doc");
    let sb = build_storyboard(&doc, &mut engine, TextRenderMode::UsvgExact).expect("storyboard");

    assert!(synthesize_storyboard_sfx(&sb, SfxPreset::None).is_none());

    let res = synthesize_storyboard_sfx(&sb, SfxPreset::Mechanical).expect("mechanical wav");
    assert_eq!(res.sample_rate, SFX_SAMPLE_RATE);
    assert_eq!(res.duration_ms, 3000);
    assert!(
      res.event_count >= 10,
      "expected typewriter keystrokes + step chime, got {}",
      res.event_count
    );
    assert_eq!(&res.wav_bytes[0..4], b"RIFF");
    assert_eq!(&res.wav_bytes[8..12], b"WAVE");
    assert_eq!(&res.wav_bytes[12..16], b"fmt ");
    assert_eq!(&res.wav_bytes[36..40], b"data");

    // Verify PCM stream is non-silent (contains actual synthesized waveforms).
    let pcm_bytes = &res.wav_bytes[44..];
    let max_abs = pcm_bytes
      .as_chunks::<2>()
      .0
      .iter()
      .map(|&[lo, hi]| i16::from_le_bytes([lo, hi]).unsigned_abs())
      .max()
      .unwrap_or(0);
    assert!(max_abs > 1_000, "expected audible peaks, got {max_abs}");

    let subtle = synthesize_storyboard_sfx(&sb, SfxPreset::Subtle).expect("subtle wav");
    assert_eq!(subtle.wav_bytes.len(), res.wav_bytes.len());
  }
}
