#!/bin/bash
# One reviewed list for both Xcode and the standalone macOS build.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
dest="${1:?Expected a Phone resource directory}"
mkdir -p "$dest"
while IFS= read -r path; do
    name="${path##*/}"
    source="$root/../docs/proactive/$name"
    [[ -f "$source" && ! -L "$source" ]] || { echo "Missing resource: $name" >&2; exit 1; }
    cp "$source" "$dest/$name"
done < "$root/Assets/Phone.xcfilelist"
