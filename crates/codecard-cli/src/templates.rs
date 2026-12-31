//! Clean, 0-lint starter templates for `codecard init` and MCP `codecard_init`.

use codecard_core::ir::{
  Anchor, AnchorRange, Annotation, AnnotationPlacement, CameraMode, CameraSpec, CanvasConfig,
  CanvasPreset, Card, ChromeStyle, CodePane, DiffCard, DiffMark, DiffMarkKind, DiffView, Document,
  FocusItem, FocusMode, FocusSpec, Meta, Overrides, SequenceCard, SequenceStep, ShadowStyle,
  SingleCard, SplitCard, SplitLayout, TerminalDock, ThemeConfig, ThemePreset, Tone, TransitionKind,
  WrapMode,
};
use codecard_core::{IR_VERSION, IrFormat};

/// Card kind selector accepted by CLI `init` and MCP `codecard_init`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterKind {
  Single,
  Split,
  Diff,
  Sequence,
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
