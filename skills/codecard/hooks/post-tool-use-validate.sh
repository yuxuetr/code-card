#!/usr/bin/env sh
# PostToolUse auto-validation hook for CodeCard IR files.
# Reads the edited file path from $1 or stdin JSON (`tool_input.file_path` / `tool_input.path`)
# and runs `codecard validate --strict --json` whenever a `.codecard*` file is touched.

set -eu

TARGET_PATH="${1:-}"
if [ -z "$TARGET_PATH" ] && [ ! -t 0 ]; then
  PAYLOAD="$(cat)"
  TARGET_PATH="$(printf '%s' "$PAYLOAD" | sed -n 's/.*"file_path"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
  if [ -z "$TARGET_PATH" ]; then
    TARGET_PATH="$(printf '%s' "$PAYLOAD" | sed -n 's/.*"path"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
  fi
fi

case "$TARGET_PATH" in
  *.codecard.yaml|*.codecard.yml|*.codecard.json|*.codecard)
    ;;
  *)
    exit 0
    ;;
esac

if [ ! -f "$TARGET_PATH" ]; then
  exit 0
fi

CODECARD_BIN="${CODECARD_BIN:-codecard}"
if ! command -v "$CODECARD_BIN" >/dev/null 2>&1; then
  exit 0
fi

if ! OUTPUT="$("$CODECARD_BIN" validate "$TARGET_PATH" --strict --verify-render --json 2>&1)"; then
  printf 'CodeCard strict validation failed for %s:\n%s\n' "$TARGET_PATH" "$OUTPUT" >&2
  exit 2
fi

exit 0
