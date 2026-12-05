# NYC Whole Manhattan & Harbor 3D Showcase

## 1. Photorealistic Whole Manhattan OGC 3D Tiles 1.1 (`nyc-manhattan` + `--clip-polygon manhattan-corridor`)

Streams **`nyc-manhattan`** OGC 3D Tiles 1.1 (`tileset.json` + quantized `.glb` payloads including pinned `roads_*.glb`, `water_*.glb`, `bridges_*.glb` and `tiles/tunnels.glb`; fused buildings combine **NYC CityGML `DA12–DA14` LoD2** + **Overture Maps** + **NYC Open Data** heights, max `547.7 m` One World Trade Center). Every layer comes from open datasets through the same build command used for any other city; the viewer takes its bounds, imagery and camera presets from the region's `manifest.json`:

- **Vector Water (`overture-maps-water` -> `water_*.glb`)**: `2,731` true shorelines, piers, and Central Park reservoirs from Overture `base/water` clipped cleanly via `i_overlay` (`earcutr` triangulated) with view-space multi-octave wave normals, Fresnel sky reflections, `rawH <= 90 m` riverbed carving (preventing East River DEM spikes), and sunlit specular glints.
- **Roads, Bridges & Tunnel Portals (`roads_*.glb`, `bridges_*.glb`, `tunnels.glb`)**: Overture `transportation/segment` ribbons painted with the lane count and direction tagged on their OpenStreetMap source ways, draped on the viewer terrain and seated on bridge decks by `layer`. Bridges are assembled from OpenStreetMap and Overture tags: suspension bridges with open towers, main cables and suspenders where `bridge:structure` and mapped pylons say so (`Brooklyn`, `Manhattan`, `Williamsburg`, `George Washington`), beam viaducts on piers elsewhere. Tunnel portals with headwalls, bores and wing walls sit where tunnel-flagged road segments surface. Landmark detail is generic: no bridge or portal is hand-modelled.
- **EPS-1 LoD2 Architecture, Rooftop Superstructures & 14,000 Trees (`trees.json`)**: Procedural rooftop penthouses, coping caps, HVAC chillers, and cedar water tanks on flat mid/high-rise buildings (`>= 32 m`), `PMREMGenerator` sky IBL reflections on curtain walls, 4-quadrant procedural architectural PBR facade atlases fading cleanly via `fwidth()`, NYC 2024 6-inch Orthophotography + USGS imagery over a `3×6` Terrarium DEM terrain grid, ACES Filmic tone mapping, camera-tracking `PCFSoftShadowMap` sunlight, S3 frustum/SSE LRU streaming (`MAX_LOADED_TILES = 220`), Cache-First offline playback, and `14,000` Overture `land_cover` multi-lobe instanced trees.

Also see the [**EPS-1 Photorealism Standard**](./photorealism-standard.md), [**Global Coverage & Readiness Atlas (`L0`–`L4`)**](./coverage.md), [**Global Rollout Workflow**](./global-workflow.md), and [**`maplibre-rs-experimental` Photorealism Audit**](./maplibre-rs-audit.md).

<div class="example-map">
  <iframe
    src="./photoreal-viewer.html"
    title="Whole Manhattan Photorealistic LoD2 OGC 3D Tiles PBR Viewer"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Interactive Three.js WebGL2 PBR + S3/Cache-First OGC 3D Tiles 1.1 Whole Manhattan Viewer (generated views: Overview, Tallest Building, Densest Blocks, Street Level, longest water-crossing bridge, Waterfront) ·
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

## Verified Build Metrics (`nyc-manhattan` Whole Manhattan & `nyc-harbor`)

| Metric | `nyc-manhattan` (Whole Manhattan LoD2+Roads+Water+Trees+Bridges+Tunnels) | `nyc-harbor` (Harbor & Midtown PMTiles) |
|---|---|---|
| Bounding box / Clip | `[-74.0280, 40.6920, -73.9080, 40.8800]` (`manhattan-corridor`) | `[-74.0480, 40.6960, -73.9520, 40.7720]` |
| Raw ingested records | `180,819` Overture + `111,164` NYC Open Data + `113,319` CityGML + `52,518` road ribbons + `467` bridges + `96` tunnel portals + `2,731` Water + `14,000` Trees | `64,533` Overture + `32,422` NYC Open Data |
| Fused 3D geometries | `62,797` retained (`993` parts; footprints covered by LoD2 dropped) | `65,052` (`2,393` parents suppressed, `29,510` merges) |
| Max building height | `547.7 m` (One WTC) | `541.0 m` |
| `buildings.pmtiles` (`z10..=z15`) | `16,616,073 bytes` (`238` MVT tiles) | `18,895,949 bytes` (`155` MVT tiles) |
| OGC 3D Tiles 1.1 (`3dtiles/`) | `663` `.glb`s (`66` `roads_*.glb`, `81` `bridges_*.glb`, `8` `water_*.glb`, `tunnels.glb`; `239 MiB` exploded / `248,554,177 B` `.3tz`) | `269` `.glb`s (`161,247,338 B` `.3tz`) |
| `ml_ground_truth.jsonl` / `trees.json` | `33,560,506 bytes` (`62,797` rows) / `13,371` trees (`956 KB`) | `33,781,888 bytes` (`65,052` rows) |

## Native `maplibre-rs-experimental` Streaming

```bash
cargo run --release -p maplibre-demo -- headed \
  --style https://luofang34.github.io/earth3d/styles/nyc_photoreal.json
```
