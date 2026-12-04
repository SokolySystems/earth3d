# Mechanic Workflow for Expanding Worldwide

To scale `earth3d` reliably from New York City to every urban corridor on Earth without bespoke fragile scripts, every new city follows the **5-stage mechanic pipeline** below.

## Stage 1 — Scout & Classify (`L0`–`L4`)

1. Run `earth3d coverage` to inspect existing catalog slugs and bounding boxes.
2. Verify upstream open data availability and copyleft/public-domain compatibility (`ODbL-1.0`, `CC-BY-4.0`, `CC0`, or municipal open terms):
   - **Buildings (`Tier 0`..`Tier 3`)**: Always start from **Overture Maps** (`overture` source via STAC GeoParquet Range requests) for global baseline footprints and `building_part`s, then add municipal LoD2 CityGML (`--citygml`) or CityJSON (`--cityjson`) if the city is `L3`.
   - **Aerial Orthophoto**: Identify the city's `{z}/{y}/{x}` or WMTS endpoint with CORS enabled (e.g. `USGSImageryOnly` for US, `PDOK Luchtfoto` for Netherlands, `GSI Ortho` for Japan, `IGN BD ORTHO` for France).
   - **Water & Bridges**: Enable `bridges` in `--sources` to fuse curated landmark bridge geometry + live OSM Overpass viaducts (`way["bridge"="yes"]`), while automatically suppressing overlapping boxy municipal bridge-tower artifacts (`suppress_buildings_overlapping_bridges`).

## Stage 2 — Register Preset in `earth3d-core`

Add any new recurring corridor to `GLOBAL_COVERAGE_CATALOG` in `crates/earth3d-core/src/coverage.rs` (`#![no_std]` + `alloc`). Both `earth3d coverage` and `earth3d build-region --region <slug>` read from the same canonical Rust registry.

## Stage 3 — Mechanically Build Hero Core + Far-Field Context Rings

Split high-density metros into two nested OGC 3D Tiles 1.1 layers so foreground fidelity stays sharp without blowing GitHub Pages or GPU memory budgets:

```bash
# 1. Foreground Hero Core (LoD2 + 3D Bridges + Aerial + DEM)
./target/release/earth3d build-region \
  --region nyc-lower \
  --sources overture,nyc-opendata,nyc-citygml,bridges,dem,imagery \
  --cache-dir cache \
  --out-dir dist/nyc-lower

# 2. Far-Field Skyline Context Ring (skips core hero box & short <16m clutter)
./target/release/earth3d build-region \
  --region nyc-harbor \
  --exclude-bbox -74.022,40.698,-73.988,40.730 \
  --min-height 16 \
  --sources overture,nyc-opendata,dem,imagery \
  --cache-dir cache \
  --out-dir dist/nyc-context
```

For CityJSON / PLATEAU CityGML cities (`L3`), run `ingest` first and pass local LoD2 files:

```bash
earth3d ingest --region nl-amsterdam --cityjson cache/amsterdam.city.jsonl --out dist/nl-amsterdam-in
earth3d build-3dtiles --in dist/nl-amsterdam-in --out dist/nl-amsterdam/buildings.3tz --tileset-dir dist/nl-amsterdam/3dtiles
earth3d build-pmtiles --in dist/nl-amsterdam-in --out dist/nl-amsterdam/buildings.pmtiles
```

## Stage 4 — Automated Quality & Determinism Gates

Every PR and local iteration runs the same deterministic checks before shipping:

```bash
./scripts/check-structure.sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo check -p earth3d-core --no-default-features --target wasm32-unknown-unknown
earth3d inspect --pmtiles dist/<slug>/buildings.pmtiles
earth3d inspect --tz dist/<slug>/buildings.3tz
```

## Stage 5 — Publish, Verify Live & Promote Tier

1. Deploy `dist/<slug>/3dtiles/` + `buildings.pmtiles` to **Cloudflare R2** (`earth3d publish`) or GitHub Pages.
2. Open `photoreal-viewer.html?tileset=./data/<slug>/3dtiles/tileset.json` and check console errors, shadows, bridge clearances, and water shorelines.
3. Promote the region's `ReadinessLevel` in `GLOBAL_COVERAGE_CATALOG` (e.g. `L2 -> L3` or `L3 -> L4`) and rebuild the mdBook coverage atlas.
