#!/usr/bin/env bash
# Which regions a push has to rebuild. A change to the builder can alter any region's output,
# so it rebuilds them all; a change to the region list alone rebuilds only the entries it
# added or edited, which keeps a new region from re-mirroring every other one.
# Usage: scripts/regions-to-rebuild.sh <before regions.json or ''> <after regions.json> < changed-paths
# Prints the comma-separated slugs to rebuild, or nothing when every region must be rebuilt.
set -euo pipefail

before="${1:-}"
after="${2:?usage: regions-to-rebuild.sh <before regions.json or ''> <after regions.json> < changed-paths}"

list_changed=0
while IFS= read -r path; do
    case "$path" in
        regions.json) list_changed=1 ;;
        crates/* | Cargo.toml | .github/workflows/build-publish.yml | .github/workflows/region.yml)
            exit 0
            ;;
    esac
done

# Without both lists to compare there is no telling which entries are new.
if [ "$list_changed" = 0 ] || [ -z "$before" ] || [ ! -s "$before" ]; then
    exit 0
fi
by_slug='.regions | map({key: .slug, value: .}) | from_entries'
jq -rn --argjson old "$(jq -c "$by_slug" "$before")" --argjson new "$(jq -c "$by_slug" "$after")" \
    '[$new | to_entries[] | select($old[.key] != .value) | .key] | join(",")'
