#!/usr/bin/env bash
# Requires the signed helsinki-port compact subscription for simulate, the
# harbour wheel's tiles/ directory and the photomesh replay's dem/ directory.
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "Usage: $0 LIBRARY_ROOT TRUST_DIR WHEEL_TILES HARBOUR_DEM NEW_OUTPUT_DIR" >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/.." && pwd)
export SIMULATE_EARTH3D_ROOT SIMULATE_EARTH3D_TRUST SIMULATE_VISUAL_OUT_DIR
export SIMULATE_LANDMARK_DIR SIMULATE_HARBOUR_DEM
SIMULATE_EARTH3D_ROOT=$(cd "$1" && pwd)
SIMULATE_EARTH3D_TRUST=$(cd "$2" && pwd)
SIMULATE_LANDMARK_DIR=$(cd "$3" && pwd)
SIMULATE_HARBOUR_DEM=$(cd "$4" && pwd)
mkdir -- "$5"
SIMULATE_VISUAL_OUT_DIR=$(cd "$5" && pwd)
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target/simulate}"
cargo test --manifest-path "$root/integrations/simulate/Cargo.toml" --release --lib \
    -- --ignored --exact preview::tests::flight::native::landmark::harbour_replay
cat "$SIMULATE_VISUAL_OUT_DIR/harbour.json"
echo
