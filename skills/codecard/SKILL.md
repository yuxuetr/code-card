---
name: codecard
license: MIT
description: >-
  Generate pixel-exact, publication-grade technical code cards (`single`,
  `split`, `diff`), algorithm walkthroughs (complexity `meta.badges`, debugger
  `▶` `cursor`, 8 pure-vector data-structure `visual` widgets — `array`,
  `matrix`, `stack`, `queue`, `map`, `list`, `tree`, `graph` — plus
  zero-hallucination `trace.jsonl` compilation via `codecard trace import` /
  `codecard_trace`),
  and transparent AI video code animations (`sequence` with Magic Move,
  focus-zoom camera, gliding spotlight, typewriter, Live Value Lenses, IDE
  multi-file tabs, 3:4 social carousels, procedural SFX, burned subtitles, and
  SRT/TTS sync) from a single declarative IR (`.codecard.yaml` /
  `.codecard.json`) using the Pure-Rust `codecard` CLI or stdio MCP server.
  Eliminates code hallucination, broken indentation, missing CJK/monospace
  fonts, and clipping across SVG, high-DPI transparent PNG, zero-raster vector
  PDF, standalone 16:9 PPTX decks, in-place `.pptx` dual-engine template
  injection (`{{code:<slug>}}` + SpecDraw `{{diagram:<slug>}}` + `{{asset:<slug>}}`),
  zero-`ffmpeg` animated SVG & transparent APNG, transparent PNG sequences,
  and Alpha-channel videos (ProRes 4444 `.mov`, WebM VP9 Alpha `.webm`, `.mp4`,
  plus `codecard video composite` with SpecDraw split-screen / PiP layouts &
  audio mixing). Use whenever the user asks to create code slides for a
  PPT/Keynote deck, code figures for a PDF or paper, Before/After code or
  Prompt comparisons, syntax-highlighted Diff or incident-log cards, 3:4 social
  carousels, algorithm walkthroughs & data-structure state visualizations, or
  transparent animated code overlays for technical videos.
---

# `CodeCard` — AI-Native Declarative Code Cards & Transparent Video Animations

Write **semantic code intent only** (`.codecard.yaml` or `.codecard.json`); never ask an image/video model to paint code pixels and never calculate pixel coordinates by hand. Let `codecard` (CLI or stdio MCP Server) perform pure-Rust `syntect`+`two-face` (199 languages + ANSI) highlighting, `cosmic-text` mixed CJK/monospace shaping, adaptive readability layout, 15-gate deterministic self-checking, pure-vector rendering, zero-`ffmpeg` animated SVG / APNG export, procedural SFX + pure-vector subtitle burning, and parallel Alpha-channel video generation.

## 0. Environment Check

Check whether the `codecard` CLI or MCP server is available:

```bash
command -v codecard && codecard info --json
```

If using MCP, call `codecard_schema` (`include_schema: false`) to confirm server readiness and view supported presets/themes/modes.

## 1. Choose the Right Card Kind, Creative Template, Preset & Theme

