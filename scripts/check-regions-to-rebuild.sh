#!/usr/bin/env bash
# The publish workflow rebuilds only what scripts/regions-to-rebuild.sh names, so a wrong
# answer there leaves a region stale in the store without any job failing. This runs it over
# the cases that matter and holds it to the workflow's own push paths.
# Usage: scripts/check-regions-to-rebuild.sh [repo-root]
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
pick="$root/scripts/regions-to-rebuild.sh"
workflow="$root/.github/workflows/build-publish.yml"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

region() { printf '{"slug":"%s","bbox":[%s],"sources":["overture"]}' "$1" "$2"; }
printf '{"schema_version":1,"regions":[%s,%s]}' "$(region a 1,2,3,4)" "$(region b 5,6,7,8)" > "$tmp/before.json"
printf '{"schema_version":1,"regions":[%s,%s,%s]}' \
    "$(region a 1,2,3,4)" "$(region b 5,6,7,9)" "$(region c 0,0,1,1)" > "$tmp/after.json"

failed=0
expect() {
    local what="$1" want="$2" got="$3"
    if [ "$got" != "$want" ]; then
        echo "check-regions-to-rebuild: $what: expected '$want', got '$got'" >&2
        failed=1
    fi
}

expect "an edited and an added entry" "b,c" \
    "$(printf 'regions.json\nbook/src/credits.md\n' | "$pick" "$tmp/before.json" "$tmp/after.json")"
expect "a list change with nothing to compare against" "" \
    "$(printf 'regions.json\n' | "$pick" "" "$tmp/after.json")"
expect "a builder change beside a list change" "" \
    "$(printf 'regions.json\ncrates/earth3d-cli/src/main.rs\n' | "$pick" "$tmp/before.json" "$tmp/after.json")"

# Every path that starts the workflow, other than the region list, must rebuild everything.
paths=$(sed -n '/^  push:/,/^[a-z]/p' "$workflow" | grep -oE '^ +- "[^"]+"' | cut -d'"' -f2)
[ -n "$paths" ] || { echo "check-regions-to-rebuild: no push paths found in $workflow" >&2; exit 1; }
for path in $paths; do
    [ "$path" = "regions.json" ] && continue
    sample="${path//\*\*/any/file.rs}"
    expect "a push touching $path" "" \
        "$(printf 'regions.json\n%s\n' "$sample" | "$pick" "$tmp/before.json" "$tmp/after.json")"
done

[ "$failed" = 0 ] || exit 1
echo "check-regions-to-rebuild: ok"
