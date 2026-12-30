#!/usr/bin/env bash
# Deterministic generator for CodeCard's open-source launch showcase assets:
# 1. Lightweight pure-vector SVGs committed under `docs/showcase/` (embedded in README).
# 2. Full PPTX, 0-raster Vector PDF, 2x transparent PNG, and WebM Alpha video bundle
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

echo "==> Validating all 5 golden fixtures strictly..."
for f in \
  "$ROOT_DIR/fixtures/ppt-tokio-mutex.codecard.yaml" \
  "$ROOT_DIR/fixtures/pdf-lock-comparison.codecard.yaml" \
  "$ROOT_DIR/fixtures/diff-auth-constant-time.codecard.yaml" \
  "$ROOT_DIR/fixtures/social-gradient-dracula.codecard.yaml" \
  "$ROOT_DIR/fixtures/video-auth-refactor.codecard.json"; do
  "$BIN" validate "$f" --strict >/dev/null
done

echo "==> Generating pure-vector SVGs into docs/showcase/..."
"$BIN" render "$ROOT_DIR/fixtures/ppt-tokio-mutex.codecard.yaml" \
  --format svg -o "$SVG_DIR/ppt-tokio-mutex.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/pdf-lock-comparison.codecard.yaml" \
  --format svg -o "$SVG_DIR/pdf-lock-comparison.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/diff-auth-constant-time.codecard.yaml" \
  --format svg -o "$SVG_DIR/diff-auth-constant-time.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/social-gradient-dracula.codecard.yaml" \
  --format svg -o "$SVG_DIR/social-gradient-dracula.svg" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/video-auth-refactor.codecard.json" \
  --format svg --all-steps -o "$SVG_DIR" --strict >/dev/null

echo "==> Generating full PPTX / Vector PDF / 2x PNG showcase into dist/showcase/..."
"$BIN" render "$ROOT_DIR/fixtures/ppt-tokio-mutex.codecard.yaml" \
  --format png,pdf --scale 2.0 -o "$DIST_DIR" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/pdf-lock-comparison.codecard.yaml" \
  --format png,pdf --scale 2.0 -o "$DIST_DIR" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/diff-auth-constant-time.codecard.yaml" \
  --format png,pdf --scale 2.0 -o "$DIST_DIR" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/social-gradient-dracula.codecard.yaml" \
  --format png,pdf --scale 2.0 -o "$DIST_DIR" --strict >/dev/null
"$BIN" render "$ROOT_DIR/fixtures/video-auth-refactor.codecard.json" \
  --format pdf --all-steps -o "$DIST_DIR/auth-refactor-handout.pdf" --strict >/dev/null
"$BIN" pptx export \
  "$ROOT_DIR/fixtures/ppt-tokio-mutex.codecard.yaml" \
  "$ROOT_DIR/fixtures/pdf-lock-comparison.codecard.yaml" \
  "$ROOT_DIR/fixtures/diff-auth-constant-time.codecard.yaml" \
  "$ROOT_DIR/fixtures/social-gradient-dracula.codecard.yaml" \
  "$ROOT_DIR/fixtures/video-auth-refactor.codecard.json" \
  -o "$DIST_DIR/codecard-launch-deck.pptx" --scale 3.0 >/dev/null

if command -v ffmpeg >/dev/null 2>&1; then
  echo "==> Rendering 1080p WebM VP9 Alpha showcase video..."
  "$BIN" video render "$ROOT_DIR/fixtures/video-auth-refactor.codecard.json" \
    --format webm-alpha -o "$DIST_DIR/auth-refactor-alpha.webm" --strict >/dev/null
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
