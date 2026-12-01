#!/bin/bash
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
tag="${1:?Pass an existing release tag}"
metadata="$(node "$root/scripts/release-version.mjs" "$tag")"
read -r version _ <<< "$metadata"
packages=(
  "Spidey-$version-macos-arm64.zip"
  "Spidey-$version-windows-x64.zip"
  "Spidey-$version-linux-x64.zip"
)
output="$root/apps/desktop/dist/release"

(
  cd "$output"
  for asset in "${packages[@]}"; do
    shasum -a 256 -c "$asset.sha256"
  done
)

if ! draft="$(gh release view "$tag" --json isDraft --jq .isDraft)"; then
  channel=()
  if [[ "$tag" == preview-* ]]; then
    channel=(--prerelease --notes 'The macOS build is ad-hoc signed and has no Apple notarization ticket. Gatekeeper may block the first launch. [Apple’s first-launch instructions](https://support.apple.com/en-us/102445#if-you-want-to-open-an-app-that-hasnt-been-notarized-or-is-from-an-unidentified-developer)')
  elif [[ "$version" == *-beta.* ]]; then
    channel=(--prerelease)
  fi
  gh release create "$tag" --verify-tag --draft --generate-notes --title "Spidey $version" "${channel[@]}"
  draft=true
fi
if [[ "$draft" != true ]]; then
  printf '%s\n' "Release $tag is already published."
  exit 0
fi

assets="$(gh release view "$tag" --json assets --jq '.assets[].name')"
work="$(mktemp -d "${TMPDIR:-/tmp}/spidey-draft.XXXXXXXX")"
trap 'rm -rf -- "$work"' EXIT
for asset in "${packages[@]}"; do
  if ! grep -Fxq "$asset" <<< "$assets"; then
    gh release upload "$tag" "$output/$asset"
  fi
  # Use the existing archive when a previous run already attached it to the draft.
  gh release download "$tag" --pattern "$asset" --dir "$work"
  (
    cd "$work"
    if [[ "$asset" == *-macos-arm64.zip ]]; then
      ditto -x -k "$asset" extracted
      codesign --verify --deep --strict extracted/Spidey.app
      if [[ "$tag" == preview-* ]]; then
        codesign -dv extracted/Spidey.app 2>&1 | grep -Fx 'Signature=adhoc'
      else
        xcrun stapler validate extracted/Spidey.app
      fi
    fi
    if grep -Fxq "$asset.sha256" <<< "$assets"; then
      gh release download "$tag" --pattern "$asset.sha256" --dir "$work"
      shasum -a 256 -c "$asset.sha256"
    else
      shasum -a 256 "$asset" > "$asset.sha256"
      gh release upload "$tag" "$asset.sha256"
    fi
  )
done
