#!/usr/bin/env bash
# A signed nyc-midtown vector or compact subscription must already exist for app simulate.
# The benchmark renders from local files on the host GPU. Cargo may fetch build dependencies.
# Set SIMULATE_REQUIRE_WINDOWS=1 to require visible emission from a window_v1 mesh pack.
# Set SIMULATE_REQUIRE_EMBEDDED_STREETS=1 for MLT curb emission and single-archive budget checks.
# Set SIMULATE_REQUIRE_STREETS=1 on packs with street_lights to compare curb emission.
# Set SIMULATE_REQUIRE_VECTOR_WINDOWS=1 to check the footprint path independently.
# SIMULATE_KLGA_DIR optionally points to the library/ and trust/ parent for nyc-laguardia.
# Use --usgs-ground --usgs-3dep for KLGA to resolve the runway ends at night.
# SIMULATE_NATIVE_TIER=handheld or browser exercises those device budgets on the host GPU.
# SIMULATE_REQUIRE_COMPACT=1 checks skyline and upload limits on the signed Z15
# Midtown pack with SIMULATE_GROUND_MIB=4 and either constrained tier.
set -euo pipefail
if [[ $# != 3 ]]; then
    echo "Usage: $0 LIBRARY_ROOT TRUST_DIR NEW_OUTPUT_DIR" >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/.." && pwd)
export SIMULATE_EARTH3D_ROOT SIMULATE_EARTH3D_TRUST SIMULATE_VISUAL_OUT_DIR
SIMULATE_EARTH3D_ROOT=$(cd "$1" && pwd)
SIMULATE_EARTH3D_TRUST=$(cd "$2" && pwd)
mkdir -- "$3"
SIMULATE_VISUAL_OUT_DIR=$(cd "$3" && pwd)
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target/simulate}"
cargo test --manifest-path "$root/integrations/simulate/Cargo.toml" --release --lib \
    -- --ignored --exact --test-threads=1 \
    preview::tests::signed_midtown_changes_otw_pixels_without_rendering_sensor \
    preview::tests::flight::native::air::midtown_weather \
    preview::tests::flight::native::native_building_comparison \
    preview::tests::flight::signed_midtown_flight
cat "$SIMULATE_VISUAL_OUT_DIR/otw.json"
echo
cat "$SIMULATE_VISUAL_OUT_DIR/flight.json"
echo
cat "$SIMULATE_VISUAL_OUT_DIR/native.json"
echo
cat "$SIMULATE_VISUAL_OUT_DIR/weather.json"
echo
if [[ -n "${SIMULATE_KLGA_DIR:-}" ]]; then
    SIMULATE_EARTH3D_ROOT="$SIMULATE_KLGA_DIR/library" SIMULATE_EARTH3D_TRUST="$SIMULATE_KLGA_DIR/trust" \
        cargo test --manifest-path "$root/integrations/simulate/Cargo.toml" --release --lib \
        -- --ignored --exact preview::tests::flight::weather::airport_weather
    cat "$SIMULATE_VISUAL_OUT_DIR/airport.json"
    echo
fi