| Goal | `codecard init` Template (`card.kind`) | Recommended `canvas.preset` | Recommended `theme.preset` |
| :--- | :--- | :--- | :--- |
| Keynote / PPT code slide | `single` | `ppt-16x9` (or `ppt-half`) | `tokyo-night` / `dracula` / `one-dark-pro` / `nord` |
| Before vs After / Dual-language | `split` | `ppt-16x9` or `a4-print` | `academic-print` / `vitesse-light` (PDF) / `tokyo-night` (PPT) |
| Bugfix / Refactor / PR review | `diff` | `ppt-16x9` | `github-dark` / `gruvbox-dark` (`view: "word-inline"`) |
| Step-by-step slides / video storyboard | `sequence` | `video-16x9` / `video-9x16` / `ppt-16x9` | `catppuccin-mocha` / `night-owl` / `kanagawa` / `rose-pine` |
| Algorithm · Sliding Window / Two Pointers | `algorithm-trace` (`sequence` + `visual` `array`) | `ppt-16x9` / `video-16x9` | `tokyo-night` / `catppuccin-mocha` |
| Algorithm · Binary Search | `algorithm-binary-search` (`array` + stacked pointers) | `ppt-16x9` / `video-16x9` | `tokyo-night` / `ocean` |
| Algorithm · 2D Dynamic Programming | `algorithm-dp-knapsack` (`matrix` + dep arrows) | `ppt-16x9` / `video-16x9` | `dracula` / `catppuccin-mocha` |
| Algorithm · Monotonic Stack / Queue | `algorithm-monotonic-stack` (`array` + `stack`) | `ppt-16x9` / `video-16x9` | `nord` / `tokyo-night` |
| Prompt Engineering Before vs After | `prompt-compare` (`split`) | `ppt-16x9` + `backdrop: "ocean"` | `tokyo-night` / `dracula` |
| Production ANSI log / incident triage | `log-triage` (`single`, `ansi`) | `ppt-16x9` (`chrome: "terminal"`) | `catppuccin-mocha` / `github-dark` |
| Xiaohongshu / 3:4 social carousel | `social-carousel` (`sequence` + `cover`) | `social-3x4` (`1080×1440`) | `tokyo-night` + `backdrop: "midnight"` |
| Cross-file full-stack walkthrough | `multi-tab-flow` (`sequence` + `tabs`) | `ppt-16x9` (`chrome: "tabs"`) | `dracula` / `one-dark-pro` |
| Technical blog / README card | `single` or `svg-anim` | `auto` | `vitesse-dark` / `github-light` / `catppuccin-latte` |

*(20 built-in WCAG-AA themes: 13 dark + 7 light — see [references/ir-quickref.md](references/ir-quickref.md) or `codecard_schema`.)*

### Key Authoring Principles
1. **Prefer semantic anchors over hand-counted line numbers**: Use `{ match: "snippet" }` and `{ range: { start_match: "...", end_match: "..." } }` in `focus`, `diff`, `fold`, `annotations`, and `values` so you never miscount lines.
2. **Use `focus` deliberately for single/multi-line emphasis**:
   - `mode: "spotlight"` (default): dims surrounding context, highlights focused lines with a 4px accent bar + tinted band (best for PPT/video).
   - `mode: "band"`: highlights focused lines without dimming context (best for `diff` & `prompt-compare`).
   - `mode: "box"`: crisp rounded vector outline around each focus group (best for `a4-print` light PDF).
   - `mode: "popout"`: lifts key 1–3 lines into an elevated focus card (best for high-impact emphasis).
   - Combine `context_lines: 2` with `focus` to auto-fold long boilerplate into `··· K lines hidden ···`.
3. **v0.6 / v0.7 / v0.8 Expressive & Algorithm Walkthrough Features**:
   - **Algorithm Visual Dock (`visual` + `cursor` + `meta.badges`)**: Attach complexity pills (`Time O(n)`, `Space O(1)`), a dedicated pure-vector `▶` execution `cursor` that glides across lines during Magic Move, and a deterministic pure-vector data-structure dock (`array`, `matrix`, `stack`, `queue`, `map`, `list`, `tree`, `graph`, plus invariant `note`). Landscape canvases auto-dock `right`; portrait / `a4-print` / wide arrays auto-fall back to `bottom` to protect `min_font_size`.
   - **Live Value Lenses (`values[]`)**: Attach debugger-style runtime state pills (`{ target, text: "sum = 6", tone: "success", changed: true }`) inline at line ends (with automatic below-line collision folding and Magic Move pulse rings when `changed: true`).
   - **Social Carousel Kit (`social-3x4` + `cover` + `progress_badge: true`)**: Author Slide 1 as a typographic cover (`cover: { eyebrow, title, subtitle, tags, tone }`) and subsequent steps as locked-geometry code slides with an automatic `01 / 03` page pill — one `sequence` IR exports pixel-locked `--all-steps` PNGs and 0-raster multi-page PDFs.
   - **Multi-File IDE Tabs (`chrome: "tabs"` + per-step `language`)**: Switch files (`src/schema.rs` → `web/client.ts` → `scripts/verify.sh`) across `sequence` steps with automatic language highlighting and gliding active tab transitions.
