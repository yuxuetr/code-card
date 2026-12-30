#!/usr/bin/env bash
# macOS Developer ID signing, temporary CI keychain management, and Apple
# Notarization / Stapling helper shared by CLI and Desktop Studio release jobs.
#
# Standard GitHub Actions Secrets contract (compatible with ~/.private_keys/setup-apple-signing-secrets.sh):
#   Signing (4):      APPLE_SIGNING_IDENTITY, APPLE_CERTIFICATE, APPLE_CERTIFICATE_PASSWORD, KEYCHAIN_PASSWORD
#   Notarization (3): APPLE_API_KEY, APPLE_API_ISSUER, APPLE_API_KEY_P8
#
# Subcommands:
#   detect-secrets       Check secret completeness (fail-fast on partial config) and emit sign/notarize outputs
#   setup-keychain       Import base64 .p12 into temporary CI keychain and verify identity
#   sign-binary <path>   Sign a standalone Mach-O binary with Hardened Runtime + secure timestamp
#   notarize <path>      Submit .dmg / .app / .zip to xcrun notarytool --wait, dump log on failure, staple .dmg/.app
#   cleanup              Remove temporary keychain and decoded key material

set -euo pipefail

if [ "$(uname -s)" != "Darwin" ]; then
  echo "error: scripts/macos-notarize.sh is for macOS (Darwin) only." >&2
  exit 1
fi

TEMP_DIR="${RUNNER_TEMP:-${TMPDIR:-/tmp}}"
KEYCHAIN_PATH="$TEMP_DIR/codecard-signing.keychain-db"
EPHEMERAL_FILES=()

cleanup_ephemeral_files() {
  if [ "${#EPHEMERAL_FILES[@]}" -gt 0 ]; then
    rm -f "${EPHEMERAL_FILES[@]}"
  fi
}
trap cleanup_ephemeral_files EXIT

decode_base64() {
  # macOS ships BSD base64 (-d / -D); strip CR/LF so pasted secrets never fail decoding.
  tr -d '\r\n' | base64 -d
}

cmd_detect_secrets() {
  local sign_vars=(
    APPLE_SIGNING_IDENTITY
    APPLE_CERTIFICATE
    APPLE_CERTIFICATE_PASSWORD
    KEYCHAIN_PASSWORD
  )
  local notarize_vars=(
    APPLE_API_KEY
    APPLE_API_ISSUER
    APPLE_API_KEY_P8
  )

  local sign_present=0
  local sign_missing=()
  for name in "${sign_vars[@]}"; do
    if [ -n "${!name:-}" ]; then
      sign_present=$((sign_present + 1))
    else
      sign_missing+=("$name")
    fi
  done

  local notarize_present=0
  local notarize_missing=()
  for name in "${notarize_vars[@]}"; do
    if [ -n "${!name:-}" ]; then
      notarize_present=$((notarize_present + 1))
    else
      notarize_missing+=("$name")
    fi
  done

  if [ "$sign_present" -gt 0 ] && [ "$sign_present" -lt "${#sign_vars[@]}" ]; then
    echo "error: incomplete Apple signing Secrets; missing: ${sign_missing[*]}" >&2
    exit 1
  fi

  if [ "$notarize_present" -gt 0 ] && [ "$notarize_present" -lt "${#notarize_vars[@]}" ]; then
    echo "error: incomplete Apple notarization Secrets; missing: ${notarize_missing[*]}" >&2
    exit 1
  fi

  if [ "$notarize_present" -eq "${#notarize_vars[@]}" ] && [ "$sign_present" -eq 0 ]; then
    echo "error: Apple notarization Secrets are set, but signing Secrets are missing: ${sign_missing[*]}" >&2
    exit 1
  fi

  local sign_enabled="false"
  local notarize_enabled="false"
  if [ "$sign_present" -eq "${#sign_vars[@]}" ]; then
    sign_enabled="true"
  fi
  if [ "$notarize_present" -eq "${#notarize_vars[@]}" ]; then
    notarize_enabled="true"
  fi

  if [ -n "${GITHUB_OUTPUT:-}" ]; then
    {
      echo "sign=${sign_enabled}"
      echo "notarize=${notarize_enabled}"
    } >> "$GITHUB_OUTPUT"
  fi

  echo "Apple signing enabled: ${sign_enabled}; notarization enabled: ${notarize_enabled}"
}

cmd_setup_keychain() {
  for name in APPLE_SIGNING_IDENTITY APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD KEYCHAIN_PASSWORD; do
    if [ -z "${!name:-}" ]; then
      echo "error: required environment variable '$name' is not set" >&2
      exit 1
    fi
  done

  local cert_path="$TEMP_DIR/codecard-certificate.$$.p12"
  EPHEMERAL_FILES+=("$cert_path")

  printf '%s' "$APPLE_CERTIFICATE" | decode_base64 > "$cert_path"
  chmod 600 "$cert_path"

  security delete-keychain "$KEYCHAIN_PATH" >/dev/null 2>&1 || true
  rm -f "$KEYCHAIN_PATH"

  security create-keychain -p "$KEYCHAIN_PASSWORD" "$KEYCHAIN_PATH"
  security set-keychain-settings -lut 21600 "$KEYCHAIN_PATH"
  security unlock-keychain -p "$KEYCHAIN_PASSWORD" "$KEYCHAIN_PATH"
  security import "$cert_path" \
    -P "$APPLE_CERTIFICATE_PASSWORD" \
    -A -t cert -f pkcs12 \
    -k "$KEYCHAIN_PATH"
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$KEYCHAIN_PASSWORD" "$KEYCHAIN_PATH"

  local existing_keychains=()
  while IFS= read -r line; do
    local trimmed
    trimmed="$(printf '%s' "$line" | sed -e 's/^[[:space:]]*"//' -e 's/"[[:space:]]*$//')"
    if [ -n "$trimmed" ] && [ "$trimmed" != "$KEYCHAIN_PATH" ]; then
      existing_keychains+=("$trimmed")
    fi
  done < <(security list-keychains -d user)

  if [ "${#existing_keychains[@]}" -gt 0 ]; then
    security list-keychains -d user -s "$KEYCHAIN_PATH" "${existing_keychains[@]}"
  else
    security list-keychains -d user -s "$KEYCHAIN_PATH"
  fi

  if ! security find-identity -v -p codesigning "$KEYCHAIN_PATH" | grep -Fq "$APPLE_SIGNING_IDENTITY"; then
    echo "error: imported keychain does not contain expected signing identity: $APPLE_SIGNING_IDENTITY" >&2
    security find-identity -v -p codesigning "$KEYCHAIN_PATH" >&2 || true
    exit 1
  fi

  echo "==> Temporary signing keychain ready: $APPLE_SIGNING_IDENTITY"
}

