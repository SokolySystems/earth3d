#!/usr/bin/env bash
# Puts the catalog, coverage data and map engine of the site into <site-dir> and writes the
# book's coverage tables. Region data comes from one of two places:
#   store  the published prefix at $EARTH3D_PUBLIC_BASE_URL/$EARTH3D_PREFIX: the site gets a
#          copy of the published catalog with absolute URLs and hosts no tiles.
#   pages  when no base URL is configured, or its catalog is unreachable or lists no built
#          region: every entry of the region list is built here and hosted on the site, so
#          the site never goes dark.
# The mode and its reason are printed, appended to $GITHUB_STEP_SUMMARY and written to
# $GITHUB_OUTPUT as `mode`.
# Usage: scripts/build-site-data.sh <site-dir>
# Environment: EARTH3D_PUBLIC_BASE_URL, EARTH3D_PREFIX (earth3d), EARTH3D_SITE_URL (.),
#   EARTH3D_BIN (target/release/earth3d), EARTH3D_REGIONS (regions.json),
#   EARTH3D_CACHE_DIR (cache), EARTH3D_MARKDOWN (book/src/generated/coverage.md)
set -euo pipefail

site="${1:?usage: build-site-data.sh <site-dir>}"
root="$(cd "$(dirname "$0")/.." && pwd)"
bin="${EARTH3D_BIN:-$root/target/release/earth3d}"
regions="${EARTH3D_REGIONS:-$root/regions.json}"
cache="${EARTH3D_CACHE_DIR:-cache}"
markdown="${EARTH3D_MARKDOWN:-$root/book/src/generated/coverage.md}"
prefix="${EARTH3D_PREFIX:-earth3d}"
base="${EARTH3D_PUBLIC_BASE_URL:-}"
base="${base%/}"

mkdir -p "$site"
mode=pages
if [ -z "$base" ]; then
    reason="EARTH3D_PUBLIC_BASE_URL is not set"
elif "$bin" export-catalog --from-catalog "$base/$prefix/data/catalog.json" \
    --out-dir "$site" --markdown "$markdown"; then
    mode=store
    reason="catalog read from the published prefix '$prefix'"
else
    reason="the published catalog under prefix '$prefix' is unreachable or lists no built region"
fi

if [ "$mode" = pages ]; then
    echo "::warning::Site data falls back to building the region list here: $reason"
    while IFS=$'\t' read -r slug serve; do
        [ -n "$slug" ] || continue
        "$bin" build-region --from "$regions" --slug "$slug" \
            --cache-dir "$cache" --out-dir "dist/$slug"
        # Pages has a size limit; the .3tz archive and ML export stay out of the site.
        if [ "$serve" = full ]; then serve=streaming; fi
        "$bin" publish --dist "dist/$slug" --serve "$serve" --copy-to "$site/data/$slug"
    done < <("$bin" regions-plan --file "$regions" --format tsv)
    "$bin" export-catalog --dist "$site/data" --out-dir "$site" \
        --base-url "${EARTH3D_SITE_URL:-.}" --pack-prefix data --markdown "$markdown"
fi

"$root/scripts/fetch-map-engine.sh" "$site/engine"

summary="Site data mode: **$mode** ($reason)"
echo "build-site-data: $summary"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then echo "### $summary" >> "$GITHUB_STEP_SUMMARY"; fi
if [ -n "${GITHUB_OUTPUT:-}" ]; then echo "mode=$mode" >> "$GITHUB_OUTPUT"; fi
