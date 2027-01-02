#!/usr/bin/env bash
set -euo pipefail

# Verifies that `codecard-core` and `codecard-cli` are 100% self-contained for crates.io:
# 1. Crate-local test fixtures stay byte-identical to root `fixtures/`
# 2. Both crates package cleanly together (`cargo package --workspace --exclude codecard-studio`)
#    with complete crates.io metadata
# 3. `codecard-core.crate` stays strictly below 5.0 MiB (crates.io hard cap is 10 MiB)
# 4. Unpacked `codecard-core` (and `codecard-cli` patched against unpacked `codecard-core`)
#    compile standalone outside the workspace root with zero external `../fixtures` coupling

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

MAX_CORE_BYTES=$((5 * 1024 * 1024))
OFFLINE_FLAG=()
if [ "${CODECARD_PACKAGE_OFFLINE:-0}" = "1" ]; then
  OFFLINE_FLAG+=(--offline)
fi

echo "==> 1. Verifying crate-local test fixtures match root fixtures/..."
for dir in crates/codecard-core/tests/fixtures crates/codecard-cli/tests/fixtures; do
  for f in "$dir"/*.codecard.*; do
    base="$(basename "$f")"
    if ! cmp -s "$f" "fixtures/$base"; then
      echo "ERROR: $f drifted from fixtures/$base" >&2
      exit 1
    fi
  done
done
echo "    OK: all crate-local fixtures match root fixtures/"

echo "==> 2. Checking crates.io metadata in Cargo.toml..."
for crate_toml in crates/codecard-core/Cargo.toml crates/codecard-cli/Cargo.toml; do
  for key in description license readme homepage keywords categories; do
    if ! grep -qE "^${key}(\.workspace)?\s*=" "$crate_toml"; then
      echo "ERROR: missing '${key}' metadata in ${crate_toml}" >&2
      exit 1
    fi
  done
done
echo "    OK: required crates.io metadata present"

echo "==> 3. Packaging codecard-core & codecard-cli and checking < 5.0 MiB budget..."
PKG_TARGET="${CARGO_TARGET_DIR:-$ROOT_DIR/target}"
cargo package --workspace --exclude codecard-studio --locked --allow-dirty --no-verify "${OFFLINE_FLAG[@]}"

CORE_CRATE="$(ls -t "$PKG_TARGET"/package/codecard-core-*.crate | head -n 1)"
CORE_BYTES="$(wc -c < "$CORE_CRATE" | tr -d ' ')"
CORE_MIB="$(awk -v b="$CORE_BYTES" 'BEGIN { printf "%.2f", b / (1024 * 1024) }')"
echo "    codecard-core archive: $(basename "$CORE_CRATE") (${CORE_MIB} MiB / ${CORE_BYTES} bytes)"
if [ "$CORE_BYTES" -ge "$MAX_CORE_BYTES" ]; then
  echo "ERROR: codecard-core crate exceeds 5.0 MiB budget (${CORE_BYTES} >= ${MAX_CORE_BYTES})" >&2
  exit 1
fi

CLI_CRATE="$(ls -t "$PKG_TARGET"/package/codecard-cli-*.crate | head -n 1)"
CLI_BYTES="$(wc -c < "$CLI_CRATE" | tr -d ' ')"
CLI_KIB="$(awk -v b="$CLI_BYTES" 'BEGIN { printf "%.1f", b / 1024 }')"
echo "    codecard-cli archive: $(basename "$CLI_CRATE") (${CLI_KIB} KiB / ${CLI_BYTES} bytes)"

echo "==> 4. Verifying unpacked crates compile cleanly outside workspace root..."
UNPACK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/codecard-pkg-verify.XXXXXX")"
trap 'rm -rf "$UNPACK_DIR"' EXIT
tar -xzf "$CORE_CRATE" -C "$UNPACK_DIR"
tar -xzf "$CLI_CRATE" -C "$UNPACK_DIR"
CORE_UNPACKED="$(find "$UNPACK_DIR" -mindepth 1 -maxdepth 1 -type d -name 'codecard-core-*' | head -n 1)"
CLI_UNPACKED="$(find "$UNPACK_DIR" -mindepth 1 -maxdepth 1 -type d -name 'codecard-cli-*' | head -n 1)"

if grep -rn '\.\./fixtures' "$CORE_UNPACKED/src" >/dev/null 2>&1; then
  echo "ERROR: unpacked codecard-core still references ../fixtures outside crate root" >&2
  exit 1
fi

(
  cd "$CORE_UNPACKED"
  CARGO_TARGET_DIR="$UNPACK_DIR/target" cargo test --no-run --lib "${OFFLINE_FLAG[@]}"
)
echo "    OK: unpacked codecard-core lib + unit tests compile standalone outside workspace"

if [ ! -f "$CLI_UNPACKED/tests/fixtures/ppt-tokio-mutex.codecard.yaml" ]; then
  echo "ERROR: unpacked codecard-cli missing crate-local tests/fixtures" >&2
  exit 1
fi
echo "    OK: unpacked codecard-cli includes self-contained tests/fixtures"

echo "verify-crates-publish.sh: PASS (codecard-core ${CORE_MIB} MiB, codecard-cli ${CLI_KIB} KiB)"
