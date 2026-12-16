#!/usr/bin/env bash
# Requires a signed simulate subscription with windows and street lights.
# Set SIMULATE_REQUIRE_MLT=1 to fail if only vector buildings are admitted.
# SIMULATE_CHECK_DRAPES=1 exercises desktop texture resizing with signed PMTiles imagery.
# SIMULATE_CHECK_CITY_PACING=1 compares unpaced and budgeted streaming at the same zoom.
# SIMULATE_NEAR_MESH_DETAIL=1 lets pacing reduce distant mesh coverage for smaller uploads.
# With pacing enabled, SIMULATE_SKYLINE_REFERENCE points to a matching full z15
# replay directory for comparison with a signed --mesh-skyline city.
# SIMULATE_CITY_KBPS optionally caps the paced run's local tile payload in decimal kbit/s.
# SIMULATE_CHECK_MESH_FLIGHT=1 runs the signed z15/z16 handoff audit instead
# of the static comparison. Use a city-center approach with room to turn.
# SIMULATE_CITY_KBPS also limits this flight (default 12582.912 kbit/s).
# SIMULATE_CITY_CACHE_BYTES bounds reusable signed city payloads during the flight.
# A layer needs both offline and cache grants. Zero disables reuse (default).
# SIMULATE_SHARED_RESIDENCY=1 includes the city cache and read pool in the
# resident target. Visible scenery and terrain growth take priority.
# SIMULATE_FIRST_LAP_RESERVE_MIB releases host memory at the second lap
# to test recovery with a fixed SIMULATE_MESH_RESIDENT_MIB target.
# SIMULATE_MESH_TRACE=1 also writes maplibre.json with per-frame CPU stages
# and GPU pass timestamps when the device supports them. Trace runs add overhead.
# SIMULATE_SCENERY_TARGET_US enables redraw pacing from measured submission
# plus GPU wait per mono view or stereo pair. Unset leaves device pacing alone.
# SIMULATE_MESH_LAPS repeats the 480-frame circuit on the same map (default 1).
# SIMULATE_MESH_RESIDENT_MIB enables adaptive drapes at a logical scene budget.
# Slow runs can hold the final pose for catch-up. The timing summary excludes
# the hold. See flight.json for per-frame delivery, residency and render waits.
# SF Downtown example pose '[37.786,-122.406,300,36,-13]'
# NYC Midtown example pose '[40.746,-73.994,365,29.8,-12]'
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "Usage: $0 LIBRARY_ROOT TRUST_DIR REGION '[lat_deg,lon_deg,alt_msl_m,heading_deg,pitch_deg]' NEW_OUTPUT_DIR" >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/.." && pwd)
export SIMULATE_EARTH3D_ROOT SIMULATE_EARTH3D_TRUST SIMULATE_VISUAL_OUT_DIR
SIMULATE_EARTH3D_ROOT=$(cd "$1" && pwd)
SIMULATE_EARTH3D_TRUST=$(cd "$2" && pwd)
export SIMULATE_CITY_REGION="$3" SIMULATE_CITY_POSE="$4"
mkdir -- "$5"
SIMULATE_VISUAL_OUT_DIR=$(cd "$5" && pwd)
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target/simulate}"
if [[ ${SIMULATE_CHECK_MESH_FLIGHT:-0} == 1 ]]; then
    for mode in mono-day stereo-night stereo-route; do
        mkdir -- "$5/$mode"
        stereo=0
        route=0
        if [[ $mode != mono-day ]]; then stereo=1; fi
        if [[ $mode == stereo-route ]]; then route=1; fi
        SIMULATE_VISUAL_OUT_DIR="$SIMULATE_VISUAL_OUT_DIR/$mode" SIMULATE_MESH_STEREO="$stereo" SIMULATE_MESH_ROUTE="$route" \
            cargo test --manifest-path "$root/integrations/simulate/Cargo.toml" --release --lib \
            -- --ignored --exact preview::tests::flight::native::coverage::mesh_flight
        test -s "$5/$mode/flight.json"
    done
    exit 0
fi
cargo test --manifest-path "$root/integrations/simulate/Cargo.toml" --release --lib \
    -- --ignored --exact preview::tests::flight::native::city::city_replay
cat "$SIMULATE_VISUAL_OUT_DIR/city.json"
echo
