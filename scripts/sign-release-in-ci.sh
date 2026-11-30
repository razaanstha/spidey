#!/bin/bash
set -euo pipefail

: "${RUNNER_TEMP:?Run on a macOS GitHub Actions runner}"
: "${APPLE_CERTIFICATE_BASE64:?Set the Developer ID Application certificate secret}"
: "${APPLE_CERTIFICATE_PASSWORD:?Set the certificate password secret}"
: "${APPLE_NOTARY_KEY_BASE64:?Set the App Store Connect team API private key secret}"

work="$(mktemp -d "$RUNNER_TEMP/spidey-sign.XXXXXXXX")"
keychain="$work/release.keychain-db"
cleanup() {
  security delete-keychain "$keychain" >/dev/null 2>&1 || true
  rm -rf -- "$work"
}
trap cleanup EXIT
umask 077
printf '%s' "$APPLE_CERTIFICATE_BASE64" | base64 -D > "$work/identity.p12"
printf '%s' "$APPLE_NOTARY_KEY_BASE64" | base64 -D > "$work/AuthKey.p8"
keychain_password="$(openssl rand -hex 32)"
security create-keychain -p "$keychain_password" "$keychain"
security set-keychain-settings -lut 1800 "$keychain"
security unlock-keychain -p "$keychain_password" "$keychain"
security import "$work/identity.p12" -k "$keychain" -P "$APPLE_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple: -s -k "$keychain_password" "$keychain"

export SPIDEY_SIGN_KEYCHAIN="$keychain"
export SPIDEY_NOTARY_KEY="$work/AuthKey.p8"
bash scripts/bundle-spidey-desktop.sh --notarize "$1"
