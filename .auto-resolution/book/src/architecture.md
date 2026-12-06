# Architecture & Crate Design

`earth3d` uses a Rust-first workspace (`edition = "2024"`, `#![forbid(unsafe_code)]`, zero `unwrap`/`expect`/`panic`) split between a tiny `#![no_std]` runtime contract and an offline ETL/packaging pipeline.

## Four-Tier Open Data Pyramid

| Tier | Fidelity | Upstream Sources | Role |
|---|---|---|---|
| **Tier 0** | Architectural `building_part`s & Landmarks | Overture `building_part`, OSM `building:part`, FlightGear GPL, 3DMR | Stepped skyscraper setbacks, spires, and airport terminals |
| **Tier 1** | Authoritative Municipal LoD2 / Photogrammetry | NYC Open Data Footprints (`5zhs-2jue`), NYC 3D CityGML (`DA_WISE_GML.zip`), PLATEAU, 3DBAG | Verified roof heights, ground elevations, and municipal LoD2 geometry |
| **Tier 2** | Self-Reconstructed LiDAR LoD2.2 | TU Delft `roofer` (`CityJSONSequence`) + open LiDAR | True sloped/gabled roofs & dormers without photogrammetry melting |
| **Tier 3** | Global Vector Base | Overture Maps `building` (`ODbL-1.0`), OSM `.osm.pbf` | Planetary-scale footprint and height fallback |

## Dual-Channel Output

1. **Channel 1 — Global/Regional Vector `PMTiles` v3 (`buildings.pmtiles`)**:
   - MVT 2.1 protobuf tiles (`z10..=z15`) clipped with `i_overlay` (`[-64, 4160]` buffer) and ordered by Hilbert `TileId`.
   - Consumed directly by `maplibre-rs-experimental` (`pmtiles://`) over HTTP Range requests (`206 Partial Content`).
2. **Channel 2 — OGC 3D Tiles 1.1 (`tileset.json` + `.glb` + `.3tz`)**:
   - Spatial quadtree partitioning into local Y-up ENU meters with exact WGS84 `region` bounding volumes and column-major ENU-to-ECEF `transform` matrices.
   - Pure-Rust `KHR_mesh_quantization` `.glb` payloads (`i16` positions, `i8` normalized normals, `u8` normalized `COLOR_0`, metric `TEXCOORD_0`, `_FEATURE_ID_0`) plus `.3tz` single-file ZIP archives with sorted `@3dtilesIndex1@` MD5 index tables.
3. **ML / Distillation Ground Truth (`ml_ground_truth.jsonl`)**:
   - Structured per-building semantic class, roof shape, roof RGB, heights, facade style ID, and oriented bounding box (`obb_center_lonlat`, `obb_width_m`, `obb_length_m`, `obb_yaw_deg`).

## Workspace Crates

- **`earth3d-core` / `earth3d`** (`#![no_std]` + `alloc`): IR types (`BuildingRecord`), WGS84 ECEF/ENU & EPSG:2263 projections (`libm`), PBR facade taxonomy, and schema-v2 `RegionManifest`. Cross-compiles cleanly to `thumbv7em-none-eabihf` and `wasm32-unknown-unknown`.
- **`earth3d-ingest`**: Pure-Rust readers for Overture STAC + GeoParquet (`HttpRangeReader`), NYC Open Data Socrata GeoJSON, NYC CityGML ZIP, CityJSON/`CityJSONSequence`, OSM `.osm.pbf`, AWS Terrarium DEM, and USGS Aerial Imagery.
- **`earth3d-geom`**: Tiered deduplication, `i_overlay` airport runway clearance (JFK/LGA/EWR/TEB), DEM/imagery enrichment, procedural 3D roofs/walls/skirts, and `roofer` CLI orchestration.
- **`earth3d-pack`**: MVT 2.1 + `PMTiles` v3, quantized `.glb` + `.3tz` quadtree builder, and ML JSONL exporter.
- **`earth3d-publish`**: SHA-256 verification, deterministic Kubo IPFS CIDv1/pinning, and Cloudflare R2 SigV4 uploader.
- **`earth3d-cli`**: Unified `earth3d` CLI + local HTTP/1.1 Range (`206`) preview server.
