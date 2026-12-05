# earth3d — Open 3D Building Pipeline

**`earth3d`** is a copyleft (`AGPL-3.0-or-later`), Rust-first geospatial build pipeline that fuses multi-tier open building data into dual-channel streaming outputs (**`PMTiles` v3** + **OGC 3D Tiles 1.1** `.glb`/`.3tz`) and structured **ML / distillation ground truth**.

Below is **Lower Manhattan, Midtown, Hoboken, Jersey City, and the East River Bridges (`nyc-harbor`)** rendered live in-browser over USGS aerial orthophotography and AWS Terrarium 3D terrain by **`maplibre-rs-experimental`** (pure-Rust WebGPU/WebGL2 WASM engine), streaming `65,052` fused 3D buildings (`14,616` `building_part`s, up to `541.0 m` One World Trade Center) directly from `buildings.pmtiles` via `pmtiles://` HTTP Range requests:

<div class="example-map">
  <iframe
    src="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_photoreal.json&lat=40.7225&lon=-74.0020&zoom=14.3&pitch=60&bearing=-26"
    title="earth3d NYC Harbor & Midtown in maplibre-rs-experimental"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Live <code>maplibre-rs-experimental</code> WASM render of <code>nyc-harbor</code> (USGS aerial imagery + Terrarium 3D terrain + architectural facade/roof colors). ·
  <a href="./photoreal-viewer.html" target="_blank" rel="noopener">Open PBR Textured Facade Viewer ↗</a> ·
  <a href="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_photoreal.json&lat=40.7225&lon=-74.0020&zoom=14.3&pitch=60&bearing=-26" target="_blank" rel="noopener">Open <code>maplibre-rs</code> fullscreen ↗</a>
</p>

## Live Published Artifacts & Links

- **Live NYC 3D Showcase (Whole Manhattan LoD2 PBR + 7 Bridges + `maplibre-rs` Views):** [Whole Manhattan & Harbor 3D Showcase](./nyc-showcase.md)
- **Global Coverage & Readiness Atlas (`L0`–`L4`):** [Global Coverage Map](./coverage.md) · [Interactive Atlas](./coverage-map.html)
- **Mechanic Global Rollout Workflow:** [Expanding Worldwide](./global-workflow.md)
- **`maplibre-rs-experimental` Engineering Audit:** [Shadows, Textures & PBR Audit](./maplibre-rs-audit.md)
- **Interactive Whole Manhattan LoD2 PBR Viewer (OGC 3D Tiles 1.1):** [photoreal-viewer.html](./photoreal-viewer.html)
- **Live Whole Manhattan LoD2 Tileset:** [`data/nyc-manhattan/3dtiles/tileset.json`](https://luofang34.github.io/earth3d/data/nyc-manhattan/3dtiles/tileset.json)
- **Live Harbor PMTiles Archive:** `pmtiles://https://luofang34.github.io/earth3d/data/nyc-harbor/buildings.pmtiles` ([download](https://luofang34.github.io/earth3d/data/nyc-harbor/buildings.pmtiles))
- **Schema-v2 Build Manifests:** [`nyc-manhattan`](https://luofang34.github.io/earth3d/data/nyc-manhattan/manifest.json) · [`nyc-harbor`](https://luofang34.github.io/earth3d/data/nyc-harbor/manifest.json)
- **Rust API Documentation:** [`earth3d` Crate Docs](https://luofang34.github.io/earth3d/api/earth3d/index.html)
- **Credits & Open Data Attribution:** [Credits & Attribution](./credits.md)
- **Source Repository:** [`luofang34/earth3d`](https://github.com/luofang34/earth3d)

## Quickstart

```bash
# List built-in test regions & global L0-L4 coverage catalog
cargo run --release -p earth3d-cli -- coverage

# Build Whole Manhattan end-to-end with CityGML LoD2, roads, vector water, trees, bridges & tunnels
cargo run --release -p earth3d-cli -- build-region \
  --region nyc-manhattan \
  --clip-polygon manhattan-corridor \
  --cache-dir cache \
  --out-dir dist/nyc-manhattan \
  --sources overture,nyc-opendata,nyc-citygml,water,trees,bridges,tunnels,roads,dem,imagery
```
