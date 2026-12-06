# Global Coverage & Data Readiness Levels

Coverage has two states, and `earth3d export-catalog` writes both into `data/catalog.json` (`state: built | candidate`):

- **Built** regions are the packs published to the store (or, in the site's fallback mode, built and hosted by the site build). Their facts come from each pack's `manifest.json`: footprint, building count, sources used, imagery, vector layers, lane-tag share, bridge and tunnel-portal counts, bytes served, build time and commit.
- **Candidate** presets are regions whose open sources are known (`earth3d coverage`) but which the site does not build. They carry a source readiness level and a build command, and no artifact links.

The tables on this page are written by `earth3d export-catalog --markdown` during the site build, from the published catalog, and included here.

```bash
earth3d coverage
earth3d coverage --format json
earth3d export-catalog --dist dist --out-dir site --markdown book/src/generated/coverage.md
```

## 1. Coverage Map

Built regions are drawn as filled footprint polygons with a solid pin; candidate presets as dashed outlines with a hollow ring. The globe runs in the same-origin `maplibre-rs-experimental` engine and reads `data/coverage_regions.geojson`; the side panel reads `data/catalog.json` and can cache a built pack in browser storage (`earth3d-offline-v2`) after verifying its SHA-256.

<div class="example-map">
  <iframe
    src="./coverage-map.html"
    title="earth3d coverage: built regions and candidate presets"
    loading="lazy">
  </iframe>
</div>
<p class="map-caption">
  <a href="./coverage-map.html" target="_blank" rel="noopener">Open fullscreen ↗</a> ·
  <a href="./data/catalog.json"><code>data/catalog.json</code></a> ·
  <a href="./data/coverage_regions.geojson"><code>data/coverage_regions.geojson</code></a>
</p>

## 2. Built Regions

{{#include generated/coverage.md:built}}

## 3. Candidate Presets

{{#include generated/coverage.md:candidates}}

## 4. Source Readiness Level Definitions

| Level | Meaning | Building Geometry | Imagery / Elevation | Water & Bridges |
|---|---|---|---|---|
| **L4** | **Photorealistic LoD2 (Live)** | Municipal CityGML/CityJSON LoD2 roofs, setbacks, Art Deco spires fused with Overture & municipal heights + canopy trees | Regional `< 1 ft` orthophotos + Terrarium DEM + ortho-projected rooftops | Overture `base/water` vector PBR water + sculpted multi-typology 3D bridges |
| **L3** | **Open LoD2 Ready** | Open CityGML / CityJSON LoD2.2 or airborne LiDAR `roofer` ready (`--citygml` / `--cityjson`) | National/municipal ortho (`8 cm`–`20 cm`) + DEM | Overture `base/water` + infrastructure bridges |
| **L2** | **Regional High-Res** | Fused Overture `building_part`s + municipal 2.5D LiDAR heights | National imagery (`USGSImageryOnly` / NAIP) + DEM | Overture `base/water` + infrastructure bridges |
| **L1** | **Global Overture Baseline** | Global Overture GeoParquet + OSM tags everywhere on Earth | Sentinel-2 cloudless + Terrarium DEM | Overture `base/water` + infrastructure viaducts |
| **L0** | **Sparse / Height Frontier** | Incomplete footprints or missing heights; needs ML height estimation (`roofer` / stereo) | Coarse global DEM | Minimal |