4. **Avoid unsupported color emojis** (`🚀`, `⚠️`): Use crisp vector-safe Unicode glyphs (`✓`, `✗`, `⚠`, `→`, `①`) to prevent `MISSING_GLYPH`.
5. **PDF print cleanliness & custom fonts**: Set `canvas.preset: "a4-print"`, `canvas.transparent: false`, `theme.preset: "academic-print"`, `theme.ligatures: false`, and `theme.shadow: "layered"` (guarantees 0 raster XObjects in PDF). Optional `canvas.backdrop` gradients and `meta.watermark` also stay 100% pure vector. Built-in `JetBrains Mono` + `Inter` + `Noto Sans SC` work offline; local monospace fonts (e.g. `Monaco`) resolve via `theme.font_family`, `--font Monaco`, or `codecard fonts set Monaco`.

Consult [references/ir-quickref.md](references/ir-quickref.md) for the exact field reference and [examples/](examples/) for strict-validated templates.

## 2. Mandatory 3-Step Self-Healing Workflow (1–2 Turns to Zero Warnings)

### Step 1 — Scaffold or Author IR
Start from any of the 14 clean 0-lint scaffolds via CLI or MCP:

```bash
codecard init single --slug tokio-mutex --preset ppt-16x9 --theme tokyo-night -o card.codecard.yaml
# Algorithm walkthrough scaffolds (with meta.badges, cursor ▶, values, and visual dock):
codecard init algorithm-binary-search --slug bsearch -o bsearch.codecard.yaml
codecard init algorithm-dp-knapsack --slug knapsack -o knapsack.codecard.yaml
codecard init algorithm-monotonic-stack --slug temps -o temps.codecard.yaml
codecard init algorithm-binary-heap --slug heap -o heap.codecard.yaml
codecard init algorithm-dijkstra --slug dijkstra -o dijkstra.codecard.yaml
# Creative scaffolds:
codecard init social-carousel --slug rust-async-tips -o carousel.codecard.yaml
codecard init multi-tab-flow --slug fullstack-order -o flow.codecard.yaml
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
Export to SVG, 2×/3× transparent PNG (single step or `--all-steps` carousel), pure-vector PDF (single step or `--all-steps` handout), or 16:9 PPTX:

```bash
codecard render card.codecard.yaml --format svg,png,pdf,pptx --scale 2.0 -o ./out --strict --json
# 3:4 Social Carousel -> pixel-locked PNG slides + 0-raster multi-page PDF:
codecard render carousel.codecard.yaml --format png,pdf --all-steps --scale 2.0 -o ./slides --strict --json
```

When using MCP, pass **`include_png_preview: true`** to `codecard_render` (with local `path`) to visually inspect typography, contrast, and focus hierarchy before handing off to the user.

For existing PDFs or Markdown/Slidev/Marp documents, MCP also exposes **`codecard_pdf`** (`action: "info"` / `"overlay"` for lossless 0-raster Form XObject placement) and **`codecard_md`** (`mode: "write"` / `"check"` for fenced ` ```codecard ` blocks).

## 2.5 Zero-Transcription Source & Git Extraction (`from-file`)

Whenever target code already exists in a local file or Git commit, **never retype code from memory**:

```bash
# Single line-sliced card with semantic focus (preserves real line numbers & strips common indent)
codecard from-file src/worker.rs --lines 18..=28 --focus "guard.snapshot()" --preset ppt-16x9 -o card.codecard.yaml

# Real Git diff card (HEAD~1..HEAD, STAGED, WORKTREE, or single commit SHA)
codecard from-file src/auth.rs --git HEAD~1..HEAD -o diff.codecard.yaml

# Multi-commit Git history -> Magic Move sequence (video + progressive PPTX + animated SVG)
codecard from-file src/auth.rs --git HEAD~3..HEAD --sequence --preset video-16x9 -o evolution.codecard.yaml
```

