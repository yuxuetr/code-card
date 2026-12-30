#!/usr/bin/env bash
# Build and install native macOS `CodeCard.app` with pure-vector Retina icon,
# `.codecard` / `.codecard.yaml` / `.codecard.json` document association, and zero
# `LD_LIBRARY_PATH` / Homebrew dylib pollution.
#
# Usage:
#   ./scripts/install-studio-app.sh                     # Install into /Applications
#   ./scripts/install-studio-app.sh --user              # Install into ~/Applications
#   ./scripts/install-studio-app.sh --dest /tmp/out     # Install into custom directory
#   ./scripts/install-studio-app.sh --no-build          # Reuse existing release binary

set -euo pipefail

if [ "$(uname -s)" != "Darwin" ]; then
  echo "error: scripts/install-studio-app.sh is for macOS (Darwin) only." >&2
  exit 1
fi

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST_DIR="/Applications"
DO_BUILD=1
OFFLINE_FLAG=""

while [ $# -gt 0 ]; do
  case "$1" in
    --user)
      DEST_DIR="$HOME/Applications"
      shift
      ;;
    --dest)
      DEST_DIR="$2"
      shift 2
      ;;
    --no-build)
      DO_BUILD=0
      shift
      ;;
    --offline)
      OFFLINE_FLAG="--offline"
      shift
      ;;
    -h|--help)
      sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "error: unknown option '$1'" >&2
      exit 2
      ;;
  esac
done

VERSION="$(awk -F'"' '/^version *= *"/ { print $2; exit }' "$REPO_ROOT/Cargo.toml")"
VERSION="${VERSION:-0.5.0}"

# Scrub LD_LIBRARY_PATH / DYLD_LIBRARY_PATH so Apple ShareKit/ImageIO never loads Homebrew dylibs.
unset LD_LIBRARY_PATH DYLD_LIBRARY_PATH

if [ "$DO_BUILD" -eq 1 ]; then
  echo "==> Building Release codecard-studio (v${VERSION}) with clean dylib environment..."
  (cd "$REPO_ROOT" && env -u LD_LIBRARY_PATH -u DYLD_LIBRARY_PATH cargo build --release ${OFFLINE_FLAG:+$OFFLINE_FLAG} -p codecard-studio)
fi

TARGET_DIR="$(cd "$REPO_ROOT" && cargo metadata --no-deps --format-version 1 | awk -F'"target_directory":"' '{print $2}' | awk -F'"' '{print $1}')"
BIN_PATH="$TARGET_DIR/release/codecard-studio"
if [ ! -x "$BIN_PATH" ]; then
  echo "error: release binary not found at $BIN_PATH" >&2
  exit 1
fi

# Verify zero Homebrew dylib linkage before bundling.
if otool -L "$BIN_PATH" | grep -Eq '/opt/homebrew|/usr/local/opt|/usr/local/Cellar'; then
  echo "error: codecard-studio linked unexpected Homebrew dylibs:" >&2
  otool -L "$BIN_PATH" >&2
  exit 1
fi

mkdir -p "$DEST_DIR"
APP_DIR="$DEST_DIR/CodeCard.app"
LEGACY_APP_DIR="$DEST_DIR/CodeCard Studio.app"
WORK_TMP="$(mktemp -d "${TMPDIR:-/tmp}/codecard-app-build.XXXXXX")"
trap 'rm -rf "$WORK_TMP"' EXIT

echo "==> Generating pure-vector Retina CodeCard.icns..."
ICON_1024="$WORK_TMP/icon_1024.png"
"$BIN_PATH" --export-icon "$ICON_1024"

ICONSET="$WORK_TMP/CodeCard.iconset"
mkdir -p "$ICONSET"
for spec in \
  "16:icon_16x16.png" \
  "32:icon_16x16@2x.png" \
  "32:icon_32x32.png" \
  "64:icon_32x32@2x.png" \
  "128:icon_128x128.png" \
  "256:icon_128x128@2x.png" \
  "256:icon_256x256.png" \
  "512:icon_256x256@2x.png" \
  "512:icon_512x512.png" \
  "1024:icon_512x512@2x.png"; do
  px="${spec%%:*}"
  name="${spec##*:}"
  sips -z "$px" "$px" "$ICON_1024" --out "$ICONSET/$name" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$WORK_TMP/CodeCard.icns"

echo "==> Assembling $APP_DIR ..."
STAGE_APP="$WORK_TMP/CodeCard.app"
mkdir -p "$STAGE_APP/Contents/MacOS" "$STAGE_APP/Contents/Resources"
cp "$BIN_PATH" "$STAGE_APP/Contents/MacOS/codecard-studio"
chmod +x "$STAGE_APP/Contents/MacOS/codecard-studio"
cp "$WORK_TMP/CodeCard.icns" "$STAGE_APP/Contents/Resources/CodeCard.icns"

cat > "$STAGE_APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>CodeCard</string>
  <key>CFBundleExecutable</key>
  <string>codecard-studio</string>
  <key>CFBundleIconFile</key>
  <string>CodeCard.icns</string>
  <key>CFBundleIdentifier</key>
  <string>dev.codecard.app</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>CodeCard</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key>
      <string>CodeCard Document</string>
      <key>CFBundleTypeRole</key>
      <string>Editor</string>
      <key>LSHandlerRank</key>
      <string>Owner</string>
      <key>LSItemContentTypes</key>
      <array>
        <string>dev.codecard.document</string>
      </array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>CodeCard YAML / JSON Document</string>
      <key>CFBundleTypeRole</key>
      <string>Editor</string>
      <key>LSHandlerRank</key>
      <string>Alternate</string>
      <key>CFBundleTypeExtensions</key>
      <array>
        <string>codecard</string>
        <string>yaml</string>
        <string>yml</string>
        <string>json</string>
      </array>
    </dict>
  </array>
  <key>UTExportedTypeDeclarations</key>
  <array>
    <dict>
      <key>UTTypeIdentifier</key>
      <string>dev.codecard.document</string>
      <key>UTTypeDescription</key>
      <string>CodeCard Declarative IR Document</string>
      <key>UTTypeConformsTo</key>
      <array>
        <string>public.plain-text</string>
        <string>public.text</string>
      </array>
      <key>UTTypeTagSpecification</key>
      <dict>
        <key>public.filename-extension</key>
        <array>
          <string>codecard</string>
          <string>codecard.yaml</string>
          <string>codecard.json</string>
        </array>
      </dict>
    </dict>
  </array>
</dict>
</plist>
EOF

plutil -lint "$STAGE_APP/Contents/Info.plist" >/dev/null
codesign --force --deep --sign - "$STAGE_APP" >/dev/null 2>&1 || true

LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [ -d "$LEGACY_APP_DIR" ]; then
  if [ -x "$LSREG" ]; then
    "$LSREG" -u "$LEGACY_APP_DIR" >/dev/null 2>&1 || true
  fi
  rm -rf "$LEGACY_APP_DIR"
fi

rm -rf "$APP_DIR"
mv "$STAGE_APP" "$APP_DIR"

if [ -x "$LSREG" ]; then
  "$LSREG" -f "$APP_DIR" >/dev/null 2>&1 || true
fi

echo "==> Installed cleanly: $APP_DIR"
echo "    Launch: open -a \"$APP_DIR\""
echo "    Open IR: open -a \"$APP_DIR\" fixtures/ppt-tokio-mutex.codecard.yaml"
