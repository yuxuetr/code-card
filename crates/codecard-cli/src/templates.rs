//! Clean, 0-lint starter templates for `codecard init` and MCP `codecard_init`.

use codecard_core::ir::{
  Anchor, AnchorRange, Annotation, AnnotationPlacement, Backdrop, BackdropPreset, CameraMode,
  CameraSpec, CanvasConfig, CanvasPreset, Card, ChromeStyle, CodePane, CoverSpec, DiffCard,
  DiffMark, DiffMarkKind, DiffView, Document, FocusItem, FocusMode, FocusSpec, GraphEdge,
  GraphLayoutMode, GraphNode, GraphPointer, MatrixCoord, Meta, MetaBadge, Overrides,
  PointerPosition, SequenceCard, SequenceStep, ShadowStyle, SingleCard, SplitCard, SplitLayout,
  TerminalDock, ThemeConfig, ThemePreset, Tone, TransitionKind, ValueLens, VisualArray,
  VisualCellHighlight, VisualGraph, VisualMatrix, VisualPanel, VisualPlacement, VisualPointer,
  VisualRange, VisualStack, VisualTree, VisualWidget, WrapMode,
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
  AlgorithmBinarySearch,
  AlgorithmDpKnapsack,
  AlgorithmMonotonicStack,
  AlgorithmBinaryHeap,
  AlgorithmDijkstra,
  PromptCompare,
  LogTriage,
  SocialCarousel,
  MultiTabFlow,
}

