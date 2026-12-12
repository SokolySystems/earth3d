#!/usr/bin/env bash
# The region map's mesh mode must name what the build writes and the catalog publishes, and
# must stay off unless asked for: its `mesh` layer reads the source layer the encoder names,
# its source is the catalog's `mesh_pmtiles` URL, and only `buildings=mesh` replaces the
# extrusions, which every engine build can draw.
# Usage: scripts/check-region-map-meshes.sh [repo-root]
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
map="$root/book/region-map.js"
encoder="$root/crates/earth3d-pack/src/mesh_tiles.rs"
schema="$root/crates/earth3d-publish/src/catalog/catalog.schema.json"
fail() { echo "check-region-map-meshes: $1" >&2; exit 1; }
for file in "$map" "$encoder" "$schema"; do
    [ -f "$file" ] || fail "$file not found"
done

layer=$(sed -nE 's/^pub const MESH_LAYER: &str = "([^"]+)";$/\1/p' "$encoder")
[ -n "$layer" ] || fail "MESH_LAYER not found in crates/earth3d-pack/src/mesh_tiles.rs"
grep -qF "\"source-layer\": \"$layer\"" "$map" \
    || fail "book/region-map.js has no mesh layer reading source layer '$layer'"
grep -qF '"mesh_pmtiles"' "$schema" \
    || fail "the catalog schema does not name urls.mesh_pmtiles"
grep -qF 'entry.urls.mesh_pmtiles' "$map" \
    || fail "book/region-map.js does not take the mesh archive from urls.mesh_pmtiles"
grep -qF 'params.get("buildings") === "mesh"' "$map" \
    || fail "book/region-map.js must draw meshes only for buildings=mesh"
echo "check-region-map-meshes: ok"
