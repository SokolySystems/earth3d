#!/usr/bin/env bash
# Road tiles are quantized, so GLTFLoader gives their meshes a normalized Int8 normal attribute.
# Recomputing normals in it overflows and shades scattered ribbon triangles black: the viewer
# must give a draped road mesh a Float32 normal attribute before it recomputes normals.
# Usage: scripts/check-viewer-road-normals.sh [repo-root]
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
viewer="$root/book/photoreal-viewer.html"
[ -f "$viewer" ] || { echo "check-viewer-road-normals: $viewer not found" >&2; exit 1; }

body=$(awk '/^    function drapeRoadMesh\(/ { on = 1 } on { print } on && /^    }$/ { exit }' "$viewer")
[ -n "$body" ] || { echo "check-viewer-road-normals: drapeRoadMesh not found" >&2; exit 1; }

float_at=$(printf '%s\n' "$body" | grep -nE 'setAttribute\("normal", new THREE\.BufferAttribute\(new Float32Array' | head -1 | cut -d: -f1 || true)
compute_at=$(printf '%s\n' "$body" | grep -nE 'computeVertexNormals\(\)' | head -1 | cut -d: -f1 || true)
if [ -z "$compute_at" ]; then
    echo "check-viewer-road-normals: ok (drapeRoadMesh does not recompute normals)"
    exit 0
fi
if [ -z "$float_at" ] || [ "$float_at" -gt "$compute_at" ]; then
    echo "check-viewer-road-normals: drapeRoadMesh recomputes normals without first giving the" >&2
    echo "mesh a Float32 normal attribute; quantized tiles would shade black triangles" >&2
    exit 1
fi
echo "check-viewer-road-normals: ok"
