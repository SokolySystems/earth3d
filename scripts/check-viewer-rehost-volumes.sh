#!/usr/bin/env bash
# A rehosted layer holds only the tiles over its region, while the publisher's tileset documents
# name every tile. The viewer must leave out the tiles beyond the copy whatever volume type the
# publisher writes: a rule that reads only `region` volumes asks for every missing tile of a
# box- or sphere-volume tileset and reports each as a failure.
# Usage: scripts/check-viewer-rehost-volumes.sh [repo-root]
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
viewer="$root/book/photoreal-viewer.html"
[ -f "$viewer" ] || { echo "check-viewer-rehost-volumes: $viewer not found" >&2; exit 1; }

body=$(awk '/const volumeExtent = \(tile, parentTile\) => \{/ { on = 1 } on { print } on && /^        };$/ { exit }' "$viewer")
[ -n "$body" ] || { echo "check-viewer-rehost-volumes: volumeExtent not found" >&2; exit 1; }
for kind in region box sphere; do
    if ! printf '%s\n' "$body" | grep -q "volume?*\.$kind"; then
        echo "check-viewer-rehost-volumes: volumeExtent does not read $kind volumes" >&2
        exit 1
    fi
done
if ! printf '%s\n' "$body" | grep -q 'parentTile?.engineData?.transform'; then
    echo "check-viewer-rehost-volumes: box and sphere volumes must be placed by the parent's transform" >&2
    exit 1
fi
echo "check-viewer-rehost-volumes: ok"
