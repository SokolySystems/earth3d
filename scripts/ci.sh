#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

for check in scripts/check-*.sh; do
    "$check"
done
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets --all-features
# A crate built alone resolves only its own dependency features, so one that leans on a
# feature another member enables passes the workspace build and fails by itself.
for manifest in crates/*/Cargo.toml; do
    cargo check --quiet --all-targets --manifest-path "$manifest"
done
RUSTDOCFLAGS="-D missing_docs -D rustdoc::broken_intra_doc_links" cargo doc --workspace --all-features --no-deps
cargo build --release --target thumbv7em-none-eabihf -p earth3d-core -p earth3d
cargo build --release --target wasm32-unknown-unknown -p earth3d-core -p earth3d
echo "==> earth3d CI passed"
