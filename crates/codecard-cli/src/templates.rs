//! Clean, 0-lint starter templates for `codecard init` and MCP `codecard_init`.

use codecard_core::ir::{
  Anchor, AnchorRange, Annotation, AnnotationPlacement, Backdrop, BackdropPreset, CameraMode,
  CameraSpec, CanvasConfig, CanvasPreset, Card, ChromeStyle, CodePane, CoverSpec, DiffCard,
  DiffMark, DiffMarkKind, DiffView, Document, FocusItem, FocusMode, FocusSpec, Meta, Overrides,
  SequenceCard, SequenceStep, ShadowStyle, SingleCard, SplitCard, SplitLayout, TerminalDock,
  ThemeConfig, ThemePreset, Tone, TransitionKind, ValueLens, WrapMode,
};
use codecard_core::{IR_VERSION, IrFormat};

/// Card kind selector accepted by CLI `init` and MCP `codecard_init`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterKind {
  Single,
  Split,
  Diff,
  Sequence,
  AlgorithmTrace,
  PromptCompare,
  LogTriage,
  SocialCarousel,
  MultiTabFlow,
}

impl StarterKind {
  /// All supported starter template kinds (core + creative v0.6 presets).
  pub const ALL: &'static [Self] = &[
    Self::Single,
    Self::Split,
    Self::Diff,
    Self::Sequence,
    Self::AlgorithmTrace,
    Self::PromptCompare,
    Self::LogTriage,
    Self::SocialCarousel,
    Self::MultiTabFlow,
  ];

  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Single => "single",
      Self::Split => "split",
      Self::Diff => "diff",
      Self::Sequence => "sequence",
      Self::AlgorithmTrace => "algorithm-trace",
      Self::PromptCompare => "prompt-compare",
      Self::LogTriage => "log-triage",
      Self::SocialCarousel => "social-carousel",
      Self::MultiTabFlow => "multi-tab-flow",
    }
  }
}

