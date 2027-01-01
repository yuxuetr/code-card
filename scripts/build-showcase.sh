#!/usr/bin/env bash
# Deterministic generator for CodeCard's open-source showcase assets (v0.8):
# 1. Lightweight pure-vector SVGs & zero-JS animated SVG under `docs/showcase/`.
# 2. Full PPTX, 0-raster Vector PDF, 2x transparent PNG, APNG, and WebM Alpha video bundle
#    under `dist/showcase/` (gitignored) with verified `SHA256SUMS`.

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
SVG_DIR="$ROOT_DIR/docs/showcase"
DIST_DIR="$ROOT_DIR/dist/showcase"

BIN="${CODECARD_BIN:-}"
if [ -z "$BIN" ]; then
  TARGET_DIR="${CARGO_TARGET_DIR:-$(cargo metadata --manifest-path "$ROOT_DIR/Cargo.toml" --no-deps --format-version 1 | python3 -c 'import sys,json; print(json.load(sys.stdin)["target_directory"])')}"
  if [ ! -x "$TARGET_DIR/release/codecard" ]; then
    echo "==> Building Release codecard CLI..."
    cargo build --manifest-path "$ROOT_DIR/Cargo.toml" --release -p codecard-cli --offline
  fi
  BIN="$TARGET_DIR/release/codecard"
fi

mkdir -p "$SVG_DIR" "$DIST_DIR"

echo "==> Validating all 15 golden fixtures strictly..."
for f in \
  "$ROOT_DIR/fixtures/ppt-tokio-mutex.codecard.yaml" \
  "$ROOT_DIR/fixtures/pdf-lock-comparison.codecard.yaml" \
  "$ROOT_DIR/fixtures/diff-auth-constant-time.codecard.yaml" \
  "$ROOT_DIR/fixtures/social-gradient-dracula.codecard.yaml" \
  "$ROOT_DIR/fixtures/video-auth-refactor.codecard.json" \
  "$ROOT_DIR/fixtures/algorithm-sliding-window.codecard.yaml" \
  "$ROOT_DIR/fixtures/algorithm-binary-search.codecard.yaml" \
  "$ROOT_DIR/fixtures/algorithm-dp-knapsack.codecard.yaml" \
  "$ROOT_DIR/fixtures/algorithm-monotonic-stack.codecard.yaml" \
  "$ROOT_DIR/fixtures/algorithm-binary-heap.codecard.yaml" \
  "$ROOT_DIR/fixtures/algorithm-dijkstra.codecard.yaml" \
  "$ROOT_DIR/fixtures/prompt-compare.codecard.yaml" \
  "$ROOT_DIR/fixtures/log-triage.codecard.yaml" \
  "$ROOT_DIR/fixtures/social-carousel-rust.codecard.yaml" \
  "$ROOT_DIR/fixtures/multi-tab-fullstack.codecard.yaml"; do
  "$BIN" validate "$f" --strict >/dev/null
done

echo "==> Generating pure-vector SVGs, zero-JS Animated SVG & offline HTML sample into docs/showcase/..."
"$BIN" render "$ROOT_DIR/fixtures/ppt-tokio-mutex.codecard.yaml" \
  --format svg -o "$SVG_DIR/ppt-tokio-mutex.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/pdf-lock-comparison.codecard.yaml" \
  --format svg -o "$SVG_DIR/pdf-lock-comparison.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/diff-auth-constant-time.codecard.yaml" \
  --format svg -o "$SVG_DIR/diff-auth-constant-time.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/social-gradient-dracula.codecard.yaml" \
  --format svg -o "$SVG_DIR/social-gradient-dracula.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/prompt-compare.codecard.yaml" \
  --format svg -o "$SVG_DIR/prompt-compare.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/log-triage.codecard.yaml" \
  --format svg -o "$SVG_DIR/log-triage.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/algorithm-sliding-window.codecard.yaml" \
  --format svg --step 3 -o "$SVG_DIR/algorithm-sliding-window.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/algorithm-binary-search.codecard.yaml" \
  --format svg --step 3 -o "$SVG_DIR/algorithm-binary-search.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/algorithm-dp-knapsack.codecard.yaml" \
  --format svg --step 1 -o "$SVG_DIR/algorithm-dp-knapsack.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/algorithm-monotonic-stack.codecard.yaml" \
  --format svg --step 2 -o "$SVG_DIR/algorithm-monotonic-stack.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/algorithm-binary-heap.codecard.yaml" \
  --format svg --step 1 -o "$SVG_DIR/algorithm-binary-heap.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/algorithm-dijkstra.codecard.yaml" \
  --format svg --step 1 -o "$SVG_DIR/algorithm-dijkstra.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/algorithm-binary-search.codecard.yaml" \
  --format html-player -o "$SVG_DIR/binary-search-interactive.html" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/algorithm-binary-heap.codecard.yaml" \
  --format html-player -o "$SVG_DIR/binary-heap-interactive.html" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/algorithm-dijkstra.codecard.yaml" \
  --format html-player -o "$SVG_DIR/dijkstra-interactive.html" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/social-carousel-rust.codecard.yaml" \
  --format svg --step 0 -o "$SVG_DIR/social-carousel-cover.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/multi-tab-fullstack.codecard.yaml" \
  --format svg --step 1 -o "$SVG_DIR/multi-tab-fullstack.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/video-auth-refactor.codecard.json" \
  --format svg --all-steps -o "$SVG_DIR" --strict >/dev/null
