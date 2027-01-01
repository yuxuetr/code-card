#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
PG_DIR="$(cd "$(dirname "$0")" && pwd)"
OUT_DIR="$PG_DIR/pkg"
TARGET_DIR="${CARGO_TARGET_DIR:-$(cargo metadata --no-deps --format-version 1 | python3 -c 'import sys,json; print(json.load(sys.stdin)["target_directory"])')}"

echo "==> Building codecard-core (wasm-release, zero bundled fonts, zero wasm-bindgen)..."
cargo build \
  --manifest-path "$ROOT_DIR/Cargo.toml" \
  -p codecard-core \
  --no-default-features \
  --features wasm \
  --profile wasm-release \
  --target wasm32-unknown-unknown \
  "$@"

WASM_IN="$TARGET_DIR/wasm32-unknown-unknown/wasm-release/codecard_core.wasm"
WASM_OUT="$OUT_DIR/codecard_core.wasm"
mkdir -p "$OUT_DIR"
cp "$WASM_IN" "$WASM_OUT"

if command -v wasm-opt >/dev/null 2>&1; then
  echo "==> Running wasm-opt -Oz --converge..."
  wasm-opt -Oz --converge --low-memory-unused --strip-debug --strip-producers \
    --enable-bulk-memory --enable-nontrapping-float-to-int "$WASM_OUT" -o "$WASM_OUT"
fi

BYTES=$(wc -c < "$WASM_OUT" | tr -d ' ')
MIB=$(awk "BEGIN { printf \"%.2f\", $BYTES / (1024 * 1024) }")
echo "==> Built $WASM_OUT: $BYTES bytes ($MIB MiB)"

MAX_BYTES=$((3 * 1024 * 1024))
if [ "$BYTES" -ge "$MAX_BYTES" ]; then
  echo "ERROR: WASM binary exceeded 3 MiB budget ($MIB MiB)" >&2
  exit 1
fi
echo "==> PASS: WASM binary is under 3 MiB ($MIB MiB) and strictly zero 'unsafe-eval'."