cmd_sign_binary() {
  local target="${1:-}"
  if [ -z "$target" ] || [ ! -f "$target" ]; then
    echo "error: sign-binary requires an existing binary path" >&2
    exit 2
  fi
  if [ -z "${APPLE_SIGNING_IDENTITY:-}" ]; then
    echo "error: APPLE_SIGNING_IDENTITY is required for sign-binary" >&2
    exit 1
  fi

  echo "==> Signing binary with Hardened Runtime: $target"
  codesign --force --options runtime --timestamp --verbose=2 \
    --sign "$APPLE_SIGNING_IDENTITY" "$target"
  codesign --verify --strict --verbose=2 "$target"
}

cmd_notarize() {
  local target="${1:-}"
  if [ -z "$target" ] || [ ! -e "$target" ]; then
    echo "error: notarize requires an existing .dmg, .app, or .zip path" >&2
    exit 2
  fi

  for name in APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_P8; do
    if [ -z "${!name:-}" ]; then
      echo "error: required environment variable '$name' is not set" >&2
      exit 1
    fi
  done

  local p8_path="$TEMP_DIR/AuthKey_${APPLE_API_KEY}.$$.p8"
  local result_file="$TEMP_DIR/notary-result.$$.json"
  EPHEMERAL_FILES+=("$p8_path" "$result_file")

  printf '%s' "$APPLE_API_KEY_P8" | decode_base64 > "$p8_path"
  chmod 600 "$p8_path"

  echo "==> Submitting to Apple Notary Service: $target"
  set +e
  xcrun notarytool submit "$target" \
    --key "$p8_path" \
    --key-id "$APPLE_API_KEY" \
    --issuer "$APPLE_API_ISSUER" \
    --wait --timeout 20m \
    --output-format json > "$result_file"
  local submit_rc=$?
  set -e

  if [ -s "$result_file" ]; then
    cat "$result_file"
    echo ""
  fi

  local submission_id=""
  local submission_status=""
  if [ -s "$result_file" ]; then
    if command -v python3 >/dev/null 2>&1; then
      submission_id="$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d.get("id",""))' "$result_file" 2>/dev/null || true)"
      submission_status="$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d.get("status",""))' "$result_file" 2>/dev/null || true)"
    else
      submission_id="$(sed -n 's/.*"id"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$result_file" | head -n 1)"
      submission_status="$(sed -n 's/.*"status"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$result_file" | head -n 1)"
    fi
  fi

  if [ "$submit_rc" -ne 0 ] || [ "$submission_status" != "Accepted" ]; then
    echo "error: Apple notarization failed (rc=${submit_rc}, status=${submission_status:-unknown}, id=${submission_id:-none})" >&2
    if [ -n "$submission_id" ]; then
      echo "==> Fetching Apple notarization log for $submission_id ..." >&2
      xcrun notarytool log "$submission_id" \
        --key "$p8_path" \
        --key-id "$APPLE_API_KEY" \
        --issuer "$APPLE_API_ISSUER" >&2 || true
    fi
    exit 1
  fi

  case "$target" in
    *.dmg)
      echo "==> Stapling & validating notarization ticket on DMG ..."
      xcrun stapler staple "$target"
      xcrun stapler validate "$target"
      spctl -a -t open --context context:primary-signature -vv "$target"
      ;;
    *.app)
      echo "==> Stapling & validating notarization ticket on App bundle ..."
      xcrun stapler staple "$target"
      xcrun stapler validate "$target"
      spctl -a -t exec -vv "$target"
      ;;
    *.zip)
      echo "==> Apple notarization accepted; Mach-O CDHash ticket registered online with Apple."
      ;;
    *)
      echo "==> Apple notarization accepted for $target."
      ;;
  esac
}

cmd_cleanup() {
  security delete-keychain "$KEYCHAIN_PATH" >/dev/null 2>&1 || true
  rm -f "$KEYCHAIN_PATH" "$TEMP_DIR"/codecard-certificate.*.p12 "$TEMP_DIR"/AuthKey_*.p8 "$TEMP_DIR"/notary-result.*.json
  echo "==> Cleaned up temporary Apple signing artifacts."
}

case "${1:-}" in
  detect-secrets)
    shift
    cmd_detect_secrets "$@"
    ;;
  setup-keychain)
    shift
    cmd_setup_keychain "$@"
    ;;
  sign-binary)
    shift
    cmd_sign_binary "$@"
    ;;
  notarize)
    shift
    cmd_notarize "$@"
    ;;
  cleanup)
    shift
    cmd_cleanup "$@"
    ;;
  -h|--help|"")
    sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'
    exit 0
    ;;
  *)
    echo "error: unknown subcommand '$1'" >&2
    exit 2
    ;;
esac