"$BIN" video render "$ROOT_DIR/fixtures/video-auth-refactor.codecard.json" \
  --format svg-anim -o "$SVG_DIR/auth-refactor-animated.svg" --strict >/dev/null

echo "==> Generating full PPTX / Vector PDF / 2x PNG / APNG / HTML showcase into dist/showcase/..."
for f in \
  "$ROOT_DIR/fixtures/ppt-tokio-mutex.codecard.yaml" \
  "$ROOT_DIR/fixtures/pdf-lock-comparison.codecard.yaml" \
  "$ROOT_DIR/fixtures/diff-auth-constant-time.codecard.yaml" \
  "$ROOT_DIR/fixtures/social-gradient-dracula.codecard.yaml" \
  "$ROOT_DIR/fixtures/prompt-compare.codecard.yaml" \
  "$ROOT_DIR/fixtures/log-triage.codecard.yaml"; do
  "$BIN" render "$f" --format png,pdf --scale 2.0 -o "$DIST_DIR" --strict >/dev/null
done
"$BIN" render "$ROOT_DIR/fixtures/social-carousel-rust.codecard.yaml" \
  --format png,pdf --all-steps --scale 2.0 -o "$DIST_DIR" --strict >/dev/null
for algo in \
  algorithm-sliding-window \
  algorithm-binary-search \
  algorithm-dp-knapsack \
  algorithm-monotonic-stack \
  algorithm-binary-heap \
  algorithm-dijkstra; do
  "$BIN" render "$ROOT_DIR/fixtures/${algo}.codecard.yaml" \
    --format pdf --all-steps -o "$DIST_DIR/${algo}.pdf" --strict >/dev/null
  "$BIN" render "$ROOT_DIR/fixtures/${algo}.codecard.yaml" \
    --format html-player -o "$DIST_DIR/${algo}.html" --strict >/dev/null
done
"$BIN" render "$ROOT_DIR/fixtures/video-auth-refactor.codecard.json" \
  --format pdf --all-steps -o "$DIST_DIR/auth-refactor-handout.pdf" --strict >/dev/null
"$BIN" video render "$ROOT_DIR/fixtures/algorithm-binary-search.codecard.yaml" \
  --format apng --fps 12 --scale 0.75 -o "$DIST_DIR/algorithm-binary-search.apng" --strict >/dev/null
"$BIN" video render "$ROOT_DIR/fixtures/algorithm-binary-heap.codecard.yaml" \
  --format apng --fps 12 --scale 0.75 -o "$DIST_DIR/algorithm-binary-heap.apng" --strict >/dev/null
"$BIN" pptx export \
  "$ROOT_DIR/fixtures/ppt-tokio-mutex.codecard.yaml" \
  "$ROOT_DIR/fixtures/pdf-lock-comparison.codecard.yaml" \
  "$ROOT_DIR/fixtures/diff-auth-constant-time.codecard.yaml" \
  "$ROOT_DIR/fixtures/social-gradient-dracula.codecard.yaml" \
  "$ROOT_DIR/fixtures/algorithm-sliding-window.codecard.yaml" \
  "$ROOT_DIR/fixtures/algorithm-binary-search.codecard.yaml" \
  "$ROOT_DIR/fixtures/algorithm-dp-knapsack.codecard.yaml" \
  "$ROOT_DIR/fixtures/algorithm-monotonic-stack.codecard.yaml" \
  "$ROOT_DIR/fixtures/algorithm-binary-heap.codecard.yaml" \
  "$ROOT_DIR/fixtures/algorithm-dijkstra.codecard.yaml" \
  "$ROOT_DIR/fixtures/prompt-compare.codecard.yaml" \
  "$ROOT_DIR/fixtures/log-triage.codecard.yaml" \
  "$ROOT_DIR/fixtures/multi-tab-fullstack.codecard.yaml" \
  "$ROOT_DIR/fixtures/video-auth-refactor.codecard.json" \
  -o "$DIST_DIR/codecard-v0.8-showcase-deck.pptx" --scale 3.0 >/dev/null

if command -v ffmpeg >/dev/null 2>&1; then
  echo "==> Rendering 1080p WebM VP9 Alpha showcase video with procedural SFX..."
  "$BIN" video render "$ROOT_DIR/fixtures/video-auth-refactor.codecard.json" \
    --format webm-alpha --sfx mechanical -o "$DIST_DIR/auth-refactor-alpha.webm" --strict >/dev/null
fi

(
  cd "$DIST_DIR"
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 -- *.* | sort -k2 > SHA256SUMS
  else
    sha256sum -- *.* | sort -k2 > SHA256SUMS
  fi
)

echo "==> Showcase ready:"
ls -lh "$SVG_DIR"
echo "--- dist/showcase/SHA256SUMS ---"
cat "$DIST_DIR/SHA256SUMS"
