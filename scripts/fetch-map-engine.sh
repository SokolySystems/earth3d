#!/usr/bin/env bash
# Downloads the maplibre-rs-experimental WASM demo bundle at a pinned commit of that
# repository's gh-pages branch into <dest> (the site's engine/ directory), verifying the
# SHA-256 of every file. The bundle is served same-origin so `?example=` modules load; nothing
# from it is committed to this repository.
# Usage: scripts/fetch-map-engine.sh <dest-dir>
set -euo pipefail

dest="${1:?usage: fetch-map-engine.sh <dest-dir>}"

engine_repo="luofang34/maplibre-rs-experimental"
engine_commit="ef1a9ddbc9cfb96c98da80197912673b859df4b7"
engine_path="docs/book/examples/demo"
base="https://raw.githubusercontent.com/${engine_repo}/${engine_commit}/${engine_path}"

# "<sha256>  <file>" per bundle file.
pins='
e0664d5169bca16a21e3efcede7caeeb215683b9d0a8d3d762008e538f91f913  index.html
b4278188500de7ce7cac27b5778490f2fbaa4eed73f9a0a541d63c63dc613f00  index.js
22c795e757171350067fbc2f6b502a4444fca7f6dec11705e1b77da17a09b17b  maplibre_bg-BWaguP5O.wasm
c6723cb09132ca114a1121c3b9d0245c8e0e2a6e7263ac423fc7f402ecfe25ec  maplibre_tile_worker_bg-DsaVao4t.wasm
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
