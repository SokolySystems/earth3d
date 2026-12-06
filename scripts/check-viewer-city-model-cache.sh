#!/usr/bin/env bash
# A city-model tile cache that fills stops finer tiles from loading and leaves the view coarse
# with nothing wrong on screen: the viewer must say so in its status line, and must not hold a
# pointer-driven (desktop) display to the cap meant for phones and tablets.
# Usage: scripts/check-viewer-city-model-cache.sh [repo-root]
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
viewer="$root/book/photoreal-viewer.html"
[ -f "$viewer" ] || { echo "check-viewer-city-model-cache: $viewer not found" >&2; exit 1; }

caps=$(grep -E '^ *const CITY_MODEL_CACHE_MB = ' "$viewer" | grep -oE '\? *[0-9]+ *: *[0-9]+' || true)
touch_mb=$(printf '%s' "$caps" | grep -oE '[0-9]+' | sed -n 1p)
desktop_mb=$(printf '%s' "$caps" | grep -oE '[0-9]+' | sed -n 2p)
if [ -z "$touch_mb" ] || [ -z "$desktop_mb" ] || ! grep -qE 'CITY_MODEL_CACHE_MB = .*pointer: coarse' "$viewer"; then
    echo "check-viewer-city-model-cache: CITY_MODEL_CACHE_MB must pick a cap by pointer type" >&2
    exit 1
fi
if [ "$desktop_mb" -lt 1536 ] || [ "$touch_mb" -gt "$desktop_mb" ]; then
    echo "check-viewer-city-model-cache: desktop cap ${desktop_mb} MB is below what a dense" >&2
    echo "photomesh view needs, or below the touch cap ${touch_mb} MB" >&2
    exit 1
fi
if ! grep -qE 'cachedBytes >= CITY_MODEL_CACHE_BYTES \? ".*detail reduced' "$viewer"; then
    echo "check-viewer-city-model-cache: the status line must report a full city-model cache" >&2
    exit 1
fi
echo "check-viewer-city-model-cache: ok"
