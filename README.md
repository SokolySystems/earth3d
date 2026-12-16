# earth3d

Copyleft (`AGPL-3.0-or-later`), Rust-first open 3D building pipeline turning open geospatial data into dual-channel streaming assets (`PMTiles` v3 + `OGC 3D Tiles 1.1` `.glb`/`.3tz`) and structured ML / distillation ground truth.

- **Live mdBook & Interactive NYC Showcase:** https://sokolysystems.github.io/earth3d/
- **Live `maplibre-rs-experimental` WASM 3D Map:** [Built regions with generated styles](https://sokolysystems.github.io/earth3d/engine/index.html?example=../region-map.js)
- **Rust API Docs:** https://sokolysystems.github.io/earth3d/api/earth3d/

## Architecture

- **`earth3d-core` / `earth3d`**: `#![no_std]` + `alloc` intermediate representation (`BuildingRecord`, `RoofShape`, `BuildingClass`), WGS84 ECEF/ENU & EPSG:2263 projections, PBR facade style taxonomy, and schema-v2 `RegionManifest`.
- **`earth3d-ingest`**: Pure-Rust open data readers with disk-cached HTTP/Range streaming:
  - Overture Maps Foundation STAC + GeoParquet (`building` + `building_part`) with row-group bbox pruning (`ODbL-1.0`)
  - NYC Open Data Building Footprints (`5zhs-2jue` Socrata GeoJSON, `height_roof` & `ground_elevation`)
  - NYC Official 3D Building Model (`DA_WISE_GML.zip`, EPSG:2263 CityGML via `--sources ...,nyc-citygml`)
  - Overture `transportation/segment` roads, `base/water`, trees from `base/land` (mapped trees, tree rows, woods), `base/land_use` (parks, gardens, cemeteries) and `base/land_cover`, and OpenStreetMap Overpass bridge/tunnel tags (`--sources roads,water,trees,bridges,tunnels`)
  - Netherlands 3DBAG LoD2.2 tiles resolved for any bbox (`--sources 3dbag`, EPSG:7415)
  - Japan MLIT Project PLATEAU CityGML buildings (LoD2 roofs, LoD1 blocks elsewhere) resolved for any bbox through the PLATEAU data catalogue (`--sources plateau`, EPSG:6697)
  - Openly published municipal 3D Tiles city models from a registry resolved by bbox (`--sources city-model`): object layers (buildings, bridges, trees) are mirrored as glTF tiles and replace the generated features they cover (a published building without photo texture yields to the generated one); a photomesh on a compatible height datum replaces the generated scene only where visible triangles cover it. In the photoreal viewer, use `?mesh=off` to start these packs without requesting the mesh, **Photomesh** to switch it on, and **Retry mesh** to retry failed tiles.
  - In the photoreal viewer, use `?lighting=dusk` or `?lighting=night` for generated scenes. Both pause daylight photomeshes. Selecting **Day** restores your mesh preference. Mesh-only packs keep their original lighting.
  - For a `landmark` layer, `pack-landmark --night-palette '[[[5,23,43],[247,146,38]]]'` maps a linear RGB8 base color to night emission across both LODs. Use up to eight unique base colors. The viewer reads the pairs from `root.extras.earth3d_night_palette` in `tileset.json`.
  - AWS / Mapzen Terrarium DEM (`ground_elev_m` & slope-aware subsurface skirts)
  - Open imagery picked per region for the ground and `roof_rgb` roof color sampling: EOX Sentinel-2 cloudless 2016 worldwide, with USGS National Map, NYC orthophotos, PDOK Luchtfoto (Netherlands) and GSI seamless photos (Japan) on top where they exist
  - CityJSON / `CityJSONSequence` (TU Delft `roofer` / 3DBAG), CityGML (`quick-xml`, EPSG:2263 + WGS84), and OSM `.osm.pbf`
- **`earth3d-geom`**: Multi-tier fusion (`Tier 0..=3`, `building_part` parent suppression, NYC municipal height upgrade), airport runway exclusion clipping (`i_overlay`), DEM/aerial enrichment, local-ENU 3D roof/wall/skirt meshing (`earcutr` + `glam`), and road-ribbon, bridge and tunnel-portal meshes generated from tagged centrelines.
- **`earth3d-pack`**:
  - Hilbert-ordered `PMTiles` v3 MVT 2.1 compiler (`z10..=z15`)
  - OGC 3D Tiles 1.1 spatial quadtree compiler (`tileset.json`, `KHR_mesh_quantization` `.glb`, and `.3tz` ZIP archive with `@3dtilesIndex1@` MD5 index)
  - Structured ML ground-truth JSONL exporter
- **`earth3d-publish`**: SHA-256 verification, the region list, the pack catalog with generated MapLibre styles, TileJSON and JSON Schema, Kubo deterministic IPFS CIDv1 (`--cid-version=1 --raw-leaves --chunker=size-1048576`), and a pure-Rust SigV4 client for Cloudflare R2 / S3 (upload, list, prune).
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

## Publishing: region list, GitHub Actions & Cloudflare R2

Every published place is one entry of [`regions.json`](regions.json): a `slug`, either a preset `region` or a `bbox`, its `sources`, and optionally `clip_polygon`, `min_zoom` / `max_zoom` and `serve` (`full`, `streaming` or `vector`). To add a place, add an entry; nothing else names regions.

```bash
# Validate the list and print the job matrix the workflows use
earth3d regions-plan --file regions.json --format github-matrix

# Build an entry with exactly the flags it records
earth3d build-region --from regions.json --slug rotterdam-centre --cache-dir cache --out-dir dist/rotterdam-centre

# Upload it: data first, manifest.json last, objects of an earlier publish that are gone removed
earth3d publish --dist dist/rotterdam-centre --r2-endpoint "$R2_ENDPOINT" --r2-bucket "$R2_BUCKET" --r2-prefix earth3d --verify

# Recompile catalog, styles and TileJSON from the manifests found in the store and upload them
earth3d publish-catalog --r2-endpoint "$R2_ENDPOINT" --r2-bucket "$R2_BUCKET" --r2-prefix earth3d --out-dir catalog-out
```

- [`.github/workflows/region.yml`](.github/workflows/region.yml) builds, verifies, costs and publishes one region. It is reusable: another repository calls it with its own bucket (see [CI/CD & R2](book/src/ci-and-r2.md)).
- [`.github/workflows/build-publish.yml`](.github/workflows/build-publish.yml) runs it for every entry of the list (on pushes that change the pipeline or the list, or on dispatch), then recompiles the catalog.
- [`.github/workflows/pages.yml`](.github/workflows/pages.yml) deploys the book, viewers and map engine; tiles are streamed from the store.

Configuration lives in GitHub, not in the repository:

| Name | Kind | Purpose |
|---|---|---|
| `R2_ENDPOINT` | secret, `Cloudflare-r2` environment | `https://<account_id>.r2.cloudflarestorage.com` (any S3-compatible endpoint works) |
| `R2_BUCKET` | secret, `Cloudflare-r2` environment | Bucket name |
| `R2_ACCESS_KEY_ID` | secret, `Cloudflare-r2` environment | S3 API Access Key ID |
| `R2_SECRET_ACCESS_KEY` | secret, `Cloudflare-r2` environment | S3 API Secret Access Key |
| `EARTH3D_PUBLIC_BASE_URL` | repository variable | Public URL of the bucket root (custom domain or `r2.dev` address). The site reads `<base>/<prefix>/data/catalog.json` from it, and the catalog's URLs are absolute when it is set |
| `EARTH3D_PREFIX` | repository variable, optional | Key prefix the site reads; `earth3d` when unset |

Without the store secrets the workflows verify the builds and print the upload plan (`--dry-run`). Without `EARTH3D_PUBLIC_BASE_URL`, or while the published catalog is unreachable, the site build falls back to building the region list itself and hosting the tiles on GitHub Pages. The bucket's CORS policy must allow `GET` and `HEAD` with the `Range` header from every origin that embeds the data.

## CI Gate

```bash
./scripts/ci.sh
```

See [`ATTRIBUTION.md`](ATTRIBUTION.md) for upstream open-data licenses and [`LICENSE`](LICENSE) for GNU AGPLv3 terms.
