#!/bin/bash
# Run the shared iOS/macOS state machine tests on the selected Apple toolchain.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
developer="$(xcode-select -p)"
args=(--package-path "$root/Packages/ProactiveKit" -j 2)

if [[ ! -d "$developer/Platforms/MacOSX.platform" ]]; then
    # Standalone Command Line Tools lack Xcode's build service metadata.
    # SwiftPM's native driver needs explicit Swift Testing and macro paths.
    frameworks="$developer/Library/Developer/Frameworks"
    plugins="$developer/usr/lib/swift/host/plugins/testing"
    if [[ ! -d "$frameworks/Testing.framework" || ! -d "$plugins" ]]; then
        echo "Swift Testing requires a newer Command Line Tools installation or full Xcode." >&2
        exit 1
    fi
    args+=(--build-system native --disable-xctest --enable-swift-testing
           -Xswiftc -F"$frameworks" -Xswiftc -plugin-path -Xswiftc "$plugins"
           -Xlinker -F"$frameworks" -Xlinker -rpath -Xlinker "$frameworks")
fi
exec xcrun swift test "${args[@]}" "$@"
