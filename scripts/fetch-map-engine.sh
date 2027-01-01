#!/usr/bin/env bash
# Downloads the maplibre-rs-experimental WASM demo bundle at a pinned commit of that
# repository's gh-pages branch into <dest> (the site's engine/ directory), verifying the
# SHA-256 of every file. The bundle is served same-origin so `?example=` modules load; nothing
# from it is committed to this repository.
# Usage: scripts/fetch-map-engine.sh <dest-dir>
set -euo pipefail

dest="${1:?usage: fetch-map-engine.sh <dest-dir>}"

engine_repo="luofang34/maplibre-rs-experimental"
engine_commit="3df6532d635d85a62b8ab6619a29163a24c410a4"
engine_path="docs/book/examples/demo"
base="https://raw.githubusercontent.com/${engine_repo}/${engine_commit}/${engine_path}"

# "<sha256>  <file>" per bundle file.
pins='
e0664d5169bca16a21e3efcede7caeeb215683b9d0a8d3d762008e538f91f913  index.html
2e9de788eeeab58a839cdf1b913aa393d6aba28aa260169c150a0f31be96ae17  index.js
e67b232b92901548a1e7186ffc4a339dce8c7064b81676736400cc7f5a005b83  maplibre_bg-Cozzu3EN.wasm
53732646c6170e4ca5ef26a213b5477526b24ca654fcc9b0597548e6fd0076c1  maplibre_tile_worker_bg-BfxOLh6C.wasm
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
