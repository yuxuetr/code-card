# CodeCard IR v0.1 Quick Reference (v0.6 Feature Set)

All top-level and nested objects enforce `deny_unknown_fields`. Unknown keys fail fast with exact `line`/`column` and `Did you mean` hints.

## Top-Level Envelope

```yaml
version: "0.1"              # required, always "0.1"
meta:
  slug: "my-card"           # optional (default "code-card"), matches {{code:<slug>}}
  title: "Card Title"       # required, non-empty
  subtitle: "..."           # optional
  caption: "..."            # optional
  watermark: "@handle"      # optional right-aligned footer attribution (collision-free with caption)
  alt: "..."                # optional (auto-synthesized if omitted)
  forbidden: []             # optional list of blocked terms
canvas:
  preset: "ppt-16x9"        # auto | ppt-16x9 | ppt-half | video-16x9 | video-9x16 | social-3x4 | square | a4-print
  width: null               # optional u32 (320..=7680)
  height: null              # optional u32 (180..=7680)
  padding: 32               # optional u32 (0..=256)
  transparent: true         # optional bool (default true; false for opaque PDF/print canvas)
  backdrop: null            # optional pure-vector gradient wallpaper: "sunset"|"ocean"|"aurora"|"midnight"|"peach"|"slate"|"mint"|"lavender"|"hyper"|"ember" OR { angle: 135, radius?: 16, stops: [{ color: "#0ea5e9", offset?: 0 }, { color: "#6366f1", offset?: 100 }] }
  font_size: null           # optional f32 (10.0..=72.0); omit for adaptive readability sizing
  min_font_size: null       # optional f32 (10.0..=48.0); defaults per preset (`social-3x4`: 20.0)
  wrap: "auto"              # none | auto | hard
  tab_size: 2               # optional u8 (1..=8)
theme:
  preset: "tokyo-night"     # Dark (13): tokyo-night | catppuccin-mocha | github-dark | dracula | nord | one-dark-pro | monokai-pro | gruvbox-dark | solarized-dark | rose-pine | kanagawa | night-owl | vitesse-dark
                            # Light (7): github-light | academic-print | catppuccin-latte | rose-pine-dawn | solarized-light | gruvbox-light | vitesse-light
  chrome: "macos"           # macos | minimal | terminal | tabs | none
  shadow: "layered"         # layered (PDF-safe default) | blur (auto-degraded in PDF) | none
  line_numbers: true        # optional bool
  ligatures: true           # optional bool (set false for academic PDFs)
  font_family: null         # optional external font family name (e.g. "Monaco", resolved locally or via --font-dir)
  tokens: {}                # optional whitelisted #RRGGBB overrides
card:
  kind: "single"            # single | split | diff | sequence
overrides: {}               # optional manual adjustments (annotations, focus_labels, viewport)
```

## Anchor Forms (4 Variants)

```yaml
{ line: 22 }
{ lines: [20, 24] }
{ match: "guard.snapshot()", occurrence: 1 } # occurrence optional (default 1)
{ range: { start_match: "let payload = {", end_match: "};" } }
```

## Focus, Annotations & Live Value Lenses (`values`)

```yaml
focus:
  mode: "spotlight"         # spotlight | band | box | popout
  dim_opacity: 0.38         # optional f32 (0.15..=1.0); dark >= 0.35, light/PDF >= 0.55
  context_lines: 2          # optional u16 (0..=20); auto-folds lines beyond N from focus
  items:                    # non-empty list
    - target: { match: "..." }
      tone: "accent"        # accent | info | warning | danger | success
      badge: "1"            # optional short marker ("1", "2", "!", "✓")
      label: "..."          # optional explanation rendered collision-free
annotations:
  - id: "unique_id"         # required, unique within card
    target: { match: "token" }
    tone: "info"
    label: "Concise token callout"
    placement: "auto"       # auto | below | right
values:                     # Live Value Lens (inline debugger/execution state pills)
  - target: { match: "sum += nums[right];" }
    text: "sum = 9 (> 7)"   # required, non-empty runtime value label
    tone: "warning"         # optional Tone (default "info")
    changed: true           # optional bool (highlights dot & emits Magic Move pulse ring)
```

## Card Kind Fields

