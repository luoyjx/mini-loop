#!/bin/bash
# Build the same SwiftUI sources with Command Line Tools, without xcodebuild.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
output="${1:-$root/.build}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
tmp="$(mktemp -d "$output/.proactive-build.XXXXXXXX")"
trap 'rm -rf "$tmp"' EXIT
app="$tmp/Proactive.app"
resources="$app/Contents/Resources"
mkdir -p "$app/Contents/MacOS" "$resources"
cp "$root/Assets/macOS-Info.plist" "$app/Contents/Info.plist"
cp "$root/Assets/AppIcon.icns" "$resources/"
cp "$root"/../docs/proactive/{work-sample.js,apple-touch-icon.png} "$resources/"
"$root/scripts/copy-phone.sh" "$resources/Phone"

compiler=(xcrun --sdk macosx swiftc -j 2 -parse-as-library -swift-version 6
          -target "$(uname -m)-apple-macosx14.0")
if [[ "${CONFIGURATION:-Release}" == Debug ]]; then
    compiler+=(-D DEBUG -g)
fi
"${compiler[@]}" -module-name ProactiveDomain -emit-module -emit-library -static \
    -emit-module-path "$tmp/ProactiveDomain.swiftmodule" \
    "$root"/Packages/ProactiveKit/Sources/ProactiveDomain/*.swift \
    -o "$tmp/libProactiveDomain.a"
"${compiler[@]}" -module-name Proactive -I "$tmp" -L "$tmp" -lProactiveDomain \
    "$root"/Apps/Shared/*.swift -o "$app/Contents/MacOS/Proactive"
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"

# Only replace an existing build of this application after the new one verifies.
dest="$output/Proactive.app"
if [[ -e "$dest" || -L "$dest" ]]; then
    if [[ -L "$dest" || "$(plutil -extract CFBundleIdentifier raw "$dest/Contents/Info.plist")" != dev.miniloop.proactive ]]; then
        echo "Refusing to replace unrelated app: $dest" >&2
        exit 1
    fi
    mv "$dest" "$tmp/previous.app"
fi
if ! mv "$app" "$dest"; then
    if [[ -d "$tmp/previous.app" ]]; then mv "$tmp/previous.app" "$dest"; fi
    exit 1
fi
printf '%s\n' "$dest"
