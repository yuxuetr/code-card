#!/bin/sh
# Zero-dependency POSIX installer for the single-binary `codecard` CLI.
# Verifies SHA-256 against release `SHA256SUMS` before installing.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/codecard-dev/codecard/main/scripts/install.sh | sh
#   CODECARD_VERSION=v0.4.0 CODECARD_INSTALL_DIR=/usr/local/bin sh scripts/install.sh

set -eu

REPO="${CODECARD_REPO:-codecard-dev/codecard}"
INSTALL_DIR="${CODECARD_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${CODECARD_VERSION:-}"

need_cmd() {
  command -v "$1" >/dev/null 2>&1 || {
    echo "error: required command '$1' not found" >&2
    exit 1
  }
}

need_cmd curl
need_cmd tar

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
  Darwin)
    case "$ARCH" in
      arm64|aarch64) TARGET="aarch64-apple-darwin" ;;
      x86_64)        TARGET="x86_64-apple-darwin" ;;
      *) echo "error: unsupported macOS architecture '$ARCH'" >&2; exit 1 ;;
    esac
    ;;
  Linux)
    case "$ARCH" in
      x86_64|amd64)  TARGET="x86_64-unknown-linux-gnu" ;;
      aarch64|arm64) TARGET="aarch64-unknown-linux-gnu" ;;
      *) echo "error: unsupported Linux architecture '$ARCH'" >&2; exit 1 ;;
    esac
    ;;
  *)
    echo "error: unsupported OS '$OS' (for Windows, download .zip or run cargo binstall codecard-cli)" >&2
    exit 1
    ;;
esac

if [ -z "$VERSION" ]; then
  VERSION="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" \
    | sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n 1)"
  if [ -z "$VERSION" ]; then
    echo "error: failed to resolve latest release tag for ${REPO}; set CODECARD_VERSION=vX.Y.Z" >&2
    exit 1
  fi
fi

ARCHIVE="codecard-${VERSION}-${TARGET}.tar.gz"
BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM

echo "==> Downloading ${ARCHIVE} (${VERSION})..."
curl -fsSL "${BASE_URL}/${ARCHIVE}" -o "${TMP_DIR}/${ARCHIVE}"
curl -fsSL "${BASE_URL}/SHA256SUMS" -o "${TMP_DIR}/SHA256SUMS"

EXPECTED_SHA="$(awk -v f="$ARCHIVE" '$2 == f { print $1 }' "${TMP_DIR}/SHA256SUMS")"
if [ -z "$EXPECTED_SHA" ]; then
  echo "error: ${ARCHIVE} not listed in SHA256SUMS" >&2
  exit 1
fi

if command -v shasum >/dev/null 2>&1; then
  ACTUAL_SHA="$(shasum -a 256 "${TMP_DIR}/${ARCHIVE}" | awk '{ print $1 }')"
elif command -v sha256sum >/dev/null 2>&1; then
  ACTUAL_SHA="$(sha256sum "${TMP_DIR}/${ARCHIVE}" | awk '{ print $1 }')"
else
  echo "error: neither shasum nor sha256sum found for SHA-256 verification" >&2
  exit 1
fi

if [ "$ACTUAL_SHA" != "$EXPECTED_SHA" ]; then
  echo "error: SHA-256 mismatch for ${ARCHIVE}!" >&2
  echo "  expected: ${EXPECTED_SHA}" >&2
  echo "  actual:   ${ACTUAL_SHA}" >&2
  exit 1
fi

echo "==> Verified SHA-256 (${ACTUAL_SHA})"
tar -xzf "${TMP_DIR}/${ARCHIVE}" -C "${TMP_DIR}"
mkdir -p "${INSTALL_DIR}"
install -m 755 "${TMP_DIR}/codecard" "${INSTALL_DIR}/codecard"

echo "==> Installed codecard to ${INSTALL_DIR}/codecard"
"${INSTALL_DIR}/codecard" info || true
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *) echo "note: add '${INSTALL_DIR}' to your PATH to run 'codecard' directly." ;;
esac
