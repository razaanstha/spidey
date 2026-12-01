#!/bin/bash
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
desktop="$root/apps/desktop"
[[ "$(uname -s):$(uname -m)" == "Darwin:arm64" ]] || {
  printf '%s\n' 'This Spidey package targets macOS on Apple Silicon.' >&2
  exit 1
}

case "${1:-}" in
  ""|--open|--test-renderer) ;;
  *) printf '%s\n' 'Usage: bash scripts/build-spidey-desktop.sh [--open|--test-renderer]' >&2; exit 2 ;;
esac

export MACOSX_DEPLOYMENT_TARGET=14.0
if [[ "${1:-}" != --test-renderer ]]; then
  metadata="$(node "$root/scripts/release-version.mjs")"
  read -r version build <<< "$metadata"
  export SPIDEY_RELEASE_VERSION="$version"
fi
cargo_bin="$(command -v cargo)"
if [[ "${1:-}" != --test-renderer ]]; then
  (cd -- "$root" && CARGO_TARGET_DIR="$root/target" "$cargo_bin" +1.98.1 build --release --locked -p spider-native)
fi
# The renderer uses crates.io. The crawler's registry override applies at the repository root.
(
  cd -- "${TMPDIR:-/tmp}"
  if [[ -n "${SPIDEY_DESKTOP_RUSTUP_HOME:-}" ]]; then
    export RUSTUP_HOME="$SPIDEY_DESKTOP_RUSTUP_HOME"
  fi
  export CARGO_TARGET_DIR="$desktop/target"
  if [[ "${1:-}" == --test-renderer ]]; then
    "$cargo_bin" +1.99.1 test --locked --manifest-path "$desktop/Cargo.toml"
  else
    "$cargo_bin" +1.99.1 build --release --locked --manifest-path "$desktop/Cargo.toml"
  fi
)
if [[ "${1:-}" == --test-renderer ]]; then
  exit 0
fi

dist="$desktop/dist"
mkdir -p -- "$dist"
staging="$(mktemp -d "$dist/.stage.XXXXXXXX")"
trap 'rm -rf -- "$staging"' EXIT
app="$staging/Spidey.app"
mkdir -p -- "$app/Contents/MacOS" "$app/Contents/Resources" "$staging/AppIcon.iconset"
install -m 755 "$desktop/target/release/spidey-desktop" "$app/Contents/MacOS/spidey-desktop"
install -m 755 "$root/target/release/spider-native" "$app/Contents/MacOS/spider-native"
xcrun swiftc -swift-version 6 -parse-as-library -O -target arm64-apple-macosx14.0 \
  -module-cache-path "$desktop/target/swift-module-cache" \
  "$desktop/render-webkit.swift" -o "$app/Contents/MacOS/spidey-webkit"
install -m 644 "$desktop/Info.plist" "$app/Contents/Info.plist"
/usr/bin/plutil -replace CFBundleShortVersionString -string "${version%%-*}" "$app/Contents/Info.plist"
/usr/bin/plutil -replace CFBundleVersion -string "$build" "$app/Contents/Info.plist"
license_dir="$app/Contents/Resources/Licenses"
mkdir -p -- "$license_dir"
install -m 644 "$root/LICENSE" "$license_dir/Spidey-LICENSE.txt"
install -m 644 "$desktop/assets/OPENCODE-RUNE-LICENSE.txt" "$desktop/assets/PHOSPHOR-ICONS-LICENSE.txt" "$desktop/assets/fonts/Inter-LICENSE.txt" "$desktop/assets/fonts/OpenMono-OFL.txt" "$license_dir/"
install -m 644 "$desktop/assets/RQUICKJS-LICENSE.txt" "$desktop/assets/QUICKJS-LICENSE.txt" "$license_dir/"
icon="$desktop/assets/app-icon.png"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$icon" --out "$staging/AppIcon.iconset/icon_${size}x${size}.png" >/dev/null
  sips -z "$((size * 2))" "$((size * 2))" "$icon" --out "$staging/AppIcon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$staging/AppIcon.iconset" -o "$app/Contents/Resources/AppIcon.icns"
# Keep symbols in Cargo's build outputs and strip the staged copies before signing.
for executable in spidey-desktop spider-native spidey-webkit; do
  binary="$app/Contents/MacOS/$executable"
  if [[ "$(xcrun lipo -archs "$binary")" != arm64 ]]; then
    printf 'Invalid Apple Silicon executable: %s\n' "$executable" >&2
    exit 1
  fi
  xcrun strip -S -x "$binary"
done
codesign --force --sign - "$app/Contents/MacOS/spider-native"
codesign --force --sign - "$app/Contents/MacOS/spidey-webkit"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
destination="$dist/Spidey.app"
previous="$staging/previous.app"
if [[ -e "$destination" || -L "$destination" ]]; then
  mv -- "$destination" "$previous"
fi
if ! mv -- "$app" "$destination"; then
  if [[ -e "$previous" || -L "$previous" ]]; then
    mv -- "$previous" "$destination"
  fi
  exit 1
fi
printf '%s\n' "$destination"
if [[ "${1:-}" == --open ]]; then
  open "$destination"
fi
