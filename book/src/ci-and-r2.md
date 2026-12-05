# GitHub Actions CI/CD & Cloudflare R2

Heavy regional builds (`nyc-corridor`, `nyc-metro`, `us-delaware`, or full `nyc-citygml`) run in GitHub Actions rather than tying up local workstations.

## Workflows

- **CI Gate ([`.github/workflows/ci.yml`](https://github.com/luofang34/earth3d/blob/main/.github/workflows/ci.yml))**: Runs `./scripts/ci.sh` on every push to `main` and every pull request (`check-structure.sh`, `cargo fmt --check`, `clippy -D warnings`, `cargo test`, `cargo doc -D missing_docs`, and `#![no_std]` cross-compiles for `thumbv7em-none-eabihf` and `wasm32-unknown-unknown`).
- **Production Build & Publish ([`.github/workflows/build-publish.yml`](https://github.com/luofang34/earth3d/blob/main/.github/workflows/build-publish.yml))**: Manual `workflow_dispatch` pipeline that builds a chosen region, verifies all outputs (`earth3d inspect`), and uploads `buildings.pmtiles`, `buildings.3tz`, `3dtiles/tileset.json`, `3dtiles/tiles/*.glb`, `ml_ground_truth.jsonl`, `viewer.html`, and `manifest.json` to Cloudflare R2 using pure-Rust AWS SigV4.
- **GitHub Pages Book & Showcase ([`.github/workflows/pages.yml`](https://github.com/luofang34/earth3d/blob/main/.github/workflows/pages.yml))**: Builds the `nyc-manhattan`, `rotterdam-centre` and `nyc-harbor` regions, fetches the pinned `maplibre-rs-experimental` bundle into `engine/` (`scripts/fetch-map-engine.sh`, SHA-256 verified), runs `earth3d export-catalog` to write `data/catalog.json`, `data/coverage_regions.geojson`, one style per built region and the coverage tables this book includes, then compiles Rust API docs, builds this `mdbook`, and deploys the site.

## Required Cloudflare R2 Environment Secrets

The publish job runs in the `Cloudflare-r2` environment. Configure these in **GitHub → Settings → Environments → `Cloudflare-r2` → Environment secrets**:

| Secret Name | Required | Description |
|---|---|---|
| `R2_ENDPOINT` | Yes | `https://<account_id>.r2.cloudflarestorage.com` |
| `R2_BUCKET` | Yes | Target Cloudflare R2 bucket name |
| `R2_ACCESS_KEY_ID` | Yes | R2 S3 API Access Key ID |
| `R2_SECRET_ACCESS_KEY` | Yes | R2 S3 API Secret Access Key |
| `R2_PUBLIC_BASE_URL` | Optional | Public custom domain for printing live `viewer.html` / `PMTiles` / `3D Tiles` links |

## Hybrid R2 + IPFS Distribution

- **Real-time streaming (`PMTiles` + `3D Tiles`)**: Served from Cloudflare R2 (`$0.015/GB/mo`, zero egress fees, edge-cached HTTP `206` Range requests).
- **Bulk offline archives & ODbL sharing**: Regional `.pmtiles` and `.3tz` bundles can be pinned on Kubo / IPFS Cluster with deterministic chunking (`--cid-version=1 --raw-leaves --chunker=size-1048576`) via `earth3d publish --ipfs-api ...`.
