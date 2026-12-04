# NYC Lower & Midtown Manhattan + Hoboken 3D Showcase

## 1. Photorealistic OGC 3D Tiles 1.1 LoD2 + WebGL2 PBR (`nyc-lower`)

Streams **`nyc-lower`** OGC 3D Tiles 1.1 (`tileset.json` + `52` `KHR_mesh_quantization` `.glb` payloads, `12,790` fused buildings combining **NYC CityGML `DA_WISE_GML` LoD2** roofs/setbacks/spires + **Overture Maps** + **NYC Open Data** heights, max `547.7 m` One World Trade Center):

- **Real NYC 2024 6-inch Aerial Orthophotography**: Projected dynamically onto 3D LoD2 roofs and draped across AWS Terrarium DEM terrain.
- **Anti-Aliased Metric PBR Facades**: Custom GLSL shader (`fwidth()` anti-aliased) renders curtain-wall glass reflections, Art Deco limestone setbacks, brownstone brick masonry, lobby arcades, street-canyon ambient occlusion, and Day / Golden Hour / Dusk-Night window emissives.
- **Real-Time Shadows & Foliage**: `2048×2048` `PCFSoftShadowMap` directional sunlight, ACES Filmic tone mapping, and orthophoto-aligned instanced 3D park canopies across Battery Park, Bowling Green, WTC Plaza, and City Hall Park.

<div class="example-map">
  <iframe
    src="./photoreal-viewer.html"
    title="Lower Manhattan Photorealistic LoD2 OGC 3D Tiles PBR Viewer"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Interactive Three.js WebGL2 PBR + OGC 3D Tiles 1.1 LoD2 Viewer ·
  <a href="./photoreal-viewer.html" target="_blank" rel="noopener">Open fullscreen ↗</a>
</p>

## 2. `maplibre-rs-experimental` (WASM) — Lower Manhattan, Bridges & Hoboken (`nyc-harbor`)

Rendered in pure-Rust WebGPU/WebGL2 WASM via **`maplibre-rs-experimental`** streaming `65,052` buildings from `buildings.pmtiles` with layered **NYC 2024 6-inch Orthophoto** + **USGS Aerial Imagery**, Terrarium 3D terrain, atmospheric sky fog, and split wall/roof shading.

<div class="example-map">
  <iframe
    src="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_photoreal.json&lat=40.7225&lon=-74.0020&zoom=14.3&pitch=60&bearing=-26"
    title="NYC Harbor & Lower Manhattan in maplibre-rs-experimental"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Style: <a href="https://luofang34.github.io/earth3d/styles/nyc_photoreal.json"><code>nyc_photoreal.json</code></a> ·
  <a href="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_photoreal.json&lat=40.7225&lon=-74.0020&zoom=14.3&pitch=60&bearing=-26" target="_blank" rel="noopener">Open fullscreen ↗</a>
</p>

## 3. `maplibre-rs-experimental` — Midtown Supertall Skyline

Focuses on Midtown Manhattan (`472.4 m` Central Park Tower, `443.2 m` Empire State Building, `435.3 m` 111 W 57th St, Hudson Yards, Chrysler Building) with NYC 2024 orthophoto, USGS aerial imagery, 3D terrain, and split wall/roof shading.

<div class="example-map">
  <iframe
    src="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown.json&lat=40.7527&lon=-73.9825&zoom=15.0&pitch=60&bearing=-28"
    title="NYC Midtown Photorealistic Aerial + 3D Buildings"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Style: <a href="https://luofang34.github.io/earth3d/styles/nyc_midtown.json"><code>nyc_midtown.json</code></a> ·
  <a href="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown.json&lat=40.7527&lon=-73.9825&zoom=15.0&pitch=60&bearing=-28" target="_blank" rel="noopener">Open fullscreen ↗</a>
</p>

## 4. Height Ramp Skyline (0 m – 548 m) & Multi-Tier Fusion Provenance

<div class="example-map">
  <iframe
    src="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown_height.json&lat=40.7130&lon=-74.0090&zoom=14.8&pitch=60&bearing=24"
    title="Lower Manhattan & One WTC Height Ramp Skyline"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Style: <a href="https://luofang34.github.io/earth3d/styles/nyc_midtown_height.json"><code>nyc_midtown_height.json</code></a> ·
  <a href="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown_height.json&lat=40.7130&lon=-74.0090&zoom=14.8&pitch=60&bearing=24" target="_blank" rel="noopener">Open fullscreen ↗</a>
</p>

Visualizes how `earth3d-geom` merges multi-source geometries without z-fighting (`tier` 0–3):

<div class="legend-row">
  <span class="legend-chip"><span class="legend-swatch" style="background:#f97316"></span>Tier 0: Architectural <code>building_part</code>s</span>
  <span class="legend-chip"><span class="legend-swatch" style="background:#38bdf8"></span>Tier 1: NYC Open Data &amp; CityGML LoD2</span>
  <span class="legend-chip"><span class="legend-swatch" style="background:#22c55e"></span>Tier 2: LiDAR <code>roofer</code> LoD2.2</span>
  <span class="legend-chip"><span class="legend-swatch" style="background:#a78bfa"></span>Tier 3: Overture Base Fallback</span>
</div>

<div class="example-map">
  <iframe
    src="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown_tiers.json&lat=40.7549&lon=-73.9840&zoom=14.8&pitch=58&bearing=-20"
    title="NYC Multi-Tier Fusion Provenance"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Style: <a href="https://luofang34.github.io/earth3d/styles/nyc_midtown_tiers.json"><code>nyc_midtown_tiers.json</code></a> ·
  <a href="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown_tiers.json&lat=40.7549&lon=-73.9840&zoom=14.8&pitch=58&bearing=-20" target="_blank" rel="noopener">Open fullscreen ↗</a>
</p>

## 5. Globe Projection View

<div class="example-map">
  <iframe
    src="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_photoreal.json&projection=globe&lat=40.7225&lon=-74.0020&zoom=13.8&pitch=56&bearing=-20"
    title="NYC Harbor Globe Projection"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>

## Verified Build Metrics (`nyc-lower` LoD2 & `nyc-harbor`)

| Metric | `nyc-lower` (LoD2 OGC 3D Tiles) | `nyc-harbor` (Harbor & Midtown PMTiles) |
|---|---|---|
| Bounding box | `[-74.0220, 40.6980, -73.9880, 40.7300]` | `[-74.0480, 40.6960, -73.9520, 40.7720]` |
| Raw ingested records | `9,720` Overture + `6,043` NYC Open Data + `6,226` NYC CityGML LoD2 | `64,533` Overture + `32,422` NYC Open Data |
| Fused 3D geometries | `12,790` (`569` parents suppressed, `5,664` municipal merges) | `65,052` (`2,393` parents suppressed, `29,510` merges) |
| Max building height | `547.7 m` | `541.0 m` |
| `buildings.pmtiles` (`z10..=z15`) | `4,017,554 bytes` (`40` MVT tiles) | `18,895,949 bytes` (`155` MVT tiles) |
| OGC 3D Tiles 1.1 (`3dtiles/`) | `52` `.glb`s (`54 MB` exploded / `56,548,743 B` `.3tz`) | `269` `.glb`s (`161,247,338 B` `.3tz`) |
| `ml_ground_truth.jsonl` | `6,689,972 bytes` (`12,790` rows) | `33,781,888 bytes` (`65,052` rows) |

## Native `maplibre-rs-experimental` Streaming

```bash
cargo run --release -p maplibre-demo -- headed \
  --style https://luofang34.github.io/earth3d/styles/nyc_photoreal.json
```
