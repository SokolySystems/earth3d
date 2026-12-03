# earth3d — Open 3D Building Pipeline

**`earth3d`** is a copyleft (`AGPL-3.0-or-later`), Rust-first geospatial build pipeline that fuses multi-tier open building data into dual-channel streaming outputs (**`PMTiles` v3** + **OGC 3D Tiles 1.1** `.glb`/`.3tz`) and structured **ML / distillation ground truth**.

Below is Midtown Manhattan rendered live in-browser by **`maplibre-rs-experimental`** (pure-Rust WebGPU/WebGL2 WASM engine) streaming directly from the `earth3d`-compiled `buildings.pmtiles` archive via `pmtiles://` HTTP Range requests:

<div class="example-map">
  <iframe
    src="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown.json&lat=40.7549&lon=-73.9840&zoom=14.8&pitch=58&bearing=-24"
    title="earth3d NYC Midtown in maplibre-rs-experimental"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Live <code>maplibre-rs-experimental</code> WASM render of <code>earth3d</code> NYC Midtown (17,432 fused buildings &amp; skyscraper <code>building_part</code>s, NYC Open Data heights, USGS aerial <code>roof_rgb</code>, Terrarium DEM hillshade).
  <a href="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown.json&lat=40.7549&lon=-73.9840&zoom=14.8&pitch=58&bearing=-24" target="_blank" rel="noopener">Open fullscreen ↗</a>
</p>

## Live Published Artifacts & Links

- **Live NYC Showcase (4 interactive views):** [NYC Midtown 3D Showcase](./nyc-showcase.md)
- **Live PMTiles Archive:** `pmtiles://https://luofang34.github.io/earth3d/data/nyc-midtown/buildings.pmtiles` ([download](https://luofang34.github.io/earth3d/data/nyc-midtown/buildings.pmtiles))
- **Live OGC 3D Tiles 1.1 Tileset:** [`data/nyc-midtown/3dtiles/tileset.json`](https://luofang34.github.io/earth3d/data/nyc-midtown/3dtiles/tileset.json)
- **Schema-v2 Build Manifest:** [`data/nyc-midtown/manifest.json`](https://luofang34.github.io/earth3d/data/nyc-midtown/manifest.json)
- **Rust API Documentation:** [`earth3d` Crate Docs](https://luofang34.github.io/earth3d/api/earth3d/index.html)
- **Source Repository:** [`luofang34/earth3d`](https://github.com/luofang34/earth3d)

## Quickstart

```bash
# List built-in test regions (nyc-midtown, nyc-manhattan, nyc-corridor, nyc-metro, us-delaware)
cargo run --release -p earth3d-cli -- regions

# Build Midtown Manhattan end-to-end from live open data
cargo run --release -p earth3d-cli -- build-region \
  --region nyc-midtown \
  --cache-dir cache \
  --out-dir dist/nyc-midtown \
  --sources overture,nyc-opendata,dem,imagery
```
