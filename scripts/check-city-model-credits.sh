#!/usr/bin/env bash
# Every registered city model is someone else's data published under terms that ask for credit.
# The registry tests cover the credit shown in the viewer; this covers the two credit documents,
# which nothing else ties to the registry: each source's `reference` page must be linked from both.
# Usage: scripts/check-city-model-credits.sh [repo-root]
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
registry="$root/crates/earth3d-core/src/coverage/city_model.rs"
[ -f "$registry" ] || { echo "check-city-model-credits: $registry not found" >&2; exit 1; }

references=$(grep -o 'reference: "[^"]*"' "$registry" | cut -d'"' -f2)
[ -n "$references" ] || { echo "check-city-model-credits: no reference pages found in the registry" >&2; exit 1; }
missing=0
for page in $references; do
    for doc in ATTRIBUTION.md book/src/credits.md; do
        if ! grep -qF "$page" "$root/$doc"; then
            echo "check-city-model-credits: $doc does not link $page" >&2
            missing=1
        fi
    done
done
[ "$missing" = 0 ] || exit 1
echo "check-city-model-credits: ok"
