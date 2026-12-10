# earth3d — Open 3D Building Pipeline

**`earth3d`** is a copyleft (`AGPL-3.0-or-later`), Rust-first geospatial build pipeline that fuses multi-tier open building data into dual-channel streaming outputs (**`PMTiles` v3** + **OGC 3D Tiles 1.1** `.glb`/`.3tz`) and structured **ML / distillation ground truth**.

Every region the site build produces is listed in `data/catalog.json`, and the map below offers each of them in its region switcher. It runs in **`maplibre-rs-experimental`** (pure-Rust WebGPU WASM engine, served from this site's `engine/` directory) with a style document generated from the region's manifest: open aerial imagery, Terrarium terrain, extruded buildings, and the `roads`, `water`, `bridges`, `tunnels`, `tunnel_portals` and `trees` vector layers of the region's `buildings.pmtiles`.

<div class="example-map">
  <iframe
    src="./engine/index.html?example=../region-map.js"
    title="earth3d built regions in maplibre-rs-experimental"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Built regions from <a href="./data/catalog.json"><code>data/catalog.json</code></a>, each drawn with its generated style ·
  <a href="./engine/index.html?example=../region-map.js" target="_blank" rel="noopener">Open fullscreen ↗</a> ·
  <a href="./coverage-map.html" target="_blank" rel="noopener">Coverage map ↗</a>
</p>

The embedded engine draws the vector layers and extruded buildings. Textured LoD2 meshes, modelled bridges and tunnel cuttings are drawn by the **3D Tiles viewer** linked from each region, because the engine has no 3D Tiles layer.

## Built Regions

{{#include generated/coverage.md:built}}

Candidate presets, whose open sources are known but which the site does not build, are listed in [Global Coverage](./coverage.md).

## Published Artifacts & Links

- **Coverage (built regions and candidate presets):** [Global Coverage](./coverage.md) · [Coverage map](./coverage-map.html)
- **Machine-readable catalog:** [`data/catalog.json`](./data/catalog.json) (schema: `state: built | candidate`, per-region URLs of the style, PMTiles archive, 3D tileset and manifest) · [`data/coverage_regions.geojson`](./data/coverage_regions.geojson)
- **NYC 3D Showcase:** [Whole Manhattan & Harbor](./nyc-showcase.md)
- **3D Tiles viewer (OGC 3D Tiles 1.1):** [photoreal-viewer.html](./photoreal-viewer.html)
- **Global Rollout Workflow:** [Expanding Worldwide](./global-workflow.md)
- **`maplibre-rs-experimental` Engineering Audit:** [Shadows, Textures & PBR Audit](./maplibre-rs-audit.md)
- **Rust API Documentation:** [`earth3d` Crate Docs](https://sokolysystems.github.io/earth3d/api/earth3d/index.html)
- **Credits & Open Data Attribution:** [Credits & Attribution](./credits.md)
- **Source Repository:** [`SokolySystems/earth3d`](https://github.com/SokolySystems/earth3d)

## Quickstart

```bash
# List the region presets and their source readiness
cargo run --release -p earth3d-cli -- coverage

# Build Whole Manhattan end-to-end with CityGML LoD2, roads, vector water, trees, bridges & tunnels
cargo run --release -p earth3d-cli -- build-region \
  --region nyc-manhattan \
  --clip-polygon manhattan-corridor \
  --cache-dir cache \
  --out-dir dist/nyc-manhattan \
  --sources overture,nyc-opendata,nyc-citygml,water,trees,bridges,tunnels,roads,dem,imagery
```
