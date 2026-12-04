# Global Coverage & Data Readiness Levels

`earth3d` tracks regional readiness across **5 explicit tiers (`L0`–`L4`)** so contributors and automated pipelines can expand coverage mechanically city by city around the globe. You can also query the live machine-readable catalog directly from the CLI:

```bash
earth3d coverage
earth3d coverage --format json
```

## 1. Interactive `maplibre-rs-experimental` EFB Globe & Offline Pack Store

Fly the live **WASM 3D Globe (`maplibre-rs-experimental`)**, filter by readiness tier (`L0`–`L4`), inspect SHA-256 digests and sizes from `data/catalog.json`, or download verified regional packs into browser offline storage (`earth3d-offline-v2`).

<div class="example-map">
  <iframe
    src="./coverage-map.html"
    title="earth3d Global Open-Data Readiness Globe & Offline Pack Store"
    loading="lazy">
  </iframe>
</div>
<p class="map-caption">
  Live <code>maplibre-rs-experimental</code> WASM Globe + S3/R2 <code>catalog.json</code> Offline Sync (<code>earth3d export-catalog</code> / <code>download-pack</code>) ·
  <a href="./coverage-map.html" target="_blank" rel="noopener">Open fullscreen ↗</a>
</p>

## 2. Data Readiness Level Definitions

| Level | Meaning | Building Geometry | Imagery / Elevation | Water & Bridges |
|---|---|---|---|---|
| **L4** | **Photorealistic LoD2 (Live)** | Municipal CityGML/CityJSON LoD2 roofs, setbacks, Art Deco spires fused with Overture & municipal heights + canopy trees | Regional `< 1 ft` orthophotos + Terrarium DEM + ortho-projected rooftops | Overture `base/water` vector PBR water + sculpted multi-typology 3D bridges |
| **L3** | **Open LoD2 Ready** | Open CityGML / CityJSON LoD2.2 or airborne LiDAR `roofer` ready (`--citygml` / `--cityjson`) | National/municipal ortho (`8 cm`–`20 cm`) + DEM | Overture `base/water` + infrastructure bridges |
| **L2** | **Regional High-Res** | Fused Overture `building_part`s + municipal 2.5D LiDAR heights | National imagery (`USGSImageryOnly` / NAIP) + DEM | Overture `base/water` + infrastructure bridges |
| **L1** | **Global Overture Baseline** | Global Overture GeoParquet + OSM tags everywhere on Earth | Sentinel-2 cloudless + Terrarium DEM | Overture `base/water` + infrastructure viaducts |
| **L0** | **Sparse / Height Frontier** | Incomplete footprints or missing heights; needs ML height estimation (`roofer` / stereo) | Coarse global DEM | Minimal |

## 3. Global Rollout Matrix

| Slug (`--region`) | City / Metro | Readiness | Open 3D Sources | Aerial & DEM | Status |
|---|---|---|---|---|---|
| `nyc-manhattan` | Whole Manhattan & 7 Bridges, USA | **L4** | NYC CityGML `DA12–DA14` + Overture + `5zhs-2jue` + Overture `land_cover`/`water`/`infrastructure` | NYC OTI 2024 6-in Ortho + USGS + Terrarium | Live Deployed |
| `nyc-lower` | Lower Manhattan, USA | **L4** | NYC CityGML `DA_WISE_GML` + Overture + `5zhs-2jue` | NYC OTI 2024 6-in Ortho + Terrarium | Catalog Ready |
| `nyc-harbor` | NYC Harbor & Midtown, USA | **L2** | Overture + NYC Open Data + East River Bridges | NYC OTI 2024 + USGS ImageryOnly | Live Deployed |
| `nl-amsterdam` | Amsterdam, Netherlands | **L3** | 3D BAG CityJSON LoD2.2 + Overture | PDOK Luchtfoto 8cm | CityJSON Ready |
| `jp-tokyo` | Tokyo Chiyoda & Minato, Japan | **L3** | MLIT PLATEAU CityGML LoD2 + Overture | GSI Seamless Ortho + Rainbow Bridge | CityGML Ready |
| `ch-zurich` | Zurich, Switzerland | **L3** | swisstopo swissBUILDINGS3D 3.0 + Overture | swisstopo SWISSIMAGE 10cm | CityGML Ready |
| `de-berlin` | Berlin Mitte, Germany | **L3** | Berlin Geoportal CityGML LoD2 + Overture | Berlin DOP20 TrueOrtho | CityGML Ready |
| `fi-helsinki` | Helsinki Harbor, Finland | **L3** | Helsinki 3D+ CityGML / CityJSON + Overture | MML Ortophoto + TrueOrtho | LoD2 Adapter |
| `fr-paris` | Paris Central, France | **L3** | IGN BD TOPO + LiDAR HD `roofer` + Overture | IGN BD ORTHO 20cm | Roofer Ready |
| `ca-montreal` | Montreal Downtown, Canada | **L3** | Ville de Montreal 3D CityGML + Overture | NRCan / Quebec Ortho | CityGML Ready |
| `sg-singapore` | Singapore Marina Bay | **L3** | Overture + OSM 3D parts | OneMap / SLA + Sentinel-2 | Intake Planned |
| `us-sf` | San Francisco & Golden Gate | **L2** | Overture + DataSF + Golden Gate 3D | USGS ImageryOnly / NAIP | CLI Ready |
| `us-chicago` | Chicago Loop | **L2** | Overture + Chicago Open Data | USGS ImageryOnly / NAIP | CLI Ready |
| `us-delaware` | Delaware / Philadelphia Corridor | **L2** | Overture + FirstMap DE | USGS ImageryOnly / NAIP | CLI Ready |
| `gb-london` | London & Tower Bridge | **L2** | Overture + EA LiDAR + Tower Bridge 3D | DEFRA Aerial + Sentinel-2 | CLI Ready |
| `au-sydney` | Sydney CBD & Harbour | **L2** | Overture + ELVIS NSW LiDAR | NSW SIX Maps | CLI Ready |
| `br-saopaulo` | Sao Paulo Centro | **L1** | Overture Maps Global Release | Terrarium DEM + Sentinel-2 | Global Baseline |
| `in-mumbai` | Mumbai Nariman Point | **L1** | Overture Maps Global Release | Terrarium DEM + Sentinel-2 | Global Baseline |
| `za-capetown` | Cape Town Waterfront | **L1** | Overture Maps Global Release | Cape Town Aerial / Terrarium | Global Baseline |
| `gl-nuuk` | Nuuk Harbor (Height Frontier) | **L0** | Sparse OSM footprints | ArcticDEM + Sentinel-2 | Height Inference Gap |
