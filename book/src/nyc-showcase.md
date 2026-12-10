# NYC Whole Manhattan & Harbor 3D Showcase

## 1. Photorealistic Whole Manhattan OGC 3D Tiles 1.1 (`nyc-manhattan` + `--clip-polygon manhattan-corridor`)

Streams **`nyc-manhattan`** OGC 3D Tiles 1.1 (`tileset.json` + quantized `.glb` payloads including pinned `roads_*.glb`, `water_*.glb`, `bridges_*.glb` and `tiles/tunnels.glb`; fused buildings combine **NYC CityGML `DA12–DA14` LoD2** + **Overture Maps** + **NYC Open Data** heights). Every layer comes from open datasets through the same build command used for any other city; the viewer takes its bounds, imagery and camera presets from the region's `manifest.json`:

- **Vector Water (`overture-maps-water` -> `water_*.glb`)**: True shorelines, piers, and Central Park reservoirs from Overture `base/water` clipped cleanly via `i_overlay` (`earcutr` triangulated) with view-space multi-octave wave normals, Fresnel sky reflections, `rawH <= 90 m` riverbed carving (preventing East River DEM spikes), and sunlit specular glints.
- **Roads, Bridges & Tunnel Portals (`roads_*.glb`, `bridges_*.glb`, `tunnels.glb`)**: Overture `transportation/segment` ribbons painted with the lane count and direction tagged on their OpenStreetMap source ways, draped on the viewer terrain and seated on bridge decks by `layer`. Bridges are assembled from OpenStreetMap and Overture tags: suspension bridges with open towers, main cables and suspenders where `bridge:structure` and mapped pylons say so (`Brooklyn`, `Manhattan`, `Williamsburg`, `George Washington`), beam viaducts on piers elsewhere. Tunnel portals with headwalls, bores and wing walls sit where tunnel-flagged road segments surface. Landmark detail is generic: no bridge or portal is hand-modelled.
- **EPS-1 LoD2 Architecture, Rooftop Superstructures & Trees (`trees.json`)**: Procedural rooftop penthouses, coping caps, HVAC chillers, and cedar water tanks on flat mid/high-rise buildings (`>= 32 m`), `PMREMGenerator` sky IBL reflections on curtain walls, 4-quadrant procedural architectural PBR facade atlases fading cleanly via `fwidth()`, NYC 2024 6-inch Orthophotography + USGS imagery over a `3×6` Terrarium DEM terrain grid, ACES Filmic tone mapping, camera-tracking `PCFSoftShadowMap` sunlight, S3 frustum/SSE LRU streaming (`MAX_LOADED_TILES = 220`), Cache-First offline playback, and multi-lobe instanced trees from Overture `land`, `land_use` and `land_cover`.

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

## 2. `maplibre-rs-experimental` (WASM) — Vector Layers & Extruded Buildings

The same region in the embedded engine, drawn with the style `earth3d export-catalog` generates from its manifest (`styles/nyc-manhattan.json`): orthophoto, Terrarium terrain, extruded buildings in their facade colours, roads at their true width coloured by tagged lane count, water, bridges, tunnels and trees. The panel's region selector lists every built region, and its building-colour selector switches between facade colour, a height ramp, and the fusion tier of each building.

<div class="example-map">
  <iframe
    src="./engine/index.html?example=../region-map.js&region=nyc-manhattan"
    title="nyc-manhattan vector layers in maplibre-rs-experimental"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  <a href="./engine/index.html?example=../region-map.js&region=nyc-manhattan" target="_blank" rel="noopener">Open fullscreen ↗</a> ·
  <a href="./engine/index.html?example=../region-map.js&region=nyc-manhattan&theme=height" target="_blank" rel="noopener">Height ramp ↗</a> ·
  <a href="./engine/index.html?example=../region-map.js&region=nyc-manhattan&theme=tier" target="_blank" rel="noopener">Fusion tier ↗</a> ·
  <a href="./engine/index.html?example=../region-map.js&region=nyc-manhattan&projection=globe" target="_blank" rel="noopener">Globe projection ↗</a>
</p>

The fusion-tier colouring shows how `earth3d-geom` merges multi-source geometries without z-fighting (`tier` 0–3):

<div class="legend-row">
  <span class="legend-chip"><span class="legend-swatch" style="background:#f97316"></span>Tier 0: Architectural <code>building_part</code>s</span>
  <span class="legend-chip"><span class="legend-swatch" style="background:#38bdf8"></span>Tier 1: Municipal open data &amp; CityGML LoD2</span>
  <span class="legend-chip"><span class="legend-swatch" style="background:#22c55e"></span>Tier 2: LiDAR <code>roofer</code> LoD2.2</span>
  <span class="legend-chip"><span class="legend-swatch" style="background:#a78bfa"></span>Tier 3: Overture Base Fallback</span>
</div>

## Build Facts

Counts, sources and sizes of every built region, generated from the pack manifests:

{{#include generated/coverage.md:built}}

## Native `maplibre-rs-experimental` Streaming

```bash
# The style URL of every built region is listed in the catalog.
STYLE=$(curl -s https://sokolysystems.github.io/earth3d/data/catalog.json \
  | jq -r '.entries[] | select(.id == "nyc-manhattan").urls.style')
cargo run --release -p maplibre-demo -- headed --style "$STYLE"
```
