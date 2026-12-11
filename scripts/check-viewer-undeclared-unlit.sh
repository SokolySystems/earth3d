#!/usr/bin/env bash
# Some exporters mark glTF materials KHR_materials_unlit without listing the extension in
# extensionsUsed. The stock loader then reads a handler it never made and every tile of the
# mesh fails to load. The viewer must drop the undeclared mark before the loader reads it.
# Usage: scripts/check-viewer-undeclared-unlit.sh [repo-root]
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
viewer="$root/book/photoreal-viewer.html"
[ -f "$viewer" ] || { echo "check-viewer-undeclared-unlit: $viewer not found" >&2; exit 1; }

body=$(awk '/^    function undeclaredUnlitMaterials\(/ { on = 1 } on { print } on && /^    }$/ { exit }' "$viewer")
if [ -z "$body" ] || ! grep -qE '\.register\(undeclaredUnlitMaterials\)' "$viewer"; then
    echo "check-viewer-undeclared-unlit: the tile loader does not register undeclaredUnlitMaterials" >&2
    exit 1
fi
if ! printf '%s\n' "$body" | grep -q 'extensionsUsed?.includes("KHR_materials_unlit")' \
    || ! printf '%s\n' "$body" | grep -q 'delete material.extensions.KHR_materials_unlit'; then
    echo "check-viewer-undeclared-unlit: undeclaredUnlitMaterials must drop the mark only where extensionsUsed omits it" >&2
    exit 1
fi
echo "check-viewer-undeclared-unlit: ok"
