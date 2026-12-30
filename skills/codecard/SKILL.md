---
name: codecard
license: MIT
description: >-
  Generate pixel-exact, publication-grade technical code cards (`single`,
  `split`, `diff`) and transparent AI video code animations (`sequence` with
  Magic Move, focus-zoom camera, gliding spotlight, typewriter, and SRT/TTS
  sync) from a single declarative IR (`.codecard.yaml` / `.codecard.json`)
  using the Pure-Rust `codecard` CLI or stdio MCP server. Eliminates code
  hallucination, broken indentation, missing CJK/monospace fonts, and clipping
  across SVG, high-DPI transparent PNG, zero-raster vector PDF, standalone
  16:9 PPTX decks, in-place `.pptx` template placeholder injection
  (`{{code:<slug>}}` / `descr="codecard:<slug>"`), transparent PNG sequences,
  and Alpha-channel videos (ProRes 4444 `.mov`, WebM VP9 Alpha `.webm`, `.mp4`,
  plus `codecard video composite`). Use whenever the user asks to create code
  slides for a PPT/Keynote deck, code figures for a PDF or paper, Before/After
  code comparisons, syntax-highlighted Diff cards, or transparent animated code
  overlays for technical videos.
---

# `CodeCard` — AI-Native Declarative Code Cards & Transparent Video Animations

Write **semantic code intent only** (`.codecard.yaml` or `.codecard.json`); never ask an image/video model to paint code pixels and never calculate pixel coordinates by hand. Let `codecard` (CLI or stdio MCP Server) perform pure-Rust `syntect`+`two-face` (199 languages + ANSI) highlighting, `cosmic-text` mixed CJK/monospace shaping, adaptive readability layout, 13-gate deterministic self-checking, pure-vector rendering, and parallel Alpha-channel video generation.

## 0. Environment Check

Check whether the `codecard` CLI or MCP server is available:

```bash
command -v codecard && codecard info --json
```

If using MCP, call `codecard_schema` (`include_schema: false`) to confirm server readiness and view supported presets/themes/modes.

## 1. Choose the Right Card Kind, Preset & Theme

| Goal | `card.kind` | Recommended `canvas.preset` | Recommended `theme.preset` |
| :--- | :--- | :--- | :--- |
| Keynote / PPT code slide | `single` | `ppt-16x9` (or `ppt-half`) | `tokyo-night` / `dracula` / `one-dark-pro` / `nord` |
| Before vs After / Dual-language | `split` | `ppt-16x9` or `a4-print` | `academic-print` / `vitesse-light` (PDF) / `tokyo-night` (PPT) |
| Bugfix / Refactor / PR review | `diff` | `ppt-16x9` | `github-dark` / `gruvbox-dark` (`view: "word-inline"`) |
| Step-by-step slides / video storyboard | `sequence` | `video-16x9` / `video-9x16` / `ppt-16x9` | `catppuccin-mocha` / `night-owl` / `kanagawa` / `rose-pine` |
| Technical blog / README card | `single` | `auto` | `vitesse-dark` / `github-light` / `catppuccin-latte` / `solarized-light` |

*(20 built-in WCAG-AA themes: 13 dark + 7 light — see `references/ir-quickref.md` or `codecard_schema`.)*

### Key Authoring Principles
1. **Prefer semantic anchors over hand-counted line numbers**: Use `{ match: "snippet" }` and `{ range: { start_match: "...", end_match: "..." } }` in `focus`, `diff`, `fold`, and `annotations` so you never miscount lines.
2. **Use `focus` deliberately for single/multi-line emphasis**:
   - `mode: "spotlight"` (default): dims surrounding context, highlights focused lines with a 4px accent bar + tinted band (best for PPT/video).
   - `mode: "band"`: highlights focused lines without dimming context (best for `diff`).
   - `mode: "box"`: crisp rounded vector outline around each focus group (best for `a4-print` light PDF).
   - `mode: "popout"`: lifts key 1–3 lines into an elevated focus card (best for high-impact emphasis).
   - Combine `context_lines: 2` with `focus` to auto-fold long boilerplate into `··· K lines hidden ···`.
   - Use multiple `focus.items[]` with `badge: "1"` / `"2"` and concise `label` strings for multi-point walkthroughs.
