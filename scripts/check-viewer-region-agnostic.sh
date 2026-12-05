#!/usr/bin/env bash
# The photoreal viewer must stay region-agnostic: every per-city value comes from the region
# manifest's `viewer` hints or is derived from the data. Fails on city or landmark names and on
# hard-coded lon/lat pairs in code; `//` comments are ignored.
# Usage: scripts/check-viewer-region-agnostic.sh [repo-root]
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
viewer="$root/book/photoreal-viewer.html"
[ -f "$viewer" ] || { echo "check-viewer-region-agnostic: $viewer not found" >&2; exit 1; }

names='nyc|new[ _-]?york|manhattan|brooklyn|battery|hudson|rotterdam|erasmus|maas|tokyo|shinjuku|amsterdam|london|paris'
# Two decimals of at least four places separated by a comma, one of them at least 1 in
# magnitude: a lon,lat or lat,lon literal, but not unit-range shader weights such as luma
big='-?[1-9][0-9]{0,2}\.[0-9]{4,}'
any='-?[0-9]{1,3}\.[0-9]{4,}'
sep='[[:space:]]*,[[:space:]]*'
lonlat="$big$sep$any|$any$sep$big"

hits=$(sed -E 's#(^|[^:])//.*$#\1#' "$viewer" | grep -nEi "\b($names)\b|$lonlat" || true)
if [ -n "$hits" ]; then
    echo "check-viewer-region-agnostic: city/landmark literals in book/photoreal-viewer.html:" >&2
    echo "$hits" >&2
    exit 1
fi
echo "check-viewer-region-agnostic: ok"