impl StarterKind {
  /// All supported starter template kinds (core + creative v0.6 + algorithm v0.7/v0.8 presets).
  pub const ALL: &'static [Self] = &[
    Self::Single,
    Self::Split,
    Self::Diff,
    Self::Sequence,
    Self::AlgorithmTrace,
    Self::AlgorithmBinarySearch,
    Self::AlgorithmDpKnapsack,
    Self::AlgorithmMonotonicStack,
    Self::AlgorithmBinaryHeap,
    Self::AlgorithmDijkstra,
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
      Self::AlgorithmBinarySearch => "algorithm-binary-search",
      Self::AlgorithmDpKnapsack => "algorithm-dp-knapsack",
      Self::AlgorithmMonotonicStack => "algorithm-monotonic-stack",
      Self::AlgorithmBinaryHeap => "algorithm-binary-heap",
      Self::AlgorithmDijkstra => "algorithm-dijkstra",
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
        allow_placeholders: false,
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
                  start_occurrence: None,
                  end_occurrence: None,
                },
              },
              tone: Tone::Accent,
              badge: Some("1".to_string()),
              label: Some("Guard is dropped before suspending".to_string()),
            },
            FocusItem {
              target: Anchor::Match {
                pattern: "state.tx.send(payload).await?".to_string(),
                occurrence: None,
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
            occurrence: None,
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
        allow_placeholders: false,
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
                occurrence: None,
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
                  start_occurrence: None,
                  end_occurrence: None,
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
        allow_placeholders: false,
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
              occurrence: None,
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
        allow_placeholders: false,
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
            narration: None,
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
                  occurrence: None,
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
            narration: None,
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
                  occurrence: None,
                },
                tone: Tone::Success,
                badge: Some("2".to_string()),
                label: Some("Evaluates all bytes in constant time".to_string()),
              }],
            }),
            diff: vec![DiffMark {
              target: Anchor::Match {
                pattern: "sig.ct_eq(expected)".to_string(),
                occurrence: None,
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
        subtitle: Some("nums = [2, 3, 1, 2, 4], limit = 7".to_string()),
        caption: None,
        badges: vec![
          MetaBadge {
            text: "Time O(n)".to_string(),
            tone: Tone::Success,
          },
          MetaBadge {
            text: "Space O(1)".to_string(),
            tone: Tone::Info,
          },
          MetaBadge {
            text: "Two Pointers".to_string(),
            tone: Tone::Accent,
          },
        ],
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
        allow_placeholders: false,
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
            narration: None,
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
              "pub fn max_win(nums: &[i32], limit: i32) -> usize {\n  let (mut l, mut sum, mut best) = (0, 0, 0);\n  for r in 0..nums.len() {\n    sum += nums[r];\n    while sum > limit {\n      sum -= nums[l];\n      l += 1;\n    }\n    best = best.max(r - l + 1);\n  }\n  best\n}\n"
                .to_string(),
            ),
            filename: None,
            language: None,
            cursor: Some(Anchor::Match {
              pattern: "sum += nums[r];".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "sum += nums[r];".to_string(),
                  occurrence: None,
                },
                tone: Tone::Info,
                badge: Some("1".to_string()),
                label: Some("Accumulate incoming element into window".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![ValueLens {
              target: Anchor::Match {
                pattern: "sum += nums[r];".to_string(),
                occurrence: None,
              },
              text: "sum = 8 (> 7)".to_string(),
              tone: Tone::Warning,
              changed: true,
            }],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("Window State".to_string()),
              note: Some("sum = 8 exceeds limit 7 -> enter shrink loop".to_string()),
              items: vec![VisualWidget::Array(VisualArray {
                label: Some("nums".to_string()),
                values: vec!["2", "3", "1", "2", "4"]
                  .into_iter()
                  .map(str::to_string)
                  .collect(),
                show_indices: true,
                pointers: vec![
                  VisualPointer {
                    name: "L".to_string(),
                    index: 0,
                    tone: Tone::Info,
                    position: PointerPosition::Top,
                  },
                  VisualPointer {
                    name: "R".to_string(),
                    index: 3,
                    tone: Tone::Accent,
                    position: PointerPosition::Top,
                  },
                ],
                ranges: vec![VisualRange {
                  start: 0,
                  end: 3,
                  label: Some("sum = 8".to_string()),
                  tone: Tone::Warning,
                }],
                highlights: vec![VisualCellHighlight {
                  index: 3,
                  tone: Tone::Warning,
                  changed: true,
                  dimmed: false,
                }],
              })],
            }),
            terminal: None,
          },
          SequenceStep {
            id: "shrink_left".to_string(),
            title: Some("Step 2 · Shrink left pointer while sum > limit".to_string()),
            narration: None,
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
            cursor: Some(Anchor::Match {
              pattern: "l += 1;".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Range {
                  range: AnchorRange {
                    start_match: "while sum > limit {".to_string(),
                    end_match: "l += 1;".to_string(),
                    start_occurrence: None,
                    end_occurrence: None,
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
                  pattern: "sum -= nums[l];".to_string(),
                  occurrence: None,
                },
                text: "sum: 8 -> 6".to_string(),
                tone: Tone::Success,
                changed: true,
              },
              ValueLens {
                target: Anchor::Match {
                  pattern: "l += 1;".to_string(),
                  occurrence: None,
                },
                text: "l: 0 -> 1".to_string(),
                tone: Tone::Info,
                changed: true,
              },
            ],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("Window State".to_string()),
              note: Some("Invariant restored: window sum 6 <= 7".to_string()),
              items: vec![VisualWidget::Array(VisualArray {
                label: Some("nums".to_string()),
                values: vec!["2", "3", "1", "2", "4"]
                  .into_iter()
                  .map(str::to_string)
                  .collect(),
                show_indices: true,
                pointers: vec![
                  VisualPointer {
                    name: "L".to_string(),
                    index: 1,
                    tone: Tone::Info,
                    position: PointerPosition::Top,
                  },
                  VisualPointer {
                    name: "R".to_string(),
                    index: 3,
                    tone: Tone::Accent,
                    position: PointerPosition::Top,
                  },
                ],
                ranges: vec![VisualRange {
                  start: 1,
                  end: 3,
                  label: Some("sum = 6".to_string()),
                  tone: Tone::Success,
                }],
                highlights: vec![VisualCellHighlight {
                  index: 0,
                  tone: Tone::Accent,
                  changed: false,
                  dimmed: true,
                }],
              })],
            }),
            terminal: None,
          },
          SequenceStep {
            id: "update_best".to_string(),
            title: Some("Step 3 · Record optimal window length".to_string()),
            narration: None,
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
            cursor: Some(Anchor::Match {
              pattern: "best = best.max(r - l + 1);".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "best = best.max(r - l + 1);".to_string(),
                  occurrence: None,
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
                pattern: "best = best.max(r - l + 1);".to_string(),
                occurrence: None,
              },
              text: "best = 3 ([1, 2, 4])".to_string(),
              tone: Tone::Success,
              changed: true,
            }],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("Window State".to_string()),
              note: Some("Best valid window [1, 2, 4] achieves length 3".to_string()),
              items: vec![VisualWidget::Array(VisualArray {
                label: Some("nums".to_string()),
                values: vec!["2", "3", "1", "2", "4"]
                  .into_iter()
                  .map(str::to_string)
                  .collect(),
                show_indices: true,
                pointers: vec![
                  VisualPointer {
                    name: "L".to_string(),
                    index: 2,
                    tone: Tone::Info,
                    position: PointerPosition::Top,
                  },
                  VisualPointer {
                    name: "R".to_string(),
                    index: 4,
                    tone: Tone::Success,
                    position: PointerPosition::Top,
                  },
                ],
                ranges: vec![VisualRange {
                  start: 2,
                  end: 4,
                  label: Some("best = 3".to_string()),
                  tone: Tone::Success,
                }],
                highlights: vec![
                  VisualCellHighlight {
                    index: 0,
                    tone: Tone::Accent,
                    changed: false,
                    dimmed: true,
                  },
                  VisualCellHighlight {
                    index: 1,
                    tone: Tone::Accent,
                    changed: false,
                    dimmed: true,
                  },
                  VisualCellHighlight {
                    index: 4,
                    tone: Tone::Success,
                    changed: true,
                    dimmed: false,
                  },
                ],
              })],
            }),
            terminal: None,
          },
        ],
      }),
      overrides: Overrides::default(),
    },
    StarterKind::AlgorithmBinarySearch => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Binary Search · Shrinking Invariant".to_string(),
        subtitle: Some("nums = [2, 5, 8, 12, 16, 23, 38], target = 16".to_string()),
        caption: None,
        badges: vec![
          MetaBadge {
            text: "Time O(log n)".to_string(),
            tone: Tone::Success,
          },
          MetaBadge {
            text: "Space O(1)".to_string(),
            tone: Tone::Info,
          },
        ],
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
        allow_placeholders: false,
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
        filename: Some("bsearch.py".to_string()),
        language: "python".to_string(),
        line_start: 1,
        fps: 30,
        progress_badge: true,
        steps: vec![
          SequenceStep {
            id: "discard_left".to_string(),
            title: Some("Step 1 · nums[3] = 12 < 16, discard left half".to_string()),
            narration: None,
            at: None,
            duration_ms: Some(2600),
            transition: TransitionKind::Cut,
            transition_ms: 0,
            camera: Some(CameraSpec {
              mode: CameraMode::Fit,
              zoom: None,
            }),
            cover: None,
            code: Some(
              "def binary_search(nums, target) -> int:\n  lo, hi = 0, len(nums) - 1\n  while lo <= hi:\n    mid = (lo + hi) // 2\n    if nums[mid] == target:\n      return mid\n    if nums[mid] < target:\n      lo = mid + 1\n    else:\n      hi = mid - 1\n  return -1\n"
                .to_string(),
            ),
            filename: None,
            language: None,
            cursor: Some(Anchor::Match {
              pattern: "lo = mid + 1".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "lo = mid + 1".to_string(),
                  occurrence: None,
                },
                tone: Tone::Accent,
                badge: Some("1".to_string()),
                label: Some("12 < 16 -> safely eliminate [0..3]".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![ValueLens {
              target: Anchor::Match {
                pattern: "lo = mid + 1".to_string(),
                occurrence: None,
              },
              text: "lo: 0 -> 4 (mid=3)".to_string(),
              tone: Tone::Info,
              changed: true,
            }],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("Sorted Array".to_string()),
              note: Some("Invariant: target lies inside closed interval nums[lo..=hi]".to_string()),
              items: vec![VisualWidget::Array(VisualArray {
                label: Some("nums".to_string()),
                values: vec!["2", "5", "8", "12", "16", "23", "38"]
                  .into_iter()
                  .map(str::to_string)
                  .collect(),
                show_indices: true,
                pointers: vec![
                  VisualPointer {
                    name: "lo".to_string(),
                    index: 4,
                    tone: Tone::Info,
                    position: PointerPosition::Top,
                  },
                  VisualPointer {
                    name: "hi".to_string(),
                    index: 6,
                    tone: Tone::Warning,
                    position: PointerPosition::Top,
                  },
                  VisualPointer {
                    name: "mid".to_string(),
                    index: 3,
                    tone: Tone::Accent,
                    position: PointerPosition::Bottom,
                  },
                ],
                ranges: vec![VisualRange {
                  start: 4,
                  end: 6,
                  label: Some("search [4..6]".to_string()),
                  tone: Tone::Accent,
                }],
                highlights: (0..=3)
                  .map(|index| VisualCellHighlight {
                    index,
                    tone: Tone::Accent,
                    changed: false,
                    dimmed: true,
                  })
                  .collect(),
              })],
            }),
            terminal: None,
          },
          SequenceStep {
            id: "hit_target".to_string(),
            title: Some("Step 2 · Converge at mid = 4 and return".to_string()),
            narration: None,
            at: None,
            duration_ms: Some(2800),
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
            cursor: Some(Anchor::Match {
              pattern: "return mid".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "return mid".to_string(),
                  occurrence: None,
                },
                tone: Tone::Success,
                badge: Some("2".to_string()),
                label: Some("Exact match nums[4] == 16 in O(log n) probes".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![ValueLens {
              target: Anchor::Match {
                pattern: "return mid".to_string(),
                occurrence: None,
              },
              text: "return 4".to_string(),
              tone: Tone::Success,
              changed: true,
            }],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("Sorted Array".to_string()),
              note: Some("lo = hi = mid = 4 hits target 16 cleanly".to_string()),
              items: vec![VisualWidget::Array(VisualArray {
                label: Some("nums".to_string()),
                values: vec!["2", "5", "8", "12", "16", "23", "38"]
                  .into_iter()
                  .map(str::to_string)
                  .collect(),
                show_indices: true,
                pointers: vec![
                  VisualPointer {
                    name: "lo".to_string(),
                    index: 4,
                    tone: Tone::Info,
                    position: PointerPosition::Top,
                  },
                  VisualPointer {
                    name: "hi".to_string(),
                    index: 4,
                    tone: Tone::Warning,
                    position: PointerPosition::Top,
                  },
                  VisualPointer {
                    name: "mid".to_string(),
                    index: 4,
                    tone: Tone::Success,
                    position: PointerPosition::Bottom,
                  },
                ],
                ranges: vec![VisualRange {
                  start: 4,
                  end: 4,
                  label: Some("found @ 4".to_string()),
                  tone: Tone::Success,
                }],
                highlights: vec![
                  VisualCellHighlight {
                    index: 0,
                    tone: Tone::Accent,
                    changed: false,
                    dimmed: true,
                  },
                  VisualCellHighlight {
                    index: 1,
                    tone: Tone::Accent,
                    changed: false,
                    dimmed: true,
                  },
                  VisualCellHighlight {
                    index: 2,
                    tone: Tone::Accent,
                    changed: false,
                    dimmed: true,
                  },
                  VisualCellHighlight {
                    index: 3,
                    tone: Tone::Accent,
                    changed: false,
                    dimmed: true,
                  },
                  VisualCellHighlight {
                    index: 4,
                    tone: Tone::Success,
                    changed: true,
                    dimmed: false,
                  },
                  VisualCellHighlight {
                    index: 5,
                    tone: Tone::Accent,
                    changed: false,
                    dimmed: true,
                  },
                  VisualCellHighlight {
                    index: 6,
                    tone: Tone::Accent,
                    changed: false,
                    dimmed: true,
                  },
                ],
              })],
            }),
            terminal: None,
          },
        ],
      }),
      overrides: Overrides::default(),
    },
    StarterKind::AlgorithmDpKnapsack => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "0/1 Knapsack · 2D DP Recurrence".to_string(),
        subtitle: Some("items = [(1,1), (2,3), (3,4)], capacity W = 4".to_string()),
        caption: None,
        badges: vec![
          MetaBadge {
            text: "Time O(n·W)".to_string(),
            tone: Tone::Accent,
          },
          MetaBadge {
            text: "2D DP".to_string(),
            tone: Tone::Success,
          },
        ],
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
        allow_placeholders: false,
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::Ppt16x9),
        transparent: true,
        wrap: WrapMode::Auto,
        ..CanvasConfig::default()
      },
      theme: ThemeConfig {
        preset: theme.unwrap_or(ThemePreset::Dracula),
        chrome: ChromeStyle::Macos,
        shadow: ShadowStyle::Layered,
        ..ThemeConfig::default()
      },
      card: Card::Sequence(SequenceCard {
        filename: Some("knapsack.py".to_string()),
        language: "python".to_string(),
        line_start: 1,
        fps: 30,
        progress_badge: true,
        steps: vec![
          SequenceStep {
            id: "row2_c3".to_string(),
            title: Some("Step 1 · Compute dp[2][3] from two predecessors".to_string()),
            narration: None,
            at: None,
            duration_ms: Some(2800),
            transition: TransitionKind::Cut,
            transition_ms: 0,
            camera: Some(CameraSpec {
              mode: CameraMode::Fit,
              zoom: None,
            }),
            cover: None,
            code: Some(
              "def knapsack(items, cap: int) -> int:\n  n = len(items)\n  dp = [[0] * (cap + 1) for _ in range(n + 1)]\n  for i, (w, v) in enumerate(items, 1):\n    for c in range(1, cap + 1):\n      skip = dp[i - 1][c]\n      take = dp[i - 1][c - w] + v if c >= w else 0\n      dp[i][c] = max(skip, take)\n  return dp[n][cap]\n"
                .to_string(),
            ),
            filename: None,
            language: None,
            cursor: Some(Anchor::Match {
              pattern: "dp[i][c] = max(skip, take)".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Range {
                  range: AnchorRange {
                    start_match: "skip = dp[i - 1][c]".to_string(),
                    end_match: "dp[i][c] = max(skip, take)".to_string(),
                    start_occurrence: None,
                    end_occurrence: None,
                  },
                },
                tone: Tone::Accent,
                badge: Some("1".to_string()),
                label: Some("max(skip=1, take=1+3) = 4".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![ValueLens {
              target: Anchor::Match {
                pattern: "dp[i][c] = max(skip, take)".to_string(),
                occurrence: None,
              },
              text: "dp[2][3] = 4".to_string(),
              tone: Tone::Accent,
              changed: true,
            }],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("DP Table dp[i][c]".to_string()),
              note: Some("dp[2][3] = max(dp[1][3]=1, dp[1][1]+3=4) = 4".to_string()),
              items: vec![VisualWidget::Matrix(VisualMatrix {
                label: Some("dp".to_string()),
                row_headers: vec!["i=0", "w1,v1", "w2,v3", "w3,v4"]
                  .into_iter()
                  .map(str::to_string)
                  .collect(),
                col_headers: vec!["c=0", "1", "2", "3", "4"]
                  .into_iter()
                  .map(str::to_string)
                  .collect(),
                rows: vec![
                  vec!["0", "0", "0", "0", "0"],
                  vec!["0", "1", "1", "1", "1"],
                  vec!["0", "1", "3", "4", "4"],
                  vec!["0", "-", "-", "-", "-"],
                ]
                .into_iter()
                .map(|r| r.into_iter().map(str::to_string).collect())
                .collect(),
                active: Some(MatrixCoord { row: 2, col: 3 }),
                sources: vec![
                  MatrixCoord { row: 1, col: 3 },
                  MatrixCoord { row: 1, col: 1 },
                ],
                highlights: Vec::new(),
                tone: Tone::Accent,
              })],
            }),
            terminal: None,
          },
          SequenceStep {
            id: "row3_c4".to_string(),
            title: Some("Step 2 · Optimal solution dp[3][4] = 5".to_string()),
            narration: None,
            at: None,
            duration_ms: Some(2800),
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
            cursor: Some(Anchor::Match {
              pattern: "return dp[n][cap]".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "return dp[n][cap]".to_string(),
                  occurrence: None,
                },
                tone: Tone::Success,
                badge: Some("2".to_string()),
                label: Some("Take items 1 + 3 -> total value 5".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![ValueLens {
              target: Anchor::Match {
                pattern: "return dp[n][cap]".to_string(),
                occurrence: None,
              },
              text: "return 5".to_string(),
              tone: Tone::Success,
              changed: true,
            }],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("DP Table dp[i][c]".to_string()),
              note: Some("dp[3][4] = max(dp[2][4]=4, dp[2][1]+4=5) = 5".to_string()),
              items: vec![VisualWidget::Matrix(VisualMatrix {
                label: Some("dp".to_string()),
                row_headers: vec!["i=0", "w1,v1", "w2,v3", "w3,v4"]
                  .into_iter()
                  .map(str::to_string)
                  .collect(),
                col_headers: vec!["c=0", "1", "2", "3", "4"]
                  .into_iter()
                  .map(str::to_string)
                  .collect(),
                rows: vec![
                  vec!["0", "0", "0", "0", "0"],
                  vec!["0", "1", "1", "1", "1"],
                  vec!["0", "1", "3", "4", "4"],
                  vec!["0", "1", "3", "4", "5"],
                ]
                .into_iter()
                .map(|r| r.into_iter().map(str::to_string).collect())
                .collect(),
                active: Some(MatrixCoord { row: 3, col: 4 }),
                sources: vec![
                  MatrixCoord { row: 2, col: 4 },
                  MatrixCoord { row: 2, col: 1 },
                ],
                highlights: Vec::new(),
                tone: Tone::Success,
              })],
            }),
            terminal: None,
          },
        ],
      }),
      overrides: Overrides::default(),
    },
    StarterKind::AlgorithmMonotonicStack => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Monotonic Stack · Daily Temperatures".to_string(),
        subtitle: Some("temps = [73, 74, 75, 71, 69, 76]".to_string()),
        caption: None,
        badges: vec![
          MetaBadge {
            text: "Time O(n)".to_string(),
            tone: Tone::Success,
          },
          MetaBadge {
            text: "Space O(n)".to_string(),
            tone: Tone::Info,
          },
        ],
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
        allow_placeholders: false,
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::Ppt16x9),
        transparent: true,
        wrap: WrapMode::Auto,
        ..CanvasConfig::default()
      },
      theme: ThemeConfig {
        preset: theme.unwrap_or(ThemePreset::Nord),
        chrome: ChromeStyle::Macos,
        shadow: ShadowStyle::Layered,
        ..ThemeConfig::default()
      },
      card: Card::Sequence(SequenceCard {
        filename: Some("daily_temps.py".to_string()),
        language: "python".to_string(),
        line_start: 1,
        fps: 30,
        progress_badge: true,
        steps: vec![
          SequenceStep {
            id: "stack_wait".to_string(),
            title: Some("Step 1 · Decreasing temperatures wait in stack".to_string()),
            narration: None,
            at: None,
            duration_ms: Some(2600),
            transition: TransitionKind::Cut,
            transition_ms: 0,
            camera: Some(CameraSpec {
              mode: CameraMode::Fit,
              zoom: None,
            }),
            cover: None,
            code: Some(
              "def daily_temps(temps: list[int]) -> list[int]:\n  ans = [0] * len(temps)\n  st: list[int] = []\n  for i, t in enumerate(temps):\n    while st and temps[st[-1]] < t:\n      j = st.pop()\n      ans[j] = i - j\n    st.append(i)\n  return ans\n"
                .to_string(),
            ),
            filename: None,
            language: None,
            cursor: Some(Anchor::Match {
              pattern: "st.append(i)".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "st.append(i)".to_string(),
                  occurrence: None,
                },
                tone: Tone::Info,
                badge: Some("1".to_string()),
                label: Some("75 > 71 > 69 keeps stack strictly decreasing".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![ValueLens {
              target: Anchor::Match {
                pattern: "st.append(i)".to_string(),
                occurrence: None,
              },
              text: "push idx 4 (69)".to_string(),
              tone: Tone::Info,
              changed: true,
            }],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("Array + Monotonic Stack".to_string()),
              note: Some("Invariant: temps along stack remain strictly decreasing".to_string()),
              items: vec![
                VisualWidget::Array(VisualArray {
                  label: Some("temps".to_string()),
                  values: vec!["73", "74", "75", "71", "69", "76"]
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
                  show_indices: true,
                  pointers: vec![VisualPointer {
                    name: "i".to_string(),
                    index: 4,
                    tone: Tone::Accent,
                    position: PointerPosition::Top,
                  }],
                  ranges: Vec::new(),
                  highlights: vec![VisualCellHighlight {
                    index: 4,
                    tone: Tone::Info,
                    changed: true,
                    dimmed: false,
                  }],
                }),
                VisualWidget::Stack(VisualStack {
                  label: Some("st".to_string()),
                  items: vec!["2:75", "3:71", "4:69"]
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
                  tone: Tone::Info,
                  changed_top: true,
                }),
              ],
            }),
            terminal: None,
          },
          SequenceStep {
            id: "stack_flush".to_string(),
            title: Some("Step 2 · 76° pops 4, 3, 2 in one sweep".to_string()),
            narration: None,
            at: None,
            duration_ms: Some(2800),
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
            cursor: Some(Anchor::Match {
              pattern: "return ans".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "return ans".to_string(),
                  occurrence: None,
                },
                tone: Tone::Success,
                badge: Some("2".to_string()),
                label: Some("Each index is pushed & popped at most once -> O(n)".to_string()),
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![ValueLens {
              target: Anchor::Match {
                pattern: "return ans".to_string(),
                occurrence: None,
              },
              text: "ans = [1, 1, 3, 2, 1, 0]".to_string(),
              tone: Tone::Success,
              changed: true,
            }],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("Array + Monotonic Stack".to_string()),
              note: Some("Resolved ans[4]=1, ans[3]=2, ans[2]=3 in O(n) total".to_string()),
              items: vec![
                VisualWidget::Array(VisualArray {
                  label: Some("temps".to_string()),
                  values: vec!["73", "74", "75", "71", "69", "76"]
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
                  show_indices: true,
                  pointers: vec![VisualPointer {
                    name: "i".to_string(),
                    index: 5,
                    tone: Tone::Success,
                    position: PointerPosition::Top,
                  }],
                  ranges: Vec::new(),
                  highlights: vec![VisualCellHighlight {
                    index: 5,
                    tone: Tone::Success,
                    changed: true,
                    dimmed: false,
                  }],
                }),
                VisualWidget::Stack(VisualStack {
                  label: Some("st".to_string()),
                  items: vec!["5:76".to_string()],
                  tone: Tone::Success,
                  changed_top: true,
                }),
              ],
            }),
            terminal: None,
          },
        ],
      }),
      overrides: Overrides::default(),
    },
    StarterKind::AlgorithmBinaryHeap => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Binary Min-Heap Sift-Up · Level-Order Tree Trace".to_string(),
        subtitle: Some("Push 1 into [2, 5, 4, 9, 7] and bubble up to root".to_string()),
        caption: None,
        badges: vec![
          MetaBadge {
            text: "Push O(log n)".to_string(),
            tone: Tone::Success,
          },
          MetaBadge {
            text: "Binary Heap".to_string(),
            tone: Tone::Accent,
          },
        ],
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
        allow_placeholders: false,
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::Ppt16x9),
        transparent: true,
        min_font_size: Some(16.0),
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
        filename: Some("src/heap.rs".to_string()),
        language: "rust".to_string(),
        line_start: 1,
        fps: 30,
        progress_badge: true,
        steps: vec![
          SequenceStep {
            id: "compare".to_string(),
            title: Some("Step 1 · Compare child i=3 (1) with parent p=1 (5)".to_string()),
            narration: None,
            at: None,
            duration_ms: Some(2400),
            transition: TransitionKind::Cut,
            transition_ms: 0,
            camera: None,
            cover: None,
            code: Some(
              "pub fn sift_up(heap: &mut Vec<i32>, val: i32) {\n  heap.push(val);\n  let mut i = heap.len() - 1;\n  while i > 0 {\n    let p = (i - 1) / 2;\n    if heap[i] >= heap[p] { break; }\n    heap.swap(i, p);\n    i = p;\n  }\n}\n"
                .to_string(),
            ),
            filename: None,
            language: None,
            cursor: Some(Anchor::Match {
              pattern: "if heap[i] >= heap[p] { break; }".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "if heap[i] >= heap[p] { break; }".to_string(),
                  occurrence: None,
                },
                tone: Tone::Accent,
                badge: None,
                label: None,
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![ValueLens {
              target: Anchor::Match {
                pattern: "let p = (i - 1) / 2;".to_string(),
                occurrence: None,
              },
              text: "i=3, p=1".to_string(),
              tone: Tone::Info,
              changed: false,
            }],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("MIN HEAP".to_string()),
              note: Some("heap[3] = 1 < heap[1] = 5 -> swap with parent".to_string()),
              items: vec![VisualWidget::Tree(VisualTree {
                label: Some("heap".to_string()),
                nodes: ["2", "5", "4", "1", "7", "8"]
                  .into_iter()
                  .map(|s| Some(s.to_string()))
                  .collect(),
                show_indices: true,
                pointers: vec![
                  VisualPointer {
                    name: "p".to_string(),
                    index: 1,
                    tone: Tone::Info,
                    position: PointerPosition::Top,
                  },
                  VisualPointer {
                    name: "i".to_string(),
                    index: 3,
                    tone: Tone::Accent,
                    position: PointerPosition::Top,
                  },
                ],
                highlights: vec![
                  VisualCellHighlight {
                    index: 1,
                    tone: Tone::Info,
                    changed: false,
                    dimmed: false,
                  },
                  VisualCellHighlight {
                    index: 3,
                    tone: Tone::Accent,
                    changed: true,
                    dimmed: false,
                  },
                ],
                active_edges: vec![3],
                tone: Tone::Accent,
              })],
            }),
            terminal: None,
          },
          SequenceStep {
            id: "swapped".to_string(),
            title: Some("Step 2 · Swap heap[3] <-> heap[1], advance i=1".to_string()),
            narration: None,
            at: None,
            duration_ms: Some(2600),
            transition: TransitionKind::MagicMove,
            transition_ms: 650,
            camera: None,
            cover: None,
            code: None,
            filename: None,
            language: None,
            cursor: Some(Anchor::Match {
              pattern: "heap.swap(i, p);".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "heap.swap(i, p);".to_string(),
                  occurrence: None,
                },
                tone: Tone::Success,
                badge: None,
                label: None,
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![ValueLens {
              target: Anchor::Match {
                pattern: "i = p;".to_string(),
                occurrence: None,
              },
              text: "i: 3 -> 1".to_string(),
              tone: Tone::Success,
              changed: true,
            }],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("MIN HEAP".to_string()),
              note: Some("1 rises to slot 1 -> next compare with root 2".to_string()),
              items: vec![VisualWidget::Tree(VisualTree {
                label: Some("heap".to_string()),
                nodes: ["2", "1", "4", "5", "7", "8"]
                  .into_iter()
                  .map(|s| Some(s.to_string()))
                  .collect(),
                show_indices: true,
                pointers: vec![
                  VisualPointer {
                    name: "p".to_string(),
                    index: 0,
                    tone: Tone::Info,
                    position: PointerPosition::Top,
                  },
                  VisualPointer {
                    name: "i".to_string(),
                    index: 1,
                    tone: Tone::Accent,
                    position: PointerPosition::Top,
                  },
                ],
                highlights: vec![
                  VisualCellHighlight {
                    index: 1,
                    tone: Tone::Success,
                    changed: true,
                    dimmed: false,
                  },
                  VisualCellHighlight {
                    index: 3,
                    tone: Tone::Info,
                    changed: true,
                    dimmed: false,
                  },
                ],
                active_edges: vec![1],
                tone: Tone::Success,
              })],
            }),
            terminal: None,
          },
        ],
      }),
      overrides: Overrides::default(),
    },
    StarterKind::AlgorithmDijkstra => Document {
      version: IR_VERSION.to_string(),
      meta: Meta {
        slug: clean_slug,
        title: "Dijkstra Shortest Path · Weighted Graph Relaxation".to_string(),
        subtitle: Some("Relax directed edges from source A across weighted graph G".to_string()),
        caption: None,
        badges: vec![
          MetaBadge {
            text: "O((V+E) log V)".to_string(),
            tone: Tone::Success,
          },
          MetaBadge {
            text: "Graph".to_string(),
            tone: Tone::Info,
          },
        ],
        watermark: None,
        alt: None,
        forbidden: Vec::new(),
        allow_placeholders: false,
      },
      canvas: CanvasConfig {
        preset: preset.unwrap_or(CanvasPreset::Ppt16x9),
        transparent: true,
        min_font_size: Some(16.0),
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
        filename: Some("src/dijkstra.py".to_string()),
        language: "python".to_string(),
        line_start: 1,
        fps: 30,
        progress_badge: true,
        steps: vec![
          SequenceStep {
            id: "relax_a".to_string(),
            title: Some("Step 1 · Pop A (d=0), relax A -> B (w=2) and A -> C (w=5)".to_string()),
            narration: None,
            at: None,
            duration_ms: Some(2400),
            transition: TransitionKind::Cut,
            transition_ms: 0,
            camera: None,
            cover: None,
            code: Some(
              "while pq:\n  d, u = heapq.heappop(pq)\n  for v, w in graph[u]:\n    if d + w < dist[v]:\n      dist[v] = d + w\n      heapq.heappush(pq, (dist[v], v))\n"
                .to_string(),
            ),
            filename: None,
            language: None,
            cursor: Some(Anchor::Match {
              pattern: "if d + w < dist[v]:".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "if d + w < dist[v]:".to_string(),
                  occurrence: None,
                },
                tone: Tone::Accent,
                badge: None,
                label: None,
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![ValueLens {
              target: Anchor::Match {
                pattern: "d, u = heapq.heappop(pq)".to_string(),
                occurrence: None,
              },
              text: "u=A, d=0".to_string(),
              tone: Tone::Success,
              changed: false,
            }],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("SHORTEST PATH".to_string()),
              note: Some("Discover B (d=2) and C (d=5) from settled source A".to_string()),
              items: vec![VisualWidget::Graph(VisualGraph {
                label: Some("G".to_string()),
                layout: GraphLayoutMode::Coords,
                directed: true,
                nodes: vec![
                  GraphNode {
                    id: "A".to_string(),
                    label: None,
                    badge: Some("d=0".to_string()),
                    x: Some(0.12),
                    y: Some(0.50),
                    tone: Some(Tone::Success),
                    changed: false,
                    dimmed: false,
                  },
                  GraphNode {
                    id: "B".to_string(),
                    label: None,
                    badge: Some("d=2".to_string()),
                    x: Some(0.48),
                    y: Some(0.18),
                    tone: Some(Tone::Accent),
                    changed: true,
                    dimmed: false,
                  },
                  GraphNode {
                    id: "C".to_string(),
                    label: None,
                    badge: Some("d=5".to_string()),
                    x: Some(0.48),
                    y: Some(0.82),
                    tone: Some(Tone::Info),
                    changed: false,
                    dimmed: false,
                  },
                  GraphNode {
                    id: "D".to_string(),
                    label: None,
                    badge: Some("d=∞".to_string()),
                    x: Some(0.88),
                    y: Some(0.50),
                    tone: None,
                    changed: false,
                    dimmed: true,
                  },
                ],
                edges: vec![
                  GraphEdge {
                    from: "A".to_string(),
                    to: "B".to_string(),
                    weight: Some("2".to_string()),
                    tone: Some(Tone::Accent),
                    active: true,
                    dimmed: false,
                  },
                  GraphEdge {
                    from: "A".to_string(),
                    to: "C".to_string(),
                    weight: Some("5".to_string()),
                    tone: None,
                    active: false,
                    dimmed: false,
                  },
                  GraphEdge {
                    from: "B".to_string(),
                    to: "D".to_string(),
                    weight: Some("3".to_string()),
                    tone: None,
                    active: false,
                    dimmed: false,
                  },
                  GraphEdge {
                    from: "C".to_string(),
                    to: "D".to_string(),
                    weight: Some("1".to_string()),
                    tone: None,
                    active: false,
                    dimmed: false,
                  },
                ],
                pointers: vec![GraphPointer {
                  name: "u".to_string(),
                  node: "A".to_string(),
                  tone: Tone::Success,
                }],
              })],
            }),
            terminal: None,
          },
          SequenceStep {
            id: "relax_b".to_string(),
            title: Some("Step 2 · Pop B (d=2), relax B -> D (dist[D] = 5)".to_string()),
            narration: None,
            at: None,
            duration_ms: Some(2600),
            transition: TransitionKind::MagicMove,
            transition_ms: 650,
            camera: None,
            cover: None,
            code: None,
            filename: None,
            language: None,
            cursor: Some(Anchor::Match {
              pattern: "dist[v] = d + w".to_string(),
              occurrence: None,
            }),
            focus: Some(FocusSpec {
              mode: FocusMode::Spotlight,
              dim_opacity: None,
              context_lines: None,
              items: vec![FocusItem {
                target: Anchor::Match {
                  pattern: "dist[v] = d + w".to_string(),
                  occurrence: None,
                },
                tone: Tone::Success,
                badge: None,
                label: None,
              }],
            }),
            diff: Vec::new(),
            fold: Vec::new(),
            annotations: Vec::new(),
            values: vec![ValueLens {
              target: Anchor::Match {
                pattern: "dist[v] = d + w".to_string(),
                occurrence: None,
              },
              text: "dist[D]: ∞ -> 5".to_string(),
              tone: Tone::Success,
              changed: true,
            }],
            visual: Some(VisualPanel {
              placement: VisualPlacement::Auto,
              title: Some("SHORTEST PATH".to_string()),
              note: Some("B settled (d=2); relaxing B -> D gives optimal dist[D] = 5".to_string()),
              items: vec![VisualWidget::Graph(VisualGraph {
                label: Some("G".to_string()),
                layout: GraphLayoutMode::Coords,
                directed: true,
                nodes: vec![
                  GraphNode {
                    id: "A".to_string(),
                    label: None,
                    badge: Some("d=0".to_string()),
                    x: Some(0.12),
                    y: Some(0.50),
                    tone: Some(Tone::Success),
                    changed: false,
                    dimmed: false,
                  },
                  GraphNode {
                    id: "B".to_string(),
                    label: None,
                    badge: Some("d=2".to_string()),
                    x: Some(0.48),
                    y: Some(0.18),
                    tone: Some(Tone::Success),
                    changed: false,
                    dimmed: false,
                  },
                  GraphNode {
                    id: "C".to_string(),
                    label: None,
                    badge: Some("d=5".to_string()),
                    x: Some(0.48),
                    y: Some(0.82),
                    tone: None,
                    changed: false,
                    dimmed: false,
                  },
                  GraphNode {
                    id: "D".to_string(),
                    label: None,
                    badge: Some("d=5".to_string()),
                    x: Some(0.88),
                    y: Some(0.50),
                    tone: Some(Tone::Accent),
                    changed: true,
                    dimmed: false,
                  },
                ],
                edges: vec![
                  GraphEdge {
                    from: "A".to_string(),
                    to: "B".to_string(),
                    weight: Some("2".to_string()),
                    tone: Some(Tone::Success),
                    active: false,
                    dimmed: false,
                  },
                  GraphEdge {
                    from: "A".to_string(),
                    to: "C".to_string(),
                    weight: Some("5".to_string()),
                    tone: None,
                    active: false,
                    dimmed: false,
                  },
                  GraphEdge {
                    from: "B".to_string(),
                    to: "D".to_string(),
                    weight: Some("3".to_string()),
                    tone: Some(Tone::Accent),
                    active: true,
                    dimmed: false,
                  },
                  GraphEdge {
                    from: "C".to_string(),
                    to: "D".to_string(),
                    weight: Some("1".to_string()),
                    tone: None,
                    active: false,
                    dimmed: false,
                  },
                ],
                pointers: vec![GraphPointer {
                  name: "u".to_string(),
                  node: "B".to_string(),
                  tone: Tone::Accent,
                }],
              })],
            }),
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
        allow_placeholders: false,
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
                occurrence: None,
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
                occurrence: None,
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
        allow_placeholders: false,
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
                occurrence: None,
              },
              tone: Tone::Danger,
              badge: Some("1".to_string()),
              label: Some("All 32 DB connections saturated under burst".to_string()),
            },
            FocusItem {
              target: Anchor::Match {
                pattern: "txn held 2.9s awaiting external webhook".to_string(),
                occurrence: None,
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
        allow_placeholders: false,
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
            narration: None,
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
            narration: None,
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
                  occurrence: None,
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
            narration: None,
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
                    start_occurrence: None,
                    end_occurrence: None,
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
        allow_placeholders: false,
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
            narration: None,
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
                  occurrence: None,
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
            narration: None,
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
                  occurrence: None,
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
            narration: None,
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
                  pattern: "/api/orders/ord_42".to_string(),
                  occurrence: None,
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
