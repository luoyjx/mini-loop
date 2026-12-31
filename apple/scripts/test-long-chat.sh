#!/bin/bash
# Measure isolated Swift store opens and exercise the bundled web demo in WebKit.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
compiler=(xcrun --sdk macosx swiftc -j 2 -parse-as-library -swift-version 6
          -target "$(uname -m)-apple-macosx14.0")
"${compiler[@]}" -module-name ProactiveDomain -emit-module -emit-library -static \
    -emit-module-path "$tmp/ProactiveDomain.swiftmodule" \
    "$root"/Packages/ProactiveKit/Sources/ProactiveDomain/*.swift -o "$tmp/libProactiveDomain.a"
"${compiler[@]}" -I "$tmp" -L "$tmp" -lProactiveDomain \
    "$root"/Apps/Shared/{BotStore,Components,ComputerPanel,Interaction,PhonePreview}.swift \
    "$root/scripts/test-long-chat.swift" -o "$tmp/check"
"$tmp/check" "$root/../docs/proactive/phone.html"
