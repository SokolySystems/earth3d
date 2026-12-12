#!/usr/bin/env bash
# Downloads the maplibre-rs-experimental WASM demo bundle at a pinned commit of that
# repository's gh-pages branch into <dest> (the site's engine/ directory), verifying the
# SHA-256 of every file. The bundle is served same-origin so `?example=` modules load; nothing
# from it is committed to this repository.
# Usage: scripts/fetch-map-engine.sh <dest-dir>
set -euo pipefail

dest="${1:?usage: fetch-map-engine.sh <dest-dir>}"

engine_repo="luofang34/maplibre-rs-experimental"
engine_commit="c2d1cd97d1f6ebe333d09bd0a71e4d928bf13b4b"
engine_path="docs/book/examples/demo"
base="https://raw.githubusercontent.com/${engine_repo}/${engine_commit}/${engine_path}"

# "<sha256>  <file>" per bundle file.
pins='
e0664d5169bca16a21e3efcede7caeeb215683b9d0a8d3d762008e538f91f913  index.html
a473b28a082caf34793b029da027af3002cf3c73523b7797d24199068d427bb5  index.js
e12880e57cb8e4190b5112a4f6cfa01d2cc93cb853cd8618ecbfda48726f200e  maplibre_bg-CBAiwsDz.wasm
0f3ea1fd3eec9c514b25e402d2a5369101bef414ade8f91acb54b17053e70906  maplibre_tile_worker_bg-Bbrtbt0A.wasm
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