/// Builds a valid, strict-lint-clean starter [`Document`] for `kind`.
#[must_use]
pub fn starter_document(
  kind: StarterKind,
  slug: &str,
  preset: Option<CanvasPreset>,
  theme: Option<ThemePreset>,
) -> Document {
  let clean_slug = if slug.trim().is_empty() {
    "code-card".to_string()
  } else {
    slug.trim().to_string()
  };

  match kind {
    StarterKind::Single => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Avoid Holding std::sync::Mutex Across .await".to_string(),
        subtitle: Some("Drop synchronous lock guards inside a local scope".to_string()),
        caption: None,
        badges: Vec::new(),
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::Ppt16x9),
        transparent: true,
        wrap: WrapMode::Auto,
        ..CanvasConfig::default()
      },
      theme: ThemeConfig {
        preset: theme.unwrap_or(ThemePreset::TokyoNight),
        chrome: ChromeStyle::Macos,
        shadow: ShadowStyle::Layered,
        ..ThemeConfig::default()
      },
      card: Card::Single(SingleCard {
        filename: Some("src/worker.rs".to_string()),
        language: "rust".to_string(),
        line_start: 1,
        code: "pub async fn send_metric(state: &AppState, value: u64) -> Result<()> {\n  let payload = {\n    let mut guard = state.counter.lock()?;\n    *guard += value;\n    guard.snapshot()\n  };\n  state.tx.send(payload).await?;\n  Ok(())\n}\n"
          .to_string(),
        cursor: None,
        focus: Some(FocusSpec {
          mode: FocusMode::Spotlight,
          dim_opacity: None,
          context_lines: None,
          items: vec![
            FocusItem {
              target: Anchor::Range {
                range: AnchorRange {
                  start_match: "let payload = {".to_string(),
                  end_match: "};".to_string(),
                  start_occurrence: 1,
                  end_occurrence: 1,
                },
              },
              tone: Tone::Accent,
              badge: Some("1".to_string()),
              label: Some("Guard is dropped before suspending".to_string()),
            },
            FocusItem {
              target: Anchor::Match {
                pattern: "state.tx.send(payload).await?".to_string(),
                occurrence: 1,
              },
              tone: Tone::Success,
              badge: Some("2".to_string()),
              label: Some("Safe async send without holding lock".to_string()),
            },
          ],
        }),
        diff: Vec::new(),
        fold: Vec::new(),
        annotations: vec![Annotation {
          id: "snapshot".to_string(),
          target: Anchor::Match {
            pattern: "guard.snapshot()".to_string(),
            occurrence: 1,
          },
          tone: Tone::Info,
          label: "Copy lightweight snapshot".to_string(),
          placement: AnnotationPlacement::Below,
        }],
        values: Vec::new(),
        visual: None,
        terminal: Some(TerminalDock {
          command: Some("cargo check --lib".to_string()),
          output: "✓ Compiled cleanly: Future implements Send".to_string(),
          exit_code: Some(0),
          ansi: true,
        }),
      }),
      overrides: Overrides::default(),
    },
    StarterKind::Split => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Lock Scope Comparison: Before vs After".to_string(),
        subtitle: Some("Print-ready side-by-side comparison".to_string()),
        caption: None,
        badges: Vec::new(),
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::A4Print),
        transparent: false,
        wrap: WrapMode::Auto,
        ..CanvasConfig::default()
      },
      theme: ThemeConfig {
        preset: theme.unwrap_or(ThemePreset::AcademicPrint),
        chrome: ChromeStyle::Minimal,
        shadow: ShadowStyle::Layered,
        ligatures: false,
        ..ThemeConfig::default()
      },
      card: Card::Split(Box::new(SplitCard {
        layout: SplitLayout::Horizontal,
        ratio: 0.5,
        left: CodePane {
          label: "Before · Guard Across .await".to_string(),
          tone: Some(Tone::Danger),
          filename: Some("bad.rs".to_string()),
          language: "rust".to_string(),
          line_start: 1,
          code: "let mut g = state.lock()?;\n*g += 1;\ntx.send(g.read()).await?;\n".to_string(),
          cursor: None,
          focus: Some(FocusSpec {
            mode: FocusMode::Box,
            dim_opacity: None,
            context_lines: None,
            items: vec![FocusItem {
              target: Anchor::Match {
                pattern: "tx.send(g.read()).await?".to_string(),
                occurrence: 1,
              },
              tone: Tone::Danger,
              badge: Some("!".to_string()),
              label: Some("Future becomes !Send".to_string()),
            }],
          }),
          diff: Vec::new(),
          fold: Vec::new(),
          annotations: Vec::new(),
          values: Vec::new(),
        },
        right: CodePane {
          label: "After · Scoped Drop".to_string(),
          tone: Some(Tone::Success),
          filename: Some("good.rs".to_string()),
          language: "rust".to_string(),
          line_start: 1,
          code: "let snap = {\n  let mut g = state.lock()?;\n  *g += 1;\n  g.read()\n};\ntx.send(snap).await?;\n"
            .to_string(),
          cursor: None,
          focus: Some(FocusSpec {
            mode: FocusMode::Box,
            dim_opacity: None,
            context_lines: None,
            items: vec![FocusItem {
              target: Anchor::Range {
                range: AnchorRange {
                  start_match: "let snap = {".to_string(),
                  end_match: "};".to_string(),
                  start_occurrence: 1,
                  end_occurrence: 1,
                },
              },
              tone: Tone::Success,
              badge: Some("✓".to_string()),
              label: Some("Lock released before .await".to_string()),
            }],
          }),
          diff: Vec::new(),
          fold: Vec::new(),
          annotations: Vec::new(),
          values: Vec::new(),
        },
        terminal: None,
      })),
      overrides: Overrides::default(),
    },
    StarterKind::Diff => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Constant-Time Signature Verification".to_string(),
        subtitle: Some("Replace short-circuit slice equality with subtle::ConstantTimeEq".to_string()),
        caption: None,
        badges: Vec::new(),
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::Ppt16x9),
        transparent: true,
        wrap: WrapMode::Auto,
        ..CanvasConfig::default()
      },
      theme: ThemeConfig {
        preset: theme.unwrap_or(ThemePreset::GithubDark),
        chrome: ChromeStyle::Macos,
        shadow: ShadowStyle::Layered,
        ..ThemeConfig::default()
      },
      card: Card::Diff(DiffCard {
        filename: Some("src/auth.rs".to_string()),
        language: "rust".to_string(),
        line_start: 1,
        view: DiffView::WordInline,
        before: Some("pub fn verify(sig: &[u8], expected: &[u8]) -> bool {\n  sig == expected\n}\n".to_string()),
        after: Some("use subtle::ConstantTimeEq;\n\npub fn verify(sig: &[u8], expected: &[u8]) -> bool {\n  bool::from(sig.ct_eq(expected))\n}\n".to_string()),
        patch: None,
        focus: Some(FocusSpec {
          mode: FocusMode::Band,
          dim_opacity: None,
          context_lines: None,
          items: vec![FocusItem {
            target: Anchor::Match {
              pattern: "sig.ct_eq(expected)".to_string(),
              occurrence: 1,
            },
            tone: Tone::Success,
            badge: Some("1".to_string()),
            label: Some("Constant-time comparison prevents timing side channels".to_string()),
          }],
        }),
        annotations: Vec::new(),
        terminal: None,
      }),
      overrides: Overrides::default(),
    },
    StarterKind::Sequence => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Refactor Signature Check Step by Step".to_string(),
        subtitle: Some("Progressive slides and Magic Move video storyboard".to_string()),
        caption: None,
        badges: Vec::new(),
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::Video16x9),
        transparent: true,
        wrap: WrapMode::Auto,
        ..CanvasConfig::default()
      },
      theme: ThemeConfig {
        preset: theme.unwrap_or(ThemePreset::CatppuccinMocha),
        chrome: ChromeStyle::Macos,
        shadow: ShadowStyle::Layered,
        ..ThemeConfig::default()
      },
      card: Card::Sequence(SequenceCard {
        filename: Some("src/auth.rs".to_string()),
        language: "rust".to_string(),
        line_start: 1,
        fps: 30,
        progress_badge: false,
        steps: vec![
          SequenceStep {
            id: "step_1".to_string(),
            title: Some("Step 1: Identify timing side channel".to_string()),
            at: Some("00:00.000".to_string()),
            duration_ms: Some(3000),
            transition: TransitionKind::Cut,
            transition_ms: 0,
            camera: Some(CameraSpec {
              mode: CameraMode::Fit,
              zoom: None,
            }),
            cover: None,
            code: Some("pub fn verify(sig: &[u8], expected: &[u8]) -> bool {\n  sig == expected\n}\n".to_string()),
            filename: None,
            language: None,
            cursor: None,
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "sig == expected".to_string(),
                  occurrence: 1,
                },
                tone: Tone::Danger,
                badge: Some("1".to_string()),
                label: Some("Short-circuits on first mismatch".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: Vec::new(),
            visual: None,
            terminal: None,
          },
          SequenceStep {
            id: "step_2".to_string(),
            title: Some("Step 2: Switch to ConstantTimeEq".to_string()),
            at: Some("00:03.000".to_string()),
            duration_ms: Some(3500),
            transition: TransitionKind::MagicMove,
            transition_ms: 650,
            camera: Some(CameraSpec {
              mode: CameraMode::FocusZoom,
              zoom: Some(1.12),
            }),
            cover: None,
            code: Some("use subtle::ConstantTimeEq;\n\npub fn verify(sig: &[u8], expected: &[u8]) -> bool {\n  bool::from(sig.ct_eq(expected))\n}\n".to_string()),
            filename: None,
            language: None,
            cursor: None,
            focus: Some(FocusSpec {
              mode: FocusMode::Popout,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "bool::from(sig.ct_eq(expected))".to_string(),
                  occurrence: 1,
                },
                tone: Tone::Success,
                badge: Some("2".to_string()),
                label: Some("Evaluates all bytes in constant time".to_string()),
              }],
            }),
            diff: vec![DiffMark {
              target: Anchor::Match {
                pattern: "sig.ct_eq(expected)".to_string(),
                occurrence: 1,
              },
              kind: DiffMarkKind::Added,
            }],
            fold: Vec::new(),
            annotations: Vec::new(),
            values: Vec::new(),
            visual: None,
            terminal: Some(TerminalDock {
              command: Some("cargo test auth::verify".to_string()),
              output: "✓ test auth::verify ... ok".to_string(),
              exit_code: Some(0),
              ansi: true,
            }),
          },
        ],
      }),
      overrides: Overrides::default(),
    },
    StarterKind::AlgorithmTrace => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Sliding Window · Live State Trace".to_string(),
        subtitle: Some("Step-by-step variable tracking with Live Value Lenses".to_string()),
        caption: None,
        badges: Vec::new(),
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::Ppt16x9),
        transparent: true,
        wrap: WrapMode::Auto,
        ..CanvasConfig::default()
      },
      theme: ThemeConfig {
        preset: theme.unwrap_or(ThemePreset::TokyoNight),
        chrome: ChromeStyle::Macos,
        shadow: ShadowStyle::Layered,
        ..ThemeConfig::default()
      },
      card: Card::Sequence(SequenceCard {
        filename: Some("src/window.rs".to_string()),
        language: "rust".to_string(),
        line_start: 1,
        fps: 30,
        progress_badge: true,
        steps: vec![
          SequenceStep {
            id: "expand_right".to_string(),
            title: Some("Step 1 · Expand right pointer".to_string()),
            at: Some("00:00.000".to_string()),
            duration_ms: Some(3000),
            transition: TransitionKind::Cut,
            transition_ms: 0,
            camera: Some(CameraSpec {
              mode: CameraMode::Fit,
              zoom: None,
            }),
            cover: None,
            code: Some(
              "pub fn max_window(nums: &[i32], limit: i32) -> usize {\n  let (mut left, mut sum, mut best) = (0, 0, 0);\n  for right in 0..nums.len() {\n    sum += nums[right];\n    while sum > limit {\n      sum -= nums[left];\n      left += 1;\n    }\n    best = best.max(right - left + 1);\n  }\n  best\n}\n"
                .to_string(),
            ),
            filename: None,
            language: None,
            cursor: None,
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "sum += nums[right];".to_string(),
                  occurrence: 1,
                },
                tone: Tone::Info,
                badge: Some("1".to_string()),
                label: Some("Accumulate incoming element into window".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![
              ValueLens {
                target: Anchor::Match {
                  pattern: "for right in 0..nums.len()".to_string(),
                  occurrence: 1,
                },
                text: "left=0, right=2".to_string(),
                tone: Tone::Info,
                changed: false,
              },
              ValueLens {
                target: Anchor::Match {
                  pattern: "sum += nums[right];".to_string(),
                  occurrence: 1,
                },
                text: "sum = 9 (> 7)".to_string(),
                tone: Tone::Warning,
                changed: true,
              },
            ],
            visual: None,
            terminal: None,
          },
          SequenceStep {
            id: "shrink_left".to_string(),
            title: Some("Step 2 · Shrink left pointer while sum > limit".to_string()),
            at: Some("00:03.000".to_string()),
            duration_ms: Some(3200),
            transition: TransitionKind::MagicMove,
            transition_ms: 600,
            camera: Some(CameraSpec {
              mode: CameraMode::Fit,
              zoom: None,
            }),
            cover: None,
            code: None,
            filename: None,
            language: None,
            cursor: None,
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Range {
                  range: AnchorRange {
                    start_match: "while sum > limit {".to_string(),
                    end_match: "left += 1;".to_string(),
                    start_occurrence: 1,
                    end_occurrence: 1,
                  },
                },
                tone: Tone::Accent,
                badge: Some("2".to_string()),
                label: Some("Evict left element until invariant holds".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![
              ValueLens {
                target: Anchor::Match {
                  pattern: "sum -= nums[left];".to_string(),
                  occurrence: 1,
                },
                text: "sum = 6 (<= 7)".to_string(),
                tone: Tone::Success,
                changed: true,
              },
              ValueLens {
                target: Anchor::Match {
                  pattern: "left += 1;".to_string(),
                  occurrence: 1,
                },
                text: "left = 1".to_string(),
                tone: Tone::Accent,
                changed: true,
              },
            ],
            visual: None,
            terminal: None,
          },
          SequenceStep {
            id: "update_best".to_string(),
            title: Some("Step 3 · Record optimal window length".to_string()),
            at: Some("00:06.200".to_string()),
            duration_ms: Some(3000),
            transition: TransitionKind::MagicMove,
            transition_ms: 550,
            camera: Some(CameraSpec {
              mode: CameraMode::Fit,
              zoom: None,
            }),
            cover: None,
            code: None,
            filename: None,
            language: None,
            cursor: None,
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "best = best.max(right - left + 1);".to_string(),
                  occurrence: 1,
                },
                tone: Tone::Success,
                badge: Some("3".to_string()),
                label: Some("O(n) amortized — each pointer moves at most n times".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![ValueLens {
              target: Anchor::Match {
                pattern: "best = best.max(right - left + 1);".to_string(),
                occurrence: 1,
              },
              text: "best = 3".to_string(),
              tone: Tone::Success,
              changed: true,
            }],
            visual: None,
            terminal: None,
          },
        ],
      }),
      overrides: Overrides::default(),
    },
    StarterKind::PromptCompare => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Prompt Engineering · Vague vs Structured".to_string(),
        subtitle: Some("Constrain role, schema, and edge cases to eliminate hallucination".to_string()),
        caption: None,
        badges: Vec::new(),
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::Ppt16x9),
        transparent: false,
        backdrop: Some(Backdrop::Preset(BackdropPreset::Ocean)),
        wrap: WrapMode::Auto,
        ..CanvasConfig::default()
      },
      theme: ThemeConfig {
        preset: theme.unwrap_or(ThemePreset::TokyoNight),
        chrome: ChromeStyle::Macos,
        shadow: ShadowStyle::Layered,
        line_numbers: false,
        ..ThemeConfig::default()
      },
      card: Card::Split(Box::new(SplitCard {
        layout: SplitLayout::Horizontal,
        ratio: 0.44,
        left: CodePane {
          label: "Before · Vague Prompt".to_string(),
          tone: Some(Tone::Danger),
          filename: Some("naive.prompt.md".to_string()),
          language: "markdown".to_string(),
          line_start: 1,
          code: "Review this Rust PR and tell me\nif there are any issues.\n\nAlso suggest improvements and\nmake sure it is production ready.\n"
            .to_string(),
          cursor: None,
          focus: Some(FocusSpec {
            mode: FocusMode::Band,
            dim_opacity: None,
            context_lines: None,
            items: vec![FocusItem {
              target: Anchor::Match {
                pattern: "if there are any issues.".to_string(),
                occurrence: 1,
              },
              tone: Tone::Danger,
              badge: Some("!".to_string()),
              label: Some("Unbounded scope invites generic nitpicks".to_string()),
            }],
          }),
          diff: Vec::new(),
          fold: Vec::new(),
          annotations: Vec::new(),
          values: Vec::new(),
        },
        right: CodePane {
          label: "After · Contract-Driven Prompt".to_string(),
          tone: Some(Tone::Success),
          filename: Some("structured.prompt.md".to_string()),
          language: "markdown".to_string(),
          line_start: 1,
          code: "# Role\nPrincipal Rust security reviewer.\n\n# Audit Checklist\n1. MutexGuard held across `.await`\n2. Unchecked panics (`unwrap`/`expect`)\n\n# Output Schema (JSON)\n`{ severity, file, line, fix }`\n"
            .to_string(),
          cursor: None,
          focus: Some(FocusSpec {
            mode: FocusMode::Band,
            dim_opacity: None,
            context_lines: None,
            items: vec![FocusItem {
              target: Anchor::Match {
                pattern: "`{ severity, file, line, fix }`".to_string(),
                occurrence: 1,
              },
              tone: Tone::Success,
              badge: Some("✓".to_string()),
              label: Some("Deterministic JSON output for CI gates".to_string()),
            }],
          }),
          diff: Vec::new(),
          fold: Vec::new(),
          annotations: Vec::new(),
          values: Vec::new(),
        },
        terminal: None,
      })),
      overrides: Overrides::default(),
    },
    StarterKind::LogTriage => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Production Incident · Connection Pool Exhausted".to_string(),
        subtitle: Some("Spotlight root-cause ANSI log frame and remediation".to_string()),
        caption: None,
        badges: Vec::new(),
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::Ppt16x9),
        transparent: true,
        wrap: WrapMode::Auto,
        ..CanvasConfig::default()
      },
      theme: ThemeConfig {
        preset: theme.unwrap_or(ThemePreset::CatppuccinMocha),
        chrome: ChromeStyle::Terminal,
        shadow: ShadowStyle::Layered,
        line_numbers: true,
        ..ThemeConfig::default()
      },
      card: Card::Single(SingleCard {
        filename: Some("kubectl logs deploy/api-gateway -n prod".to_string()),
        language: "ansi".to_string(),
        line_start: 412,
        code: "\x1b[90m14:02:11.084\x1b[0m \x1b[32mINFO\x1b[0m  http.req method=POST path=/v1/checkout\n\x1b[90m14:02:11.209\x1b[0m \x1b[33mWARN\x1b[0m  db.pool active=32/32 wait_queue=148\n\x1b[90m14:02:14.210\x1b[0m \x1b[31mERROR\x1b[0m pool::acquire timeout after 3000ms (max_conns=32)\n\x1b[90m14:02:14.211\x1b[0m \x1b[36mHINT\x1b[0m  txn held 2.9s awaiting external webhook POST\n\x1b[90m14:02:14.212\x1b[0m \x1b[31mERROR\x1b[0m HTTP 503 Service Unavailable req_id=9f2c1a\n"
          .to_string(),
        cursor: None,
        focus: Some(FocusSpec {
          mode: FocusMode::Spotlight,
          dim_opacity: None,
          context_lines: None,
          items: vec![
            FocusItem {
              target: Anchor::Match {
                pattern: "pool::acquire timeout after 3000ms".to_string(),
                occurrence: 1,
              },
              tone: Tone::Danger,
              badge: Some("1".to_string()),
              label: Some("All 32 DB connections saturated under burst".to_string()),
            },
            FocusItem {
              target: Anchor::Match {
                pattern: "txn held 2.9s awaiting external webhook".to_string(),
                occurrence: 1,
              },
              tone: Tone::Warning,
              badge: Some("2".to_string()),
              label: Some("Root cause: outbound HTTP inside SQL transaction".to_string()),
            },
          ],
        }),
        diff: Vec::new(),
        fold: Vec::new(),
        annotations: Vec::new(),
        values: Vec::new(),
        visual: None,
        terminal: Some(TerminalDock {
          command: Some("fix: commit DB txn before dispatching webhook via outbox".to_string()),
          output: "✓ p99 latency dropped 3120ms -> 24ms · pool active 4/32".to_string(),
          exit_code: Some(0),
          ansi: true,
        }),
      }),
      overrides: Overrides::default(),
    },
    StarterKind::SocialCarousel => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Rust Async Pitfall in 3 Slides".to_string(),
        subtitle: Some("3:4 social carousel kit · cover + problem + fix".to_string()),
        caption: None,
        badges: Vec::new(),
        watermark: Some("@codecard · rust-tips".to_string()),
        alt: None,
        forbidden: Vec::new(),
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::Social3x4),
        transparent: false,
        backdrop: Some(Backdrop::Preset(BackdropPreset::Midnight)),
        wrap: WrapMode::Auto,
        ..CanvasConfig::default()
      },
      theme: ThemeConfig {
        preset: theme.unwrap_or(ThemePreset::TokyoNight),
        chrome: ChromeStyle::Macos,
        shadow: ShadowStyle::Layered,
        ..ThemeConfig::default()
      },
      card: Card::Sequence(SequenceCard {
        filename: Some("src/worker.rs".to_string()),
        language: "rust".to_string(),
        line_start: 1,
        fps: 30,
        progress_badge: true,
        steps: vec![
          SequenceStep {
            id: "cover".to_string(),
            title: None,
            at: Some("00:00.000".to_string()),
            duration_ms: Some(2500),
            transition: TransitionKind::Cut,
            transition_ms: 0,
            camera: None,
            cover: Some(CoverSpec {
              eyebrow: Some("RUST ASYNC PLAYBOOK · #01".to_string()),
              title: "Why std::sync::Mutex Breaks tokio::spawn".to_string(),
              subtitle: Some("Drop the lock guard before .await in 3 lines".to_string()),
              tags: vec![
                "Rust".to_string(),
                "Tokio".to_string(),
                "Concurrency".to_string(),
              ],
              tone: Tone::Accent,
            }),
            code: None,
            filename: None,
            language: None,
            cursor: None,
            focus: None,
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: Vec::new(),
            visual: None,
            terminal: None,
          },
          SequenceStep {
            id: "problem".to_string(),
            title: Some("Anti-Pattern · Guard held across .await".to_string()),
            at: Some("00:02.500".to_string()),
            duration_ms: Some(3200),
            transition: TransitionKind::Fade,
            transition_ms: 450,
            camera: None,
            cover: None,
            code: Some(
              "async fn push(st: &State, v: u64) {\n  let mut g = st.cnt.lock().unwrap();\n  *g += v;\n  st.tx.send(*g).await.ok();\n}\n"
                .to_string(),
            ),
            filename: None,
            language: None,
            cursor: None,
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "st.tx.send(*g).await.ok();".to_string(),
                  occurrence: 1,
                },
                tone: Tone::Danger,
                badge: Some("!".to_string()),
                label: Some("MutexGuard is !Send -> spawn fails".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: Vec::new(),
            visual: None,
            terminal: None,
          },
          SequenceStep {
            id: "solution".to_string(),
            title: Some("Fix · Scope lock and copy snapshot".to_string()),
            at: Some("00:05.700".to_string()),
            duration_ms: Some(3200),
            transition: TransitionKind::MagicMove,
            transition_ms: 600,
            camera: None,
            cover: None,
            code: Some(
              "async fn push(st: &State, v: u64) {\n  let snap = {\n    let mut g = st.cnt.lock().unwrap();\n    *g += v;\n    *g\n  };\n  st.tx.send(snap).await.ok();\n}\n"
                .to_string(),
            ),
            filename: None,
            language: None,
            cursor: None,
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Range {
                  range: AnchorRange {
                    start_match: "let snap = {".to_string(),
                    end_match: "};".to_string(),
                    start_occurrence: 1,
                    end_occurrence: 1,
                  },
                },
                tone: Tone::Success,
                badge: Some("✓".to_string()),
                label: Some("Guard drops here before suspending".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: Vec::new(),
            visual: None,
            terminal: Some(TerminalDock {
              command: Some("cargo check".to_string()),
              output: "✓ Future implements Send".to_string(),
              exit_code: Some(0),
              ansi: true,
            }),
          },
        ],
      }),
      overrides: Overrides::default(),
    },
    StarterKind::MultiTabFlow => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Full-Stack Feature · Schema -> Client -> Verify".to_string(),
        subtitle: Some("Multi-file IDE tabs with automatic per-step syntax switching".to_string()),
        caption: None,
        badges: Vec::new(),
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::Ppt16x9),
        transparent: true,
        wrap: WrapMode::Auto,
        ..CanvasConfig::default()
      },
      theme: ThemeConfig {
        preset: theme.unwrap_or(ThemePreset::Dracula),
        chrome: ChromeStyle::Tabs,
        shadow: ShadowStyle::Layered,
        ..ThemeConfig::default()
      },
      card: Card::Sequence(SequenceCard {
        filename: Some("src/schema.rs".to_string()),
        language: "rust".to_string(),
        line_start: 1,
        fps: 30,
        progress_badge: true,
        steps: vec![
          SequenceStep {
            id: "backend_schema".to_string(),
            title: Some("1. Define typed API response in Rust".to_string()),
            at: Some("00:00.000".to_string()),
            duration_ms: Some(3000),
            transition: TransitionKind::Cut,
            transition_ms: 0,
            camera: None,
            cover: None,
            code: Some(
              "#[derive(Serialize)]\npub struct OrderStatus {\n  pub order_id: String,\n  pub state: &'static str,\n}\n"
                .to_string(),
            ),
            filename: Some("src/schema.rs".to_string()),
            language: Some("rust".to_string()),
            cursor: None,
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "pub struct OrderStatus".to_string(),
                  occurrence: 1,
                },
                tone: Tone::Accent,
                badge: Some("1".to_string()),
                label: Some("Single source of truth for API payload".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: Vec::new(),
            visual: None,
            terminal: None,
          },
          SequenceStep {
            id: "frontend_client".to_string(),
            title: Some("2. Consume endpoint in TypeScript".to_string()),
            at: Some("00:03.000".to_string()),
            duration_ms: Some(3000),
            transition: TransitionKind::MagicMove,
            transition_ms: 550,
            camera: None,
            cover: None,
            code: Some(
              "export async function fetchOrder(id: string): Promise<OrderStatus> {\n  const res = await fetch(`/api/orders/${id}`);\n  return res.json();\n}\n"
                .to_string(),
            ),
            filename: Some("web/client.ts".to_string()),
            language: Some("typescript".to_string()),
            cursor: None,
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "await fetch(`/api/orders/${id}`)".to_string(),
                  occurrence: 1,
                },
                tone: Tone::Info,
                badge: Some("2".to_string()),
                label: Some("IDE tab glides to web/client.ts automatically".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: Vec::new(),
            visual: None,
            terminal: None,
          },
          SequenceStep {
            id: "smoke_verify".to_string(),
            title: Some("3. Verify end-to-end contract".to_string()),
            at: Some("00:06.000".to_string()),
            duration_ms: Some(3000),
            transition: TransitionKind::Fade,
            transition_ms: 450,
            camera: None,
            cover: None,
            code: Some(
              "curl -sf http://localhost:8080/api/orders/ord_42 | jq .\n# => { \"order_id\": \"ord_42\", \"state\": \"paid\" }\n"
                .to_string(),
            ),
            filename: Some("scripts/verify.sh".to_string()),
            language: Some("bash".to_string()),
            cursor: None,
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "ord_42".to_string(),
                  occurrence: 1,
                },
                tone: Tone::Success,
                badge: Some("3".to_string()),
                label: Some("End-to-end contract verified".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: Vec::new(),
            visual: None,
            terminal: None,
          },
        ],
      }),
      overrides: Overrides::default(),
    },
  }
}

/// Serializes a starter template in YAML or JSON.
pub fn starter_content(
  kind: StarterKind,
  slug: &str,
  preset: Option<CanvasPreset>,
  theme: Option<ThemePreset>,
  font_family: Option<&str>,
  format: IrFormat,
) -> Result<String, String> {
  let mut doc = starter_document(kind, slug, preset, theme);
  if let Some(font) = font_family.map(str::trim).filter(|s| !s.is_empty()) {
    doc.theme.font_family = Some(font.to_owned());
  }
  match format {
    IrFormat::Yaml => doc.to_yaml().map_err(|e| e.to_string()),
    IrFormat::Json => doc.to_json_pretty().map_err(|e| e.to_string()),
  }
}
