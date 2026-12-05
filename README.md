# earth3d

Copyleft (`AGPL-3.0-or-later`), Rust-first open 3D building pipeline turning open geospatial data into dual-channel streaming assets (`PMTiles` v3 + `OGC 3D Tiles 1.1` `.glb`/`.3tz`) and structured ML / distillation ground truth.

- **Live mdBook & Interactive NYC Showcase:** https://luofang34.github.io/earth3d/
- **Live `maplibre-rs-experimental` WASM 3D Map:** [Open NYC Midtown in WebGPU/WebGL2](https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown.json&lat=40.7549&lon=-73.9840&zoom=14.8&pitch=58&bearing=-24)
- **Rust API Docs:** https://luofang34.github.io/earth3d/api/earth3d/

## Architecture

- **`earth3d-core` / `earth3d`**: `#![no_std]` + `alloc` intermediate representation (`BuildingRecord`, `RoofShape`, `BuildingClass`), WGS84 ECEF/ENU & EPSG:2263 projections, PBR facade style taxonomy, and schema-v2 `RegionManifest`.
- **`earth3d-ingest`**: Pure-Rust open data readers with disk-cached HTTP/Range streaming:
  - Overture Maps Foundation STAC + GeoParquet (`building` + `building_part`) with row-group bbox pruning (`ODbL-1.0`)
  - NYC Open Data Building Footprints (`5zhs-2jue` Socrata GeoJSON, `height_roof` & `ground_elevation`)
  - NYC Official 3D Building Model (`DA_WISE_GML.zip`, EPSG:2263 CityGML via `--sources ...,nyc-citygml`)
  - Overture `transportation/segment` roads, `base/water`, `base/land_cover`, and OpenStreetMap Overpass bridge/tunnel tags (`--sources roads,water,trees,bridges,tunnels`)
  - Netherlands 3DBAG LoD2.2 tiles resolved for any bbox (`--sources 3dbag`, EPSG:7415)
  - AWS / Mapzen Terrarium DEM (`ground_elev_m` & slope-aware subsurface skirts)
  - USGS National Map Aerial Imagery (`roof_rgb` roof color sampling)
  - CityJSON / `CityJSONSequence` (TU Delft `roofer` / 3DBAG), CityGML (`quick-xml`, EPSG:2263 + WGS84), and OSM `.osm.pbf`
- **`earth3d-geom`**: Multi-tier fusion (`Tier 0..=3`, `building_part` parent suppression, NYC municipal height upgrade), airport runway exclusion clipping (`i_overlay`), DEM/aerial enrichment, local-ENU 3D roof/wall/skirt meshing (`earcutr` + `glam`), and road-ribbon, bridge and tunnel-portal meshes generated from tagged centrelines.
- **`earth3d-pack`**:
  - Hilbert-ordered `PMTiles` v3 MVT 2.1 compiler (`z10..=z15`)
  - OGC 3D Tiles 1.1 spatial quadtree compiler (`tileset.json`, `KHR_mesh_quantization` `.glb`, and `.3tz` ZIP archive with `@3dtilesIndex1@` MD5 index)
  - Structured ML ground-truth JSONL exporter
- **`earth3d-publish`**: SHA-256 verification, Kubo deterministic IPFS CIDv1 (`--cid-version=1 --raw-leaves --chunker=size-1048576`), and Cloudflare R2 SigV4 uploader.
- **`earth3d-cli`**: Unified `earth3d` CLI + local HTTP/1.1 Range (`206`) preview server + `viewer.html`.

## Quickstart (NYC & Surrounding)

```bash
# List built-in test regions (nyc-midtown, nyc-manhattan, nyc-corridor, nyc-metro, us-delaware)
cargo run --release -p earth3d-cli -- regions

# Build Midtown Manhattan end-to-end from live open data
cargo run --release -p earth3d-cli -- build-region \
  --region nyc-midtown \
  --cache-dir cache \
  --out-dir dist/nyc-midtown \
  --sources overture,nyc-opendata,dem,imagery

# Build NYC Core + Surrounding NJ Waterfront + LGA Runway Clearance
cargo run --release -p earth3d-cli -- build-region \
  --region nyc-corridor \
  --cache-dir cache \
  --out-dir dist/nyc-corridor \
  --sources overture,nyc-opendata,dem,imagery

# Build any place on Earth from a bounding box (here central Rotterdam with 3DBAG LoD2,
# roads, water, trees, bridges and tunnels; drop `3dbag` outside the Netherlands)
cargo run --release -p earth3d-cli -- build-region \
  --bbox 4.465,51.903,4.500,51.925 --slug rotterdam-centre \
  --cache-dir cache \
  --out-dir dist/rotterdam-centre \
  --sources overture,3dbag,water,trees,bridges,tunnels,roads,dem,imagery

# Inspect generated artifacts and verify SHA-256 digests
cargo run --release -p earth3d-cli -- inspect \
  --pmtiles dist/nyc-midtown/buildings.pmtiles \
  --tz dist/nyc-midtown/buildings.3tz \
  --manifest dist/nyc-midtown/manifest.json \
  --ml dist/nyc-midtown/ml_ground_truth.jsonl

# Estimate monthly object-storage cost (Cloudflare R2 list prices) for this region and larger areas
cargo run --release -p earth3d-cli -- estimate-cost --dist dist/nyc-midtown

# Preview locally in browser (http://127.0.0.1:8765/viewer.html)
cargo run --release -p earth3d-cli -- serve --dist dist/nyc-midtown --port 8765
```

## GitHub Actions CI/CD & Cloudflare R2 Secrets

Heavy regional builds (`nyc-corridor`, `nyc-metro`, `us-delaware`, or full `nyc-citygml`) run in GitHub Actions via [`.github/workflows/build-publish.yml`](.github/workflows/build-publish.yml). Set the `bbox` and `slug` inputs to build and publish any other place instead of a region preset.

Add these secrets to the `Cloudflare-r2` **environment** in GitHub (**Settings → Environments → Cloudflare-r2**):

| Secret Name | Required | Example / Description |
|---|---|---|
| `R2_ENDPOINT` | Yes (for upload) | `https://<account_id>.r2.cloudflarestorage.com` |
| `R2_BUCKET` | Yes (for upload) | `earth3d` |
| `R2_ACCESS_KEY_ID` | Yes (for upload) | Cloudflare R2 S3 API Access Key ID |
| `R2_SECRET_ACCESS_KEY` | Yes (for upload) | Cloudflare R2 S3 API Secret Access Key |
| `R2_PUBLIC_BASE_URL` | Optional | `https://tiles.example.com` (prints public `viewer.html` / `PMTiles` / `3D Tiles` links) |

Without the R2 secrets, the workflow runs in `--dry-run --verify` mode and attaches `manifest.json` + `viewer.html` as workflow artifacts.

## CI Gate

```bash
./scripts/ci.sh
```

See [`ATTRIBUTION.md`](ATTRIBUTION.md) for upstream open-data licenses and [`LICENSE`](LICENSE) for GNU AGPLv3 terms.