3. **Avoid unsupported color emojis** (`🚀`, `⚠️`): Use crisp vector-safe Unicode glyphs (`✓`, `✗`, `⚠`, `→`, `①`) to prevent `MISSING_GLYPH`.
4. **PDF print cleanliness & creator attribution**: Set `canvas.preset: "a4-print"`, `canvas.transparent: false`, `theme.preset: "academic-print"`, `theme.ligatures: false`, and `theme.shadow: "layered"` (guarantees 0 raster XObjects in PDF). Optional `canvas.backdrop` gradients (`sunset`, `ocean`, `aurora`, `midnight`, `peach`, `slate`, `mint`, `lavender`, `hyper`, `ember`, or custom `{ angle, stops }`) and `meta.watermark` (right-aligned footer signature, collision-free with `meta.caption`) also compile to pure vectors with 0 raster XObjects and auto-embed titles for WCAG-AA legibility. For synced narration videos, pass `--srt <file.srt> --write-timeline` (or MCP `codecard_video` `write_timeline: true`) to persist aligned `at`/`duration_ms` timings straight back to the IR.
5. **Custom code fonts (`Monaco`, `Fira Code`, `Maple Mono CN`, etc.) & default theme memory**: Built-in SIL OFL 1.1 `JetBrains Mono` + `Inter` + `Noto Sans SC` work offline out of the box. Locally installed monospace fonts (e.g. `Monaco`) resolve on demand via `theme.font_family`, `--font Monaco`, or `codecard fonts set Monaco`. Similarly, manage the 20 WCAG-AA built-in themes and 10 gradient backdrops via `codecard themes list|set|unset`, `CODECARD_THEME`, or global `--theme <preset>` (precedence: `--theme` > IR `theme.preset` > `CODECARD_THEME` > `~/.config/codecard/config.yaml` > `tokyo-night`). Missing requested fonts trigger `FONT_NOT_FOUND`.

Consult [references/ir-quickref.md](references/ir-quickref.md) for the exact field reference and [examples/](examples/) for 4 strict-validated templates.

## 2. Mandatory 3-Step Self-Healing Workflow (1–2 Turns to Zero Warnings)

### Step 1 — Scaffold or Author IR
Start from a clean 0-lint scaffold via CLI or MCP:

```bash
codecard init single --slug tokio-mutex --preset ppt-16x9 --theme tokyo-night -o card.codecard.yaml
```

*(MCP: call `codecard_init` with `kind`, `slug`, `preset`, `theme`, `out_path`.)*

### Step 2 — Strict Validation & Safe Auto-Fix
Always run strict validation before delivering final outputs:

```bash
codecard validate card.codecard.yaml --strict --json
```

If any error or warning is reported:
- For `fixable: true` diagnostics (`LINE_OVERFLOW`, `ANNOTATION_COLLISION`, `ORPHAN_OVERRIDE`), run:
  ```bash
  codecard validate card.codecard.yaml --fix --strict --json
  ```
- For non-auto-fixable diagnostics, apply the `suggestion` directly (see Repair Table below) and re-validate until `ok: true`, `error_count: 0`, `warning_count: 0`.

### Step 3 — Render & Visual Self-Inspection
Export to SVG, 2×/3× transparent PNG, pure-vector PDF (single step `--step N` or unified multi-page handout `--all-steps`), or 16:9 PPTX:

```bash
codecard render card.codecard.yaml --format svg,png,pdf,pptx --scale 2.0 -o ./out --strict --json
# Multi-page pure-vector PDF handout for a `sequence` card (0 raster images):
codecard render evolution.codecard.json --format pdf --all-steps -o handout.pdf --strict --json
```

When using MCP, pass **`include_png_preview: true`** to `codecard_render` (with local `path` instead of pasting huge inline strings; pass `all_steps: true` for multi-page `sequence` PDFs) to inspect the actual rendered PNG image visually and confirm typography, contrast, and focus hierarchy before handing off to the user.

