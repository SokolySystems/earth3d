#!/usr/bin/env bash
# Use --installed for a signed city subscription or pass an authoring directory
# alongside a compact subscription. All modes need the harbour DEM.
# --cluster and --stereo use three signed instances at latitude 60.16715 and MSL 19 m.
# Pack harbour-wheel at longitude 24.95945 and synthetic copies test-center
# at 24.95850 and test-west at 24.95755, all with 2 m coarse error.
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "Usage: $0 LIBRARY_ROOT TRUST_DIR WHEEL_TILES|--installed|--cluster|--stereo HARBOUR_DEM NEW_OUTPUT_DIR" >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/.." && pwd)
export SIMULATE_EARTH3D_ROOT SIMULATE_EARTH3D_TRUST SIMULATE_VISUAL_OUT_DIR
export SIMULATE_LANDMARK_DIR SIMULATE_HARBOUR_DEM
SIMULATE_EARTH3D_ROOT=$(cd "$1" && pwd)
SIMULATE_EARTH3D_TRUST=$(cd "$2" && pwd)
unset SIMULATE_LANDMARK_CLUSTER SIMULATE_LANDMARK_STEREO
if [[ $3 == --stereo ]]; then
    unset SIMULATE_LANDMARK_DIR
    export SIMULATE_LANDMARK_CLUSTER=1 SIMULATE_LANDMARK_STEREO=1
elif [[ $3 == --cluster ]]; then
    unset SIMULATE_LANDMARK_DIR
    export SIMULATE_LANDMARK_CLUSTER=1
elif [[ $3 == --installed ]]; then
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
if [[ $3 == --stereo ]]; then
    captures=( {mvt,mlt}-{lit,rain,coarse}-{left,right}.png )
elif [[ $3 == --cluster ]]; then
    captures=( {mvt,mlt}-{shared,coarse,mixed,restored,separate,removed}.png )
else
    captures=( {mvt,mlt}-{noon,dusk,night,rain,limited,reload}.png )
fi
for capture in "${captures[@]}"; do
    cmp "$output/$capture" "$output/mlt-first/$capture"
done
