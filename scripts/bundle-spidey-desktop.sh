#!/bin/bash
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
dist="$root/apps/desktop/dist"
case "${1:-}" in
  "") output="$dist/bundles" ;;
  --notarize) output="$dist/release" ;;
  *) printf '%s\n' 'Usage: bash scripts/bundle-spidey-desktop.sh [--notarize] [app bundle]' >&2; exit 2 ;;
esac
source_app="${2:-$dist/Spidey.app}"
[[ "$(uname -s):$(uname -m)" == "Darwin:arm64" && -d "$source_app" ]] || {
  printf '%s\n' 'Build Spidey.app on Apple Silicon before packaging it.' >&2
  exit 1
}
metadata="$(node "$root/scripts/release-version.mjs")"
read -r version build <<< "$metadata"

mkdir -p "$output"
staging="$(mktemp -d "$output/.stage.XXXXXXXX")"
trap 'rm -rf -- "$staging"' EXIT
app="$staging/Spidey.app"
ditto "$source_app" "$app"
plist="$app/Contents/Info.plist"
[[ "$(plutil -extract CFBundleIdentifier raw "$plist")" == com.lunover.spidey &&
   "$(plutil -extract CFBundleShortVersionString raw "$plist")" == "${version%%-*}" &&
   "$(plutil -extract CFBundleVersion raw "$plist")" == "$build" ]] || {
  printf '%s\n' 'Bundle identity or version differs from package.json. Rebuild the app.' >&2
  exit 1
}
codesign --verify --deep --strict "$app"
for executable in spidey-desktop spider-native spidey-webkit; do
  [[ "$(xcrun lipo -archs "$app/Contents/MacOS/$executable")" == arm64 ]]
done

if [[ "${1:-}" == --notarize ]]; then
  : "${SPIDEY_SIGN_IDENTITY:?Set the Developer ID Application signing identity}"
  : "${SPIDEY_SIGN_KEYCHAIN:?Set the temporary signing keychain path}"
  : "${SPIDEY_NOTARY_KEY:?Set the path to the App Store Connect API key}"
  : "${SPIDEY_NOTARY_KEY_ID:?Set the App Store Connect API key ID}"
  : "${SPIDEY_NOTARY_ISSUER:?Set the App Store Connect API issuer ID}"

  sign=(codesign --force --options runtime --timestamp --keychain "$SPIDEY_SIGN_KEYCHAIN" --sign "$SPIDEY_SIGN_IDENTITY")
  "${sign[@]}" "$app/Contents/MacOS/spider-native"
  "${sign[@]}" "$app/Contents/MacOS/spidey-webkit"
  "${sign[@]}" "$app"
  codesign --verify --deep --strict "$app"
  ditto -c -k --sequesterRsrc --keepParent "$app" "$staging/notarize.zip"
  if ! xcrun notarytool submit "$staging/notarize.zip" --wait --timeout 20m --output-format json \
    --key "$SPIDEY_NOTARY_KEY" --key-id "$SPIDEY_NOTARY_KEY_ID" --issuer "$SPIDEY_NOTARY_ISSUER" \
    > "$staging/notary-result.json" || [[ "$(plutil -extract status raw "$staging/notary-result.json")" != Accepted ]]; then
    cat "$staging/notary-result.json" >&2
    exit 1
  fi
  xcrun stapler staple "$app"
fi

artifact="Spidey-$version-macos-arm64.zip"
ditto -c -k --sequesterRsrc --keepParent "$app" "$staging/$artifact"
ditto -x -k "$staging/$artifact" "$staging/verify"
verified="$staging/verify/Spidey.app"
codesign --verify --deep --strict "$verified"
if [[ "${1:-}" == --notarize ]]; then
  xcrun stapler validate "$verified"
  spctl --assess --type execute --verbose=2 "$verified"
fi
(cd "$staging" && shasum -a 256 "$artifact" > "$artifact.sha256")
mv -f "$staging/$artifact" "$staging/$artifact.sha256" "$output/"
printf '%s\n' "$output/$artifact" "$output/$artifact.sha256"