For existing PDFs or Markdown/Slidev/Marp documents, MCP also exposes **`codecard_pdf`** (`action: "info"` / `"overlay"` for lossless 0-raster Form XObject placement) and **`codecard_md`** (`mode: "write"` / `"check"` for fenced ` ```codecard ` blocks).

## 2.5 Zero-Transcription Source & Git Extraction (`from-file`)

Whenever the target code already exists in a local file or Git commit, **never retype code from memory** — extract exact slices, Git diffs, or multi-commit histories directly into IR:

```bash
# Single line-sliced card with semantic focus (preserves real line numbers & strips common indent)
codecard from-file src/worker.rs --lines 18..=28 --focus "guard.snapshot()" --preset ppt-16x9 -o card.codecard.yaml

# Real Git diff card (HEAD~1..HEAD, STAGED, WORKTREE, or single commit SHA)
codecard from-file src/auth.rs --git HEAD~1..HEAD -o diff.codecard.yaml

# Multi-commit Git history -> Magic Move sequence (video + progressive PPTX)
codecard from-file src/auth.rs --git HEAD~3..HEAD --sequence --preset video-16x9 -o evolution.codecard.yaml
```

*(MCP: call `codecard_from_file` with `file`, optional `lines` / `git` / `sequence` / `focus`.)*

## 3. Existing `.pptx` Template In-Place Injection Workflow

When the user already has a presentation deck (`deck.pptx`) with placeholder boxes containing `{{code:<slug>}}` text or alt-text `descr="codecard:<slug>"`:

```bash
# 1. Discover every code placeholder and its exact 300 DPI pixel budget
codecard pptx scan deck.pptx --json

# 2. Author one .codecard.yaml per slug (set meta.slug to match the slot)
# 3. Validate all cards strictly, then inject 300 DPI transparent PNGs in-place
codecard pptx inject deck.pptx card1.codecard.yaml card2.codecard.yaml -o deck-filled.pptx --scale 3.0 --json
```

*(MCP: use `codecard_pptx` with `action: "scan"` followed by `action: "inject"`.)*

## 4. AI Video Code Animation, SRT/TTS Sync & Alpha Compositing Workflow

Never ask a video diffusion model to render code text. Author a `card.kind: "sequence"` IR (single source of truth for **both** 1-step-per-slide PPTX decks and transparent video overlays):

1. **Authoring `sequence` best practices**:
   - Omit `code` on subsequent steps to inherit the previous step's code cleanly when only shifting `focus`, `annotations`, or `terminal` (cross-step font size, gutter `code_x`, and top window edge stay pixel-locked automatically).
   - Use `transition: "magic-move"` (token-level LCS glide + smooth spotlight band sliding + card morphing), `"typewriter"` (UTF-8 CJK/ASCII character-by-character reveal with live caret), `"fade"`, or `"cut"`.
   - Use `camera: { mode: "focus-zoom", zoom: 1.12 }` for crisp vector close-ups on `video-16x9` (1920×1080) or `video-9x16` (1080×1920) without clipping callouts or blurring text.
2. **Validate with optional SRT / TTS JSON narration sync**:
   ```bash
   codecard validate demo.codecard.json --srt narration.srt --strict --json
   # or word-level Whisper / Edge-TTS JSON timestamps:
   codecard validate demo.codecard.json --tts-json words.json --strict --json
   ```
3. **Render transparent Alpha animation (or zero-dependency PNG sequence)**:
   ```bash
   # WebM VP9 Alpha (compact, ideal for FFmpeg / web / Remotion)
   codecard video render demo.codecard.json --format webm-alpha --srt narration.srt -o code.webm --strict --json

   # ProRes 4444 Alpha (lossless, ideal for Premiere / DaVinci / FCPX / CapCut)
   codecard video render demo.codecard.json --format prores-alpha -o code.mov --strict --json

   # Pure-Rust zero-dependency PNG sequence (works even without ffmpeg)
   codecard video render demo.codecard.json --format png-seq -o ./frames --strict --json
   ```
4. **Composite transparent code animation onto a talking-head / screencast base video** (preserves base audio & zero dark halos):
   ```bash
   codecard video composite --base speaker.mp4 --overlay code.webm --position center --start 2.0 -o final.mp4 --json
   ```

*(MCP: use `codecard_video` with `action: "render"` + `include_keyframe_preview: true` to visually inspect mid-transition frames, then `action: "composite"` to overlay onto a base video.)*

## 5. Quick Diagnostic Repair Reference (All 13 Gates)

| Code | Auto-fix | Immediate Fix |
| :--- | :---: | :--- |
| `IR_SCHEMA_ERROR` | No | Follow `line`/`column` and `Did you mean` hint; verify keys in `references/ir-quickref.md` |
| `UNSUPPORTED_LANGUAGE` | No | Apply suggested grammar name or use `ansi` / `text` |
| `ANCHOR_NOT_FOUND` | No | Copy exact substring from `Closest line (LN): ...` hint |
| `EMPTY_CODE` | No | Provide non-empty `code`, `before`+`after`, or `patch` (mutually exclusive) |
| `LINE_OVERFLOW` | Yes | Run `--fix` (switches `canvas.wrap: "auto"`) or widen `canvas.width` |
| `FONT_BELOW_MIN` | No | Add `focus.context_lines: 2`, `fold`, shorten snippet, or split into `sequence` |
| `EXCESSIVE_DENSITY` | No | Fold boilerplate via `focus.context_lines` or split into a multi-step `sequence` |
| `MISSING_GLYPH` | No | Replace color emoji / `U+FE0F` with `✓`, `✗`, `⚠`, `→`, or pass `--font-dir` |
| `ANNOTATION_COLLISION` | Yes | Run `--fix` (moves colliding callouts to non-overlapping `below` rows) |
| `CONTRAST_BELOW_AA` | No | Raise `focus.dim_opacity` (`>= 0.38` dark, `>= 0.58` light/PDF) or use built-in preset |
| `ORPHAN_OVERRIDE` | Yes | Run `--fix` or `codecard fmt --prune-overrides --write` |
| `FORBIDDEN_TERM` | No | Remove matched term listed in `meta.forbidden` |
| `INVALID_TIMELINE` | No | Ensure `>= 2` steps, monotonic `at` (`MM:SS.mmm`), and `transition_ms < duration_ms` |

## 6. Optional `PostToolUse` Auto-Validation Hook

Wire [hooks/post-tool-use-validate.sh](hooks/post-tool-use-validate.sh) into your agent's `PostToolUse` hook for `Write`/`Edit` tools so every edit to `*.codecard.yaml` / `*.codecard.json` is automatically strict-checked immediately after save.
