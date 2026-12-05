#!/usr/bin/env bash
# Downloads the maplibre-rs-experimental WASM demo bundle at a pinned commit of that
# repository's gh-pages branch into <dest> (the site's engine/ directory), verifying the
# SHA-256 of every file. The bundle is served same-origin so `?example=` modules load; nothing
# from it is committed to this repository.
# Usage: scripts/fetch-map-engine.sh <dest-dir>
set -euo pipefail

dest="${1:?usage: fetch-map-engine.sh <dest-dir>}"

engine_repo="luofang34/maplibre-rs-experimental"
engine_commit="ab5d1ac523b577c5e7ebe6728e95a301bcbdb903"
engine_path="docs/book/examples/demo"
base="https://raw.githubusercontent.com/${engine_repo}/${engine_commit}/${engine_path}"

# "<sha256>  <file>" per bundle file.
pins='
e0664d5169bca16a21e3efcede7caeeb215683b9d0a8d3d762008e538f91f913  index.html
7d8ffbd7b6b26bd13b923250ba4d7de33ca23f903406fc2b3078ce0c27501267  index.js
3fd1c1ae39d80ca4c347bcabebe0e37336cb938d6e09004a9026897d924e4962  maplibre_bg-DzjCqPBe.wasm
a6dda44fb3939f9246ea73c9383ea85b56fb7aba6cbca69ecb076d733f3f1578  maplibre_tile_worker_bg-CNX3YmrG.wasm
'

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    else
        shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

mkdir -p "$dest"
while read -r want file; do
    [ -n "$file" ] || continue
    tmp="$dest/$file.part"
    curl -sSfL --retry 3 "$base/$file" -o "$tmp"
    got="$(sha256_of "$tmp")"
    if [ "$got" != "$want" ]; then
        rm -f "$tmp"
        echo "fetch-map-engine: $file sha256 $got does not match pinned $want" >&2
        exit 1
    fi
    mv "$tmp" "$dest/$file"
done <<< "$pins"
echo "fetch-map-engine: ${engine_repo}@${engine_commit} -> $dest"