*(MCP: call `codecard_from_file` with `file`, optional `lines` / `git` / `sequence` / `focus`.)*

## 2.6 Algorithm Walkthrough Playbook (Zero-Hallucination `trace.jsonl` Pipeline)

Whenever the user asks to explain an algorithm, LeetCode problem, DP recurrence, pointer invariant, or data-structure operation, **NEVER mentally simulate more than 4 steps of DP tables or pointer indices**:

1. **Run real code to emit `trace.jsonl`**:
   ```bash
   # Print the exact 10-line Python / JS / Rust emitter template if needed
   codecard trace schema
   # Execute your algorithm script to capture ground-truth states per line
   python3 run_trace.py > algo.trace.jsonl
   ```
2. **Compile deterministically to `.codecard.yaml`** (auto-diffs `vars` into `old -> new` Value Lenses, auto-marks changed cells with `changed: true`, synthesizes verified semantic `match` anchors + `cursor`, and optionally deduplicates or prepends a cover slide):
   ```bash
   codecard trace import algo.trace.jsonl \
     --source algo.py \
     --preset ppt-16x9 \
     --dedup \
     --max-steps 8 \
     -o algo.codecard.yaml --json
   ```
   *(MCP: call the 11th tool **`codecard_trace`** with `action: "schema"` or `action: "import"`, passing `path` or inline `trace_jsonl` + optional `source_path` / `dedup` / `max_steps` / `with_cover`.)*
3. **Zero-instrumentation multi-language recording (Python, JS/TS & stdio DAP)**:
   ```bash
   # Python (.py) via stdlib sys.settrace (zero deps, zero edits to source):
   codecard trace record algo.py --fn binary_search --args '[[1,3,5,7,9,11], 7]' \
     --watch lo,mid,hi --visual 'array:nums(lo,mid,hi)' --max-steps 6 -o algo.codecard.yaml

   # JavaScript / TypeScript (.js/.mjs/.cjs/.ts/.mts) via zero-port Node.js V8 inspector:
   codecard trace record algo.ts --fn binarySearch --args '[[1,3,5,7,9,11], 7]' \
     --watch lo,mid,hi --visual 'array:nums(lo,mid,hi)' --max-steps 6 -o algo.codecard.yaml

   # Go / Rust / C++ via any standard stdio DAP adapter (--dap-cmd 'dlv dap' / 'lldb-dap'):
   codecard trace record main.go --dap-cmd 'dlv dap' --dap-program ./main \
     --fn binarySearch --watch lo,mid,hi --visual 'array:nums(lo,mid,hi)' -o algo.codecard.yaml
   ```
   Runs unmodified source files (or MCP `codecard_trace` with `action: "record"` + optional `runtime` / `dap_cmd` / `dap_program` / `dap_launch_json`), extracts verbatim source lines, records post-execution snapshots, and compiles a strict-valid `.codecard.yaml` guaranteed to pass `--source-root`.
4. **Polish teaching notes & strict-validate**: Refine step `title` and `visual.note` invariants, then run `codecard validate algo.codecard.yaml --strict --verify-render --json` (checks all 24 gates including `VISUAL_OUT_OF_BOUNDS`, `VISUAL_DENSITY_EXCEEDED`, `AMBIGUOUS_ANCHOR`, and `RENDER_INVARIANT_VIOLATION`).
4. **Trees & Graphs — Built-In `tree`/`graph` vs `SpecDraw`**:
   - Use `codecard` `visual` for all **8** deterministic structures (`array`, `matrix`, `stack`, `queue`, `map`, `list`, `tree` `<= 15` level-order slots / depth `<= 4` for Binary Heaps & BSTs, and `graph` `<= 10` nodes / `<= 20` edges for Dijkstra / BFS / TopoSort with intra-frame swap flight & relaxation pulses).
   - For large graphs (`> 10` nodes), arbitrary deep trees (`> 4` levels), or system architecture diagrams, draw the topology in `SpecDraw` (`.specdraw.yaml`) and combine via `codecard video composite --base graph.specdraw.yaml --overlay algo.webm --layout split-h` or `codecard pptx inject deck.pptx algo.codecard.yaml --specdraw graph.specdraw.yaml`.
