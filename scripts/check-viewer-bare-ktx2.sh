#!/usr/bin/env bash
# Some publishers' tiles point a glTF texture straight at a KTX2 image, without the
# KHR_texture_basisu extension. The stock loader cannot decode such an image and the mesh is
# drawn white, so the viewer's tile loader must route those textures to its KTX2 decoder.
# Usage: scripts/check-viewer-bare-ktx2.sh [repo-root]
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
viewer="$root/book/photoreal-viewer.html"
[ -f "$viewer" ] || { echo "check-viewer-bare-ktx2: $viewer not found" >&2; exit 1; }

body=$(awk '/^    function bareKtx2Textures\(/ { on = 1 } on { print } on && /^    }$/ { exit }' "$viewer")
if [ -z "$body" ] || ! grep -qE '\.register\(bareKtx2Textures\)' "$viewer"; then
    echo "check-viewer-bare-ktx2: the tile loader does not register bareKtx2Textures" >&2
    exit 1
fi
if ! printf '%s\n' "$body" | grep -q 'mimeType !== "image/ktx2"' \
    || ! printf '%s\n' "$body" | grep -q 'loadTextureImage(index, texture.source, tileDecoders.ktx2)'; then
    echo "check-viewer-bare-ktx2: bareKtx2Textures must hand image/ktx2 sources to the KTX2 decoder" >&2
    exit 1
fi
echo "check-viewer-bare-ktx2: ok"
