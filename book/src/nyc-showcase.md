# NYC Midtown 3D Showcase

All four interactive views below run **`maplibre-rs-experimental`** in WebAssembly, reading the live `buildings.pmtiles` vector archive built in CI from open datasets (**Overture Maps** `building` + `building_part`, **NYC Open Data** Building Footprints `5zhs-2jue`, **USGS** National Map Aerial Imagery, and **AWS Terrarium DEM**).

## 1. Aerial Roof Color + Skyscraper Setbacks

Uses `["to-color", ["get", "roof_rgb"], "#9aa4b2"]` sampled directly from USGS aerial orthophoto tiles, combined with `height` and `min_height` stepped `building_part` extrusions over Terrarium DEM hillshade.

<div class="example-map">
  <iframe
    src="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown.json&lat=40.7527&lon=-73.9825&zoom=15.0&pitch=60&bearing=-28"
    title="NYC Midtown Aerial Roof Color"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Style: <a href="https://luofang34.github.io/earth3d/styles/nyc_midtown.json"><code>nyc_midtown.json</code></a> ·
  <a href="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown.json&lat=40.7527&lon=-73.9825&zoom=15.0&pitch=60&bearing=-28" target="_blank" rel="noopener">Open fullscreen ↗</a>
</p>

## 2. Height Ramp Skyline (0 m – 475 m)

Highlights Manhattan supertalls (`472.4 m` Central Park Tower, `443.2 m` Empire State Building, `435.3 m` 111 W 57th St, Hudson Yards, Chrysler Building) with an elevation-interpolated palette.

<div class="example-map">
  <iframe
    src="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown_height.json&lat=40.7549&lon=-73.9840&zoom=14.6&pitch=60&bearing=-32"
    title="NYC Midtown Height Ramp Skyline"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Style: <a href="https://luofang34.github.io/earth3d/styles/nyc_midtown_height.json"><code>nyc_midtown_height.json</code></a> ·
  <a href="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown_height.json&lat=40.7549&lon=-73.9840&zoom=14.6&pitch=60&bearing=-32" target="_blank" rel="noopener">Open fullscreen ↗</a>
</p>

## 3. Multi-Tier Fusion Provenance (`tier` 0–3)

Visualizes how `earth3d-geom` merges multi-source geometries without z-fighting:

<div class="legend-row">
  <span class="legend-chip"><span class="legend-swatch" style="background:#f97316"></span>Tier 0: Architectural <code>building_part</code>s (8,052)</span>
  <span class="legend-chip"><span class="legend-swatch" style="background:#38bdf8"></span>Tier 1: NYC Open Data Enriched (8,794)</span>
  <span class="legend-chip"><span class="legend-swatch" style="background:#22c55e"></span>Tier 2: LiDAR <code>roofer</code> LoD2.2</span>
  <span class="legend-chip"><span class="legend-swatch" style="background:#a78bfa"></span>Tier 3: Overture Base Fallback (586)</span>
</div>

<div class="example-map">
  <iframe
    src="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown_tiers.json&lat=40.7549&lon=-73.9840&zoom=14.8&pitch=58&bearing=-20"
    title="NYC Midtown Multi-Tier Fusion Provenance"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>
<p class="map-caption">
  Style: <a href="https://luofang34.github.io/earth3d/styles/nyc_midtown_tiers.json"><code>nyc_midtown_tiers.json</code></a> ·
  <a href="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown_tiers.json&lat=40.7549&lon=-73.9840&zoom=14.8&pitch=58&bearing=-20" target="_blank" rel="noopener">Open fullscreen ↗</a>
</p>

## 4. Globe Projection View

Renders the same `nyc_midtown.json` vector tile style on `maplibre-rs-experimental`'s 3D globe projection.

<div class="example-map">
  <iframe
    src="https://luofang34.github.io/maplibre-rs-experimental/docs/book/examples/demo/index.html?style=https%3A%2F%2Fluofang34.github.io%2Fearth3d%2Fstyles%2Fnyc_midtown.json&projection=globe&lat=40.7549&lon=-73.9840&zoom=13.5&pitch=52&bearing=-20"
    title="NYC Midtown Globe Projection"
    loading="lazy"
    allow="fullscreen">
  </iframe>
</div>

## Verified Midtown Build Metrics

| Metric | Verified Value |
|---|---|
| Raw ingested records | `17,333` Overture (`4/256` `building` + `2/256` `building_part` row groups) + `8,794` NYC Open Data |
| Fused 3D geometries | `17,432` (`1,010` multi-part parents suppressed, `7,685` municipal height merges) |
| Non-zero DEM ground elevations | `17,430 / 17,432` |
| Distinct USGS aerial `roof_rgb` colors | `5,910` |
| Max building height | `472.4 m` |
| `buildings.pmtiles` (`z10..=z15`) | `5,916,288 bytes` (`36` Hilbert-ordered MVT tiles) |
| `buildings.3tz` (OGC 3D Tiles 1.1) | `45,060,495 bytes` (`58` `KHR_mesh_quantization` `.glb`s, `1,306,503` vertices) |
| `ml_ground_truth.jsonl` | `9,057,144 bytes` (`17,432` structured OBB + class rows) |

## Native `maplibre-rs-experimental` Streaming

You can also inspect the live GitHub Pages PMTiles archive directly in native desktop `maplibre-demo`:

```bash
cargo run --release -p maplibre-demo -- headed \
  --style https://luofang34.github.io/earth3d/styles/nyc_midtown.json
```