5. **Single Source → Multi-Deliverable Output**: From that one validated `.codecard.yaml`, export an offline interactive HTML courseware player (`codecard render algo.codecard.yaml --format html-player [--embed] -o algo.html`), progressive `.pptx` slides, 0-raster multi-page `.pdf` handouts (`--all-steps`), 3:4 social carousels (`--with-cover`), zero-`ffmpeg` `svg-anim`/`apng` README animations, and 1080p Alpha/MP4 explainer videos (`--sfx` + `--burn-subtitles`).

## 3. Existing `.pptx` Dual-Engine Template Injection (`CodeCard` × `SpecDraw`)

When the user has a presentation deck (`deck.pptx`) with placeholder boxes containing `{{code:<slug>}}`, `{{diagram:<slug>}}`, `{{specdraw:<slug>}}`, `{{asset:<slug>}}`, or alt-text `descr="codecard:<slug>"` / `descr="specdraw:<slug>"`:

```bash
# 1. Discover every code, diagram, and asset placeholder with exact 300 DPI pixel budgets
codecard pptx scan deck.pptx --json

# 2. Inject CodeCards, SpecDraw architecture diagrams, and PNG assets in a single atomic pass
codecard pptx inject deck.pptx \
  card1.codecard.yaml card2.codecard.yaml \
  --specdraw system-arch.specdraw.yaml \
  --specdraw-theme light \
  --asset brand-badge=./logo.png \
  -o deck-filled.pptx --scale 3.0 --json
```

*(MCP: call `codecard_pptx` with `action: "scan"`, then `action: "inject"` with `card_paths`, `specdraw_paths`, `specdraw_theme`, and `assets`. If `specdraw` CLI is absent, pre-render PNGs and pass them via `--asset <slug>=<file.png>`.)*

## 4. AI Video Animation, Lightweight Zero-`ffmpeg` Motion, SFX, Subtitles & Compositing

Never ask a video diffusion model to render code text. Author one `card.kind: "sequence"` IR to drive **all** static, lightweight web, and pro video outputs:

1. **Zero-`ffmpeg` Pure-Rust Lightweight Motion (GitHub README, Docs, Blogs, Chat)**:
   ```bash
   # Zero-JS, zero-<foreignObject> CSS @keyframes animated SVG (respects prefers-reduced-motion)
   codecard video render demo.codecard.json --format svg-anim -o demo.anim.svg --strict --json

   # 32-bit transparent APNG with automatic hold-frame duration collapsing
   codecard video render demo.codecard.json --format apng --fps 15 -o demo.apng --strict --json
   ```
2. **Short-Form Ready Video with Procedural SFX & Pure-Vector Burned Subtitles**:
   ```bash
   # Sync steps to SRT/TTS, burn bilingual bottom safe-zone pure-vector captions, and synthesize
   # royalty-free mechanical keystroke & step-chime audio (--sfx none|subtle|mechanical):
   codecard video render demo.codecard.json \
     --format webm-alpha \
     --srt narration.srt \
     --write-timeline \
     --burn-subtitles \
     --sfx mechanical \
     -o code.webm --strict --json
   ```
   *(Also supports `--format prores-alpha` `.mov`, `--format mp4`, `--format gif`, and zero-dependency `--format png-seq` which writes companion `sfx.wav` + copy-paste `ffmpeg` command.)*
