# Mechanic Workflow for Expanding Worldwide

To scale `earth3d` reliably from New York City to every urban corridor on Earth without bespoke fragile scripts, every new city follows the **5-stage mechanic pipeline** below.

## Stage 1 — Scout & Classify (`L0`–`L4`)

1. Run `earth3d coverage` to inspect existing catalog slugs and bounding boxes.
2. Verify upstream open data availability and copyleft/public-domain compatibility (`ODbL-1.0`, `CC-BY-4.0`, `CC0`, or municipal open terms):
   - **Buildings (`Tier 0`..`Tier 3`)**: Always start from **Overture Maps** (`overture` source via STAC GeoParquet Range requests) for global baseline footprints and `building_part`s, then add municipal LoD2 CityGML (`--citygml`) or CityJSON (`--cityjson`) if the city is `L3`.
   - **Aerial Orthophoto**: Identify the city's `{z}/{y}/{x}` or WMTS endpoint with CORS enabled (e.g. `USGSImageryOnly` for US, `PDOK Luchtfoto` for Netherlands, `GSI Ortho` for Japan, `IGN BD ORTHO` for France).
   - **Water, Bridges & Tunnels**: Enable `water,bridges,tunnels,trees` in `--sources` to fuse Overture `base/water` vector polygons (`water_*.glb`), Overture `base/land_cover` canopy scatter (`trees.json`), curated & 2D PCA-oriented `base/infrastructure` 3D bridges (`bridges.glb`), and OSM/curated 3D tunnel portals & approaches (`tunnels.glb`) while automatically suppressing overlapping municipal bridge towers (`suppress_buildings_overlapping_bridges`). See [**EPS-1 Photorealism Standard**](./photorealism-standard.md) for the full fidelity spec.

## Stage 2 — Register Preset in `earth3d-core`

Add any new recurring corridor to `GLOBAL_COVERAGE_CATALOG` in `crates/earth3d-core/src/coverage.rs` (`#![no_std]` + `alloc`) and optional clipping hull in `crates/earth3d-core/src/manifest.rs`. Both `earth3d coverage` and `earth3d build-region --region <slug>` read from the same canonical Rust registry.

## Stage 3 — Mechanically Build Corridor (`--clip-polygon`) or Concentric Rings

Either clip a whole island/metro cleanly with `--clip-polygon` (with `water,trees,bridges`) or split ultra-dense metros into hero + outer rings so deployed artifacts fit cleanly in GitHub Pages and GPU budgets:

```bash
# Single-command Whole Corridor build (e.g. Whole Manhattan + 7 Bridges + Tunnels + Vector Water + Trees)
./target/release/earth3d build-region \
  --region nyc-manhattan \
  --clip-polygon manhattan-corridor \
  --sources overture,nyc-opendata,nyc-citygml,water,trees,bridges,tunnels,dem,imagery \
  --cache-dir cache \
  --out-dir dist/nyc-manhattan

# Alternative: Outer Skyline Context Ring (`--exclude-bbox` + `--min-height`)
./target/release/earth3d build-region \
  --region nyc-harbor \
  --exclude-bbox -74.022,40.698,-73.988,40.730 \
  --min-height 16 \
  --sources overture,nyc-opendata,water,bridges,dem,imagery \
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

## Stage 5 — Publish S3 Catalog, Verify Offline Pack & Promote Tier

1. Deploy `dist/<slug>/3dtiles/` + `buildings.pmtiles` + `trees.json` to **Cloudflare R2** / S3 (`earth3d publish`) or GitHub Pages, and emit the machine-readable S3 index + globe GeoJSON:
   ```bash
   earth3d export-catalog --dist dist --out-dir site_out --base-url https://cdn.example.com/earth3d --pack-prefix data
   earth3d download-pack --catalog https://cdn.example.com/earth3d/data/catalog.json --region <slug> --out-dir ./offline_packs/<slug>
   ```
2. Open `photoreal-viewer.html?region=<slug>` and check console errors, shadows, rooftop superstructures, bridge alignments, tunnel portals, and water shorelines.
3. Promote the region's `ReadinessLevel` in `GLOBAL_COVERAGE_CATALOG` (e.g. `L2 -> L3` or `L3 -> L4`) and rebuild the mdBook coverage atlas.
