#!/usr/bin/env bash
# Use --installed for a signed city subscription or pass an authoring directory
# alongside a compact subscription. Both modes need the harbour DEM.
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "Usage: $0 LIBRARY_ROOT TRUST_DIR WHEEL_TILES|--installed HARBOUR_DEM NEW_OUTPUT_DIR" >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/.." && pwd)
export SIMULATE_EARTH3D_ROOT SIMULATE_EARTH3D_TRUST SIMULATE_VISUAL_OUT_DIR
export SIMULATE_LANDMARK_DIR SIMULATE_HARBOUR_DEM
SIMULATE_EARTH3D_ROOT=$(cd "$1" && pwd)
SIMULATE_EARTH3D_TRUST=$(cd "$2" && pwd)
if [[ $3 == --installed ]]; then
    unset SIMULATE_LANDMARK_DIR
else
    SIMULATE_LANDMARK_DIR=$(cd "$3" && pwd)
fi
SIMULATE_HARBOUR_DEM=$(cd "$4" && pwd)
mkdir -- "$5"
output=$(cd "$5" && pwd)
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target/simulate}"
run_harbour_replay() {
    SIMULATE_VISUAL_OUT_DIR=$1
    cargo test --manifest-path "$root/integrations/simulate/Cargo.toml" --release --lib \
        -- --ignored --exact preview::tests::flight::native::landmark::harbour_replay
    cat "$SIMULATE_VISUAL_OUT_DIR/harbour.json"
    echo
}

# The first format pays for shared GPU initialization. Start a fresh process for each order.
unset SIMULATE_MLT_FIRST
run_harbour_replay "$output"
mkdir -- "$output/mlt-first"
export SIMULATE_MLT_FIRST=1
run_harbour_replay "$output/mlt-first"
for capture in {mvt,mlt}-{noon,dusk,night,rain,limited,reload}.png; do
    cmp "$output/$capture" "$output/mlt-first/$capture"
done
