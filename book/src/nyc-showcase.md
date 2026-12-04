# NYC Lower & Midtown Manhattan + Hoboken 3D Showcase

## 1. Photorealistic OGC 3D Tiles 1.1 LoD2 + 3D Bridges + WebGL2 PBR (`nyc-lower` + `nyc-context`)

Streams **`nyc-lower`** OGC 3D Tiles 1.1 (`tileset.json` + `29` `KHR_mesh_quantization` `.glb` payloads including `tiles/bridges.glb`, `6,714` deduplicated fused buildings combining **NYC CityGML `DA_WISE_GML` LoD2** roofs/setbacks/spires + **Overture Maps** + **NYC Open Data** heights, max `547.7 m` One World Trade Center) plus **`nyc-context`** (`93` outer-ring `.glb` payloads, `24,906` towers `>= 16 m` extending across Midtown, Brooklyn, and Jersey City):

- **3D Bridges (`bridges.glb`)**: Sculpted twin-leg Gothic stone Brooklyn Bridge & painted-steel Manhattan Bridge roadway girders, dashed asphalt decks, parabolic catenary main cables, vertical suspenders, and diagonal stays, while suppressing overlapping boxy bridge-tower footprints.
- **Real NYC 2024 6-inch Aerial Orthophotography & Rippled Harbor Water**: Projected dynamically onto LoD2 roofs and Terrarium DEM terrain, with DEM+spectral coastal water masking driving animated olive-teal river ripples, Fresnel sky reflection, and seamless horizon feathering.
- **Anti-Aliased Metric PBR Facades & Forest Canopies**: `fwidth()`-antialiased curtain-wall glass (with Fresnel sky sheen on supertalls), Art Deco limestone ledges, brownstone masonry, ACES Filmic tone mapping, real-time `PCFSoftShadowMap` directional sunlight, and unobstructed Battery Park multi-lobe trees.

Also see the [**Global Coverage & Readiness Atlas (`L0`–`L4`)**](./coverage.md), [**Global Rollout Workflow**](./global-workflow.md), and [**`maplibre-rs-experimental` Photorealism Audit**](./maplibre-rs-audit.md).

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

## Verified Build Metrics (`nyc-lower` LoD2+Bridges, `nyc-context`, `nyc-harbor`)

| Metric | `nyc-lower` (LoD2 + 3D Bridges) | `nyc-context` (Midtown/Harbor `>=16m`) | `nyc-harbor` (Harbor & Midtown PMTiles) |
|---|---|---|---|
| Bounding box | `[-74.0220, 40.6980, -73.9880, 40.7300]` | `[-74.0480, 40.6960, -73.9520, 40.7720]` (excl. core) | `[-74.0480, 40.6960, -73.9520, 40.7720]` |
| Raw ingested records | `9,720` Overture + `6,043` NYC Open Data + `6,226` CityGML + `2` Bridges | `64,533` Overture + `32,422` NYC Open Data | `64,533` Overture + `32,422` NYC Open Data |
| Fused 3D geometries | `6,714` (`569` parents suppressed, `11,759` merges, `2` bridge towers cleared) | `24,906` retained (`>= 16 m` outer ring) | `65,052` (`2,393` parents suppressed, `29,510` merges) |
| Max building height | `547.7 m` | `472.4 m` | `541.0 m` |
| `buildings.pmtiles` (`z10..=z15`) | `1,947,849 bytes` (`40` MVT tiles) | `—` (`139` tiles) | `18,895,949 bytes` (`155` MVT tiles) |
| OGC 3D Tiles 1.1 (`3dtiles/`) | `29` `.glb`s incl. `bridges.glb` (`37 MB` exploded / `38,593,493 B` `.3tz`) | `93` `.glb`s (`70 MB` exploded / `73,038,285 B` `.3tz`) | `269` `.glb`s (`161,247,338 B` `.3tz`) |
| `ml_ground_truth.jsonl` | `3,583,320 bytes` (`6,714` rows) | `12,950,991 bytes` (`24,906` rows) | `33,781,888 bytes` (`65,052` rows) |

## Native `maplibre-rs-experimental` Streaming

```bash
cargo run --release -p maplibre-demo -- headed \
  --style https://luofang34.github.io/earth3d/styles/nyc_photoreal.json
```