- **`single`**: `filename?`, `language` (req), `line_start?` (1), `code` (req), `focus?`, `diff[]`, `fold[]`, `annotations[]`, `values[]`, `terminal?` (`{ command?, output, exit_code?, ansi? }`).
- **`split`**: `layout?` (`horizontal` | `vertical`), `ratio?` (`0.25..=0.75`), `left` (`CodePane`), `right` (`CodePane`), `terminal?`.
  - `CodePane`: `label` (req), `tone?`, `filename?`, `language` (req), `line_start?`, `code` (req), `focus?`, `diff[]`, `fold[]`, `annotations[]`, `values[]`.
- **`diff`**: `filename?`, `language` (req), `line_start?`, `view?` (`word-inline` | `unified`), `before` + `after` OR `patch` (mutually exclusive), `focus?`, `annotations[]`, `terminal?`.
- **`sequence`**: `filename?`, `language` (req), `line_start?`, `fps?` (`15|24|30|60`), `progress_badge?` (`bool`, renders `01 / 0N` pill), `steps[]` (`>= 2` items).
  - `SequenceStep`: `id` (req, unique), `title?`, `at?` (`"MM:SS.mmm"`), `duration_ms?` (`3000`), `transition?` (`magic-move|fade|typewriter|cut`), `transition_ms?` (`650`), `camera?` (`{ mode: "fit"|"focus-zoom", zoom?: 1.0..=2.0 }`), `cover?` (`{ eyebrow?, title, subtitle?, tags[], tone? }`, typographic cover slide), `code?` (inherits previous code step when omitted!), `filename?`, `language?` (inherits previous step when omitted; triggers multi-tab IDE chrome automatically when multiple filenames appear!), `focus?`, `diff[]`, `fold[]`, `annotations[]`, `values[]`, `terminal?`.

## Whitelisted `theme.tokens` Keys

`canvas_bg`, `card_bg`, `chrome_bg`, `terminal_bg`, `border`, `text_fg`, `gutter_fg`, `title_fg`, `subtitle_fg`, `accent`, `info`, `warning`, `danger`, `success`, `comment`, `keyword`, `string`, `number`, `function`, `type_name`, `constant`, `operator`, `variable`, `attribute`, `macro_name`, `punctuation`, `tag`.

## CLI & MCP v0.6 High-Value Flags

- **Creative Scaffolds (`codecard init <kind>`)**: `single`, `split`, `diff`, `sequence`, `algorithm-trace`, `prompt-compare`, `log-triage`, `social-carousel`, `multi-tab-flow`.
- **Zero-`ffmpeg` Motion (`codecard video render --format ...`)**: `svg-anim` (pure CSS `@keyframes`, 0 JS, 0 `<foreignObject>`), `apng` (32-bit transparent APNG with hold collapsing), `png-seq`.
- **Audio SFX & Burned Subtitles (`codecard video render`)**: `--sfx none|subtle|mechanical` (44.1 kHz PCM/WAV aligned to typewriter keystrokes & step chimes), `--burn-subtitles` (with `--srt` or `--tts-json`, pure-vector bottom safe-zone pill outside camera zoom).
- **Dual-Engine PPTX Injection (`codecard pptx inject`)**: Recognizes `{{code:<slug>}}`, `{{diagram:<slug>}}`, `{{specdraw:<slug>}}`, `{{asset:<slug>}}`, and `descr="codecard:/specdraw:/diagram:/asset:<slug>"`; supports `--specdraw <file.specdraw.yaml>`, `--specdraw-theme`, and `--asset <slug>=<path.png>`.
- **SpecDraw Video Compositing (`codecard video composite`)**: `--base` accepts `.mp4`, `.png`/`.jpg`, or `.specdraw.yaml`; `--layout overlay|pip|split-h|split-v`, `--specdraw-theme dark|light`, `--bg #RRGGBB`, and `--audio <narration.mp3|wav>` (smartly mixes with overlay SFX).

## External Timeline Sync (`--srt` / `--tts-json`)

- **SRT (`--srt narration.srt`)**: Standard SubRip (`HH:MM:SS,mmm --> HH:MM:SS,mmm`). Optional inline `[step:<step_id>]` tags bind cues directly to matching `sequence.steps[].id`; otherwise cues map monotonically across steps.
- **TTS / ASR JSON (`--tts-json words.json`)**: Accepts Whisper `{ "words": [{ "word", "start", "end" }] }` or `{ "segments": [...] }` (seconds), Edge-TTS arrays `[{ "text", "start_ms", "end_ms" }]`, or explicit `{ "cues": [{ "id", "start_ms", "end_ms", "text" }] }`.
- **Readability floor**: Steps `< 600 ms` emit an `INVALID_TIMELINE` warning; overlapping/backwards timestamps or `transition_ms >= duration_ms` emit an error.