3. **Composite Code Animation with Talking-Head Video or SpecDraw Diagram (`overlay` / `pip` / `split-h` / `split-v` + `--audio`)**:
   ```bash
   # Left: SpecDraw dark architecture diagram | Right: Transparent Magic Move code animation | Audio: narration + SFX mixed
   codecard video composite \
     --base arch.specdraw.yaml \
     --overlay code.webm \
     --layout split-h \
     --specdraw-theme dark \
     --audio narration.mp3 \
     -o tech-explainer.mp4 --json

   # Picture-in-Picture corner overlay onto a talking-head video
   codecard video composite --base speaker.mp4 --overlay code.webm --layout pip --position bottom-right --start 2.0 -o final.mp4 --json
   ```

*(MCP: use `codecard_video` with `action: "render"` + `sfx` + `burn_subtitles` + `include_keyframe_preview: true`, then `action: "composite"` with `layout`, `base_path`, `overlay_path`, and `audio_path`.)*

## 5. Cross-Tool AI Agent Orchestration Playbook (`SpecDraw` × `CodeCard` × Git × TTS × Markdown)

When asked to deliver a complete technical presentation, architecture review package, or explainer video, combine tools deterministically instead of generating raster images:

1. **Architecture + Code Keynote Deck (`.pptx`)**:
   - Author system topology in `arch.specdraw.yaml` (`specdraw validate --strict`) + real code slices via `codecard from-file` (`codecard validate --strict`).
   - Run `codecard pptx inject template.pptx *.codecard.yaml --specdraw arch.specdraw.yaml -o final-deck.pptx`.
2. **Git Refactor / Multi-File PR → Explainer Short Video (`.mp4`)**:
   - Single-file commit evolution: `codecard from-file src/auth.rs --git HEAD~3..HEAD --sequence --preset video-16x9 -o refactor.codecard.yaml`.
   - Multi-file PR / commit storyboard (Cover + IDE multi-file tabs + focused diff hunks): `codecard from-file . --git HEAD~1..HEAD --multi-file --max-steps 6 -o pr.codecard.yaml` (or MCP `codecard_from_file` with `multi_file: true`).
   - Align with narration SRT/TTS or `step.narration` (`--emit-srt` / `--tts-cmd`) + SFX + burned subtitles: `codecard video render refactor.codecard.yaml --format webm-alpha --srt script.srt --burn-subtitles --sfx mechanical -o refactor.webm`.
   - Pair side-by-side with system diagram + voiceover: `codecard video composite --base arch.specdraw.yaml --overlay refactor.webm --layout split-h --audio voiceover.mp3 -o explainer.mp4`.
3. **Living Engineering Docs & CI Gate (`.md` / `.mdx` / Slidev / Marp)**:
   - Embed fenced ` ```specdraw ` and ` ```codecard ` blocks in Markdown; fence attributes support `format=svg|png|svg-anim|apng|html-player` (responsive `<iframe>`) and `dual-theme` (`light=github-light dark=tokyo-night` emitting `<picture>` with `prefers-color-scheme: dark`). Run `specdraw md docs/ --write` + `codecard md docs/ --write [--dual-theme]`, and enforce zero staleness in CI with `--check --strict`.

## 6. Quick Diagnostic Repair Reference (All 24 Gates)

Run `codecard validate <path-or-dir> [--recursive] --strict --verify-render [--source-root .] --json` to enforce every AI-safety gate, or `codecard validate --explain <CODE>` (or `all`) for full repair instructions.

