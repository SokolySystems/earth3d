# NYC Lower & Midtown Manhattan + Hoboken 3D Showcase

All interactive views below stream the live **`nyc-harbor`** `buildings.pmtiles` vector archive built in CI (`65,052` fused 3D buildings and `building_part`s across Lower Manhattan, Financial District / One WTC, Brooklyn/Manhattan/Williamsburg Bridges, Hoboken, Jersey City waterfront, and Midtown Manhattan up to 59th St) from open datasets (**Overture Maps**, **NYC Open Data** `5zhs-2jue`, **USGS** National Map Aerial Imagery, and **AWS Terrarium DEM**).

## 1. Photorealistic Aerial + Procedural PBR Facade Viewer

Combines **USGS National Map Aerial Orthophotography** (`USGSImageryOnly`), **AWS Terrarium 3D terrain**, directional afternoon sun lighting, procedural architectural facade textures (`style_id` 1–6: curtain-wall glass, masonry brick, precast concrete, industrial steel, residential brownstone/siding, and Art Deco limestone), and true aerial rooftop caps sampled from `roof_rgb`. Click any building to inspect its fused attributes or jump between Harbor/Midtown/Hoboken camera presets.

<div class="example-map">
  <iframe
    src="./photoreal-viewer.html"
    title="NYC Harbor & Midtown Photorealistic PBR Facade Viewer"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Interactive MapLibre GL JS + PMTiles PBR Facade Viewer ·
  <a href="./photoreal-viewer.html" target="_blank" rel="noopener">Open fullscreen ↗</a>
</p>

## 2. `maplibre-rs-experimental` (WASM) — Lower Manhattan, Bridges & Hoboken

Rendered in pure-Rust WebGPU/WebGL2 WASM via **`maplibre-rs-experimental`** using split architectural `fill-extrusion-part: "walls"` (`facade_rgb`) and `"roof"` (`roof_rgb`) over USGS aerial orthophotography, Terrarium 3D terrain, and atmospheric sky fog.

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

Focuses on Midtown Manhattan (`472.4 m` Central Park Tower, `443.2 m` Empire State Building, `435.3 m` 111 W 57th St, Hudson Yards, Chrysler Building) with USGS aerial basemap, 3D terrain, and split wall/roof shading.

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

## 4. Height Ramp Skyline (0 m – 541 m) & Multi-Tier Fusion Provenance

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
  <span class="legend-chip"><span class="legend-swatch" style="background:#f97316"></span>Tier 0: Architectural <code>building_part</code>s (14,616)</span>
  <span class="legend-chip"><span class="legend-swatch" style="background:#38bdf8"></span>Tier 1: NYC Open Data Enriched (29,510 merges)</span>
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

## Verified `nyc-harbor` Build Metrics

| Metric | Verified Value |
|---|---|
| Bounding box | `[-74.0480, 40.6960, -73.9520, 40.7720]` |
| Raw ingested records | `64,533` Overture (`9/256` `building` + `2/256` `building_part` row groups) + `32,422` NYC Open Data |
| Fused 3D geometries | `65,052` (`2,393` multi-part parents suppressed, `29,510` municipal height merges) |
| Architectural `building_part`s | `14,616` stepped volumes |
| Max building height | `541.0 m` (One World Trade Center) |
| `buildings.pmtiles` (`z10..=z15`) | `19,761,269 bytes` (`155` Hilbert-ordered MVT tiles) |
| `buildings.3tz` (OGC 3D Tiles 1.1) | `161,241,694 bytes` (`269` `KHR_mesh_quantization` `.glb` payloads) |
| `ml_ground_truth.jsonl` | `33,766,764 bytes` (`65,052` structured OBB + class rows) |

## Native `maplibre-rs-experimental` Streaming

```bash
cargo run --release -p maplibre-demo -- headed \
  --style https://luofang34.github.io/earth3d/styles/nyc_photoreal.json
```
