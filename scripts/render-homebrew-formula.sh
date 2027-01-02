#!/usr/bin/env bash
set -euo pipefail

# Deterministic Homebrew Formula & Cask generator and syntax verifier for CodeCard.
# Usage:
#   ./scripts/render-homebrew-formula.sh \
#     --version 1.0.0 \
#     --checksums release-assets/SHA256SUMS \
#     --out Formula/codecard.rb \
#     [--cask-out Casks/codecard.rb]

VERSION=""
CHECKSUMS=""
OUT_PATH=""
CASK_OUT_PATH=""

while [ $# -gt 0 ]; do
  case "$1" in
    --version)
      VERSION="${2:-}"
      shift 2
      ;;
    --checksums)
      CHECKSUMS="${2:-}"
      shift 2
      ;;
    --out)
      OUT_PATH="${2:-}"
      shift 2
      ;;
    --cask-out)
      CASK_OUT_PATH="${2:-}"
      shift 2
      ;;
    *)
      echo "ERROR: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

VERSION="${VERSION#v}"
if [ -z "$VERSION" ] || [ -z "$CHECKSUMS" ] || [ -z "$OUT_PATH" ]; then
  echo "Usage: $0 --version <X.Y.Z> --checksums <SHA256SUMS> --out <Formula/codecard.rb> [--cask-out <Casks/codecard.rb>]" >&2
  exit 2
fi

if [ ! -f "$CHECKSUMS" ]; then
  echo "ERROR: checksums file not found: $CHECKSUMS" >&2
  exit 1
fi

lookup_sha() {
  local asset="$1"
  local sha
  sha="$(awk -v target="$asset" '$2 == target || $2 == ("*" target) { print $1; exit }' "$CHECKSUMS")"
  if ! printf '%s' "$sha" | grep -qE '^[0-9a-fA-F]{64}$'; then
    echo "ERROR: missing or invalid SHA-256 for asset '${asset}' in ${CHECKSUMS}" >&2
    exit 1
  fi
  printf '%s' "$sha"
}

SHA_MAC_ARM="$(lookup_sha "codecard-v${VERSION}-aarch64-apple-darwin.tar.gz")"
SHA_MAC_INTEL="$(lookup_sha "codecard-v${VERSION}-x86_64-apple-darwin.tar.gz")"
SHA_LINUX_ARM="$(lookup_sha "codecard-v${VERSION}-aarch64-unknown-linux-gnu.tar.gz")"
SHA_LINUX_INTEL="$(lookup_sha "codecard-v${VERSION}-x86_64-unknown-linux-gnu.tar.gz")"

mkdir -p "$(dirname "$OUT_PATH")"

cat > "$OUT_PATH" <<EOF
class Codecard < Formula
  desc "Pure-Rust AI-native declarative code card and code animation engine"
  homepage "https://github.com/codecard-rs/codecard"
  version "${VERSION}"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/codecard-rs/codecard/releases/download/v#{version}/codecard-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "${SHA_MAC_ARM}"
    end
    on_intel do
      url "https://github.com/codecard-rs/codecard/releases/download/v#{version}/codecard-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "${SHA_MAC_INTEL}"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/codecard-rs/codecard/releases/download/v#{version}/codecard-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "${SHA_LINUX_ARM}"
    end
    on_intel do
      url "https://github.com/codecard-rs/codecard/releases/download/v#{version}/codecard-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "${SHA_LINUX_INTEL}"
    end
  end

  def install
    bin.install "codecard"
    pkgshare.install "skill-codecard" if File.directory?("skill-codecard")
  end

  test do
    output = shell_output("#{bin}/codecard info --json")
    assert_match "\"ir_version\": \"1.0\"", output
    assert_match "\"pure_rust_regex\": true", output
  end
end
EOF

if command -v ruby >/dev/null 2>&1; then
  ruby -c "$OUT_PATH"
fi

echo "Rendered valid Homebrew formula for v${VERSION} -> ${OUT_PATH}"

if [ -n "$CASK_OUT_PATH" ]; then
  SHA_MAC_ARM_DMG="$(lookup_sha "codecard-studio-v${VERSION}-aarch64-apple-darwin.dmg")"
  mkdir -p "$(dirname "$CASK_OUT_PATH")"

  cat > "$CASK_OUT_PATH" <<EOF
cask "codecard" do
  version "${VERSION}"
  sha256 "${SHA_MAC_ARM_DMG}"

  url "https://github.com/codecard-rs/codecard/releases/download/v#{version}/codecard-studio-v#{version}-aarch64-apple-darwin.dmg"
  name "CodeCard"
  desc "Native Dioxus 0.7 desktop studio for CodeCard declarative code cards and animations"
  homepage "https://codecard-rs.github.io/codecard/"

  livecheck do
    url "https://github.com/codecard-rs/codecard/releases/latest"
    strategy :github_latest
  end

  depends_on arch: :arm64
  depends_on macos: ">= :ventura"

  app "CodeCard.app"

  zap trash: [
    "~/.config/codecard",
    "~/Library/Application Support/CodeCard",
    "~/Library/Preferences/dev.codecard.app.plist",
    "~/Library/Saved Application State/dev.codecard.app.savedState",
  ]
end
EOF

  if command -v ruby >/dev/null 2>&1; then
    ruby -c "$CASK_OUT_PATH"
  fi

  echo "Rendered valid Homebrew cask for v${VERSION} -> ${CASK_OUT_PATH}"
fi