| Code | Auto-fix | Immediate Fix |
| :--- | :---: | :--- |
| `IR_SCHEMA_ERROR` | No | Follow `line`/`column` and `Did you mean` hint; verify safe `meta.slug` and `references/ir-quickref.md` |
| `DUPLICATE_KEY` | No | Merge or remove duplicate YAML/JSON mapping key at reported first & repeated line numbers |
| `IR_SYNTAX_HYGIENE` | Yes | Run `--fix` to strip stray Markdown fences (```` ```yaml ````), fix leading YAML Tabs, and quote `version: "1.0"` (or `"0.1"`) |
| `UNSUPPORTED_LANGUAGE` | No | Apply suggested grammar name or use `ansi` / `text` |
| `ANCHOR_NOT_FOUND` | No | Copy exact substring from `Closest line (LN): ...` hint |
| `AMBIGUOUS_ANCHOR` | No | Lengthen `match`/`range` substring to be unique, or explicitly set `occurrence: 1` (lists all matched lines) |
| `EMPTY_CODE` | No | Provide non-empty `code`, `cover` (sequence step), `before`+`after`, or `patch` |
| `PLACEHOLDER_CONTENT` | No | Replace LLM truncation/placeholders (`// ...`, `# ...`, `FIXME`, `<YOUR_...>`) with real code, or set `meta.allow_placeholders: true` |
| `DEAD_FIELD` | Yes | Run `--fix` to strip ignored code-pane fields (`code`/`focus`/`visual`/...) from `cover` steps |
| `REDUNDANT_STEP` | No | Mutate code/focus/cursor/values/visual/title/camera between consecutive `sequence` steps or merge them |
| `LINE_OVERFLOW` | Yes | Run `--fix` (switches `canvas.wrap: "auto"`) or widen `canvas.width` |
| `FONT_BELOW_MIN` | No | Add `focus.context_lines: 2`, `fold`, shorten snippet, or split into `sequence` |
| `EXCESSIVE_DENSITY` | No | Fold boilerplate via `focus.context_lines` or split into a multi-step `sequence` |
| `MISSING_GLYPH` | No | Replace color emoji / `U+FE0F` with `✓`, `✗`, `⚠`, `→`, or pass `--font-dir` |
| `FONT_NOT_FOUND` | No | Pass `--font-file`/`--font-dir`, install font locally, or run `codecard fonts` |
| `ANNOTATION_COLLISION` | Yes | Run `--fix` (moves colliding callouts to non-overlapping `below` rows) |
| `CONTRAST_BELOW_AA` | No | Raise `focus.dim_opacity` (`>= 0.38` dark, `>= 0.58` light/PDF) or use built-in preset |
| `ORPHAN_OVERRIDE` | Yes | Run `--fix` or `codecard fmt --prune-overrides --write` |
| `FORBIDDEN_TERM` | No | Remove matched term listed in `meta.forbidden` (checked across title, code, labels, values, cover) |
| `INVALID_TIMELINE` | No | Ensure `>= 2` steps, unique `id`, monotonic `at` (`MM:SS.mmm`), and `transition_ms < duration_ms` |
| `VISUAL_OUT_OF_BOUNDS` | No | Fix out-of-range array/list/tree index or null/orphan slot, uneven matrix rows, duplicate/unknown graph node IDs, or out-of-range `coords` `[0,1]` |
| `VISUAL_DENSITY_EXCEEDED` | No | Trim teaching input size (`array <= 16`, `matrix <= 8x10`, `list <= 10`, `tree <= 15` slots, `graph <= 10` nodes / `<= 20` edges) or delegate large graphs to `SpecDraw` |
| `RENDER_INVARIANT_VIOLATION` | No | Fix layout/storyboard error so SVG has 0 `<foreignObject>`, 0 `NaN`/`Infinity`, 0 duplicate DOM `id`, and valid `viewBox` |
| `SOURCE_MISMATCH` | No | Re-extract verbatim code via `codecard from-file` or fix drifted `line_start` under `--source-root` |

## 7. Optional `PostToolUse` Auto-Validation Hook

Wire [hooks/post-tool-use-validate.sh](hooks/post-tool-use-validate.sh) into your agent's `PostToolUse` hook for `Write`/`Edit` tools so every edit to `*.codecard.yaml` / `*.codecard.json` is automatically verified with `--strict --verify-render --json` immediately after save.
