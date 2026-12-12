# Credits & Attribution

`earth3d` is built completely from open geospatial datasets, open standards, and free/copyleft open-source software. Every derived artifact (`buildings.pmtiles`, `.3tz`, OGC 3D Tiles `.glb`, ML ground-truth datasets, and live interactive maps) preserves upstream attributions.

## 1. Open Geospatial Data Providers

| Source | License | Role in `earth3d` | Attribution |
|---|---|---|---|
| **[Overture Maps Foundation](https://overturemaps.org/)** (`buildings`, `base/water`, `base/land`, `base/land_use`, `base/land_cover`, `base/infrastructure`) | `ODbL-1.0` | Global `building` & `building_part` massing, vector harbor/inland water polygons, mapped trees and tree rows, wood/park/forest-cover canopy scatter (land cover derived from ESA WorldCover), & global infrastructure viaducts | `© Overture Maps Foundation, © OpenStreetMap contributors, Microsoft Building Footprints, Google Open Buildings, Esri` |
| **[OpenStreetMap](https://www.openstreetmap.org/)** | `ODbL-1.0` | Direct `.osm.pbf` `building` / `building:part` tags, landmark height/material overrides, multi-typology Manhattan bridge geometry & exact pylon/anchorage positions, and 3D tunnel portals (`Carey`, `Holland`, `Lincoln`, `Queens-Midtown`, `Battery Park Underpass`) | `© OpenStreetMap contributors` |
| **[NYC Office of Technology and Innovation (OTI)](https://opendata.cityofnewyork.us/)** | NYC Open Data Terms of Use | Photogrammetric roof heights (`height_roof`), NAVD88 ground elevations (`5zhs-2jue`), CityGML LoD2 geometry (`DA_WISE_GML.zip`), & 2024 6-inch aerial orthophotography (`maps.nyc.gov`) | `City of New York, Office of Technology and Innovation (NYC Open Data)` |
| **[USGS The National Map](https://apps.nationalmap.gov/)** | Public Domain (`CC0`) | High-resolution aerial orthophoto imagery (`USGSImageryOnly`) for basemap & `roof_rgb` color sampling | `U.S. Geological Survey (USGS), The National Map` |
| **[Mapzen / AWS Open Data Elevation Tiles](https://registry.opendata.aws/terrain-tiles/)** | Open Terrain Compilation (SRTM, USGS NED, global open DEMs) | Terrarium DEM tiles (`256×256` RGB) for `ground_elev_m`, slope-aware subsurface skirts, and 3D terrain mesh | `Mapzen / Registry of Open Data on AWS (Terrarium DEM)` |
| **[PDOK / Beeldmateriaal Nederland](https://www.pdok.nl/)** | `CC BY 4.0` | Dutch aerial orthophotos (`Actueel_orthoHR`) for the viewer basemap and `roof_rgb` sampling in the Netherlands | `Beeldmateriaal.nl / PDOK` |
| **[EOX Sentinel-2 cloudless 2016](https://cloudless.eox.at/)** | `CC BY 4.0` | 10 m global satellite mosaic (`s2cloudless_3857`): base imagery everywhere, and the only imagery and `roof_rgb` source where no national service is registered | `EOxCloudless https://cloudless.eox.at by EOX IT Services GmbH (Contains modified Copernicus Sentinel data 2016)` |
| **[Geospatial Information Authority of Japan (GSI)](https://maps.gsi.go.jp/development/ichiran.html)** | GSI Content Terms of Use (`PDL 1.0`, `CC BY 4.0` compatible) | Seamless aerial photo tiles (`seamlessphoto`, zoom 14–18) for the viewer basemap and `roof_rgb` sampling in Japan | `地理院タイル (国土地理院)` with a link to the GSI tile list |
| **[Overpass API](https://overpass-api.de/)** | Data `ODbL-1.0` | Queries OpenStreetMap bridge and tunnel ways that drive 3D bridge and tunnel geometry | `© OpenStreetMap contributors` |

### Supported Tier 0–2 Open Sources

- **[TU Delft / 3DGI `roofer`](https://github.com/3DBAG/roofer)**: Open-source automated LoD2.2 roof reconstruction from airborne LiDAR point clouds and footprints (`CityJSONSequence`).
- **[Netherlands 3DBAG](https://3dbag.nl/)** (`CC BY 4.0`): Detailed LoD2.2 roof geometry across the Netherlands (`© 3DBAG by tudelft3d and 3DGI`).
- **[Japan MLIT Project PLATEAU](https://www.mlit.go.jp/plateau/)** (`PDL 1.0`, `CC BY 4.0` compatible): Authoritative CityGML / 3D city models across Japan (`国土交通省 Project PLATEAU`).
- **[Rotterdam 3D](https://www.rotterdam.nl/rotterdam-in-3d)** (freely available to everyone per the municipality; buildings registered as public domain): The municipal 3D city model of Rotterdam: textured buildings, bridges and the tree inventory (`Rotterdam 3D, Gemeente Rotterdam`).
- **[Photomaillage 3D 2023](https://www.data.gouv.fr/datasets/6752312729bbdda4ba8f637f)** (Licence Ouverte 2.0): Textured mesh of the Lyon metropolitan area (`Photomaillage 3D 2023, Métropole de Lyon`).
- **[Helsinki 3D mesh 2024](https://www.hel.fi/en/decision-making/information-on-helsinki/maps-and-geospatial-data/helsinki-3d)** (`CC BY 4.0`): Textured mesh of the city of Helsinki (`City of Helsinki, 3D mesh 2024`).
- **[3D-Mesh Hamburg 2022](https://metaver.de/trefferanzeige?docuuid=F9B0D43A-4E69-4005-81C8-A3BC621AEC18)** (`dl-de/by-2-0`): Reduced-resolution textured mesh of the city of Hamburg (`Freie und Hansestadt Hamburg, zuständige Behörde`).
- **[Photomaillage 3D 2022](https://data.strasbourg.eu/explore/dataset/pm3d_2022/information/)** (`Licence Ouverte v2.0`): Textured mesh of the Strasbourg metropolitan area (`Ville et Eurométropole de Strasbourg - Données produites avec le soutien du FEDER et de DataGrandEst`). Produced by the [Ville et Eurométropole de Strasbourg](https://www.strasbourg.eu/) with the support of the European Union's [European Regional Development Fund (FEDER)](https://ec.europa.eu/regional_policy/funding/erdf_en) and [DataGrandEst](https://www.datagrandest.fr/).
- **[3D-Meshes Brandenburg](https://geobroker.geobasis-bb.de/gbss.php?MODE=GetProductInformation&PRODUCTID=44533546-9fa8-4425-950c-abb52ed1c30a)** (`dl-de/by-2-0`): Textured mesh of Potsdam from the state survey's nadir flights (`GeoBasis-DE/LGB`).
- **[Photomaillage 3D - Auvergne-Rhône-Alpes - 2021](https://ids.craig.fr/geocat/srv/api/records/60eabec9-6780-4dae-acb7-a211f195188b)** (`Licence Ouverte v2.0`): Textured meshes of Saint-Étienne, Vichy, Clermont-Ferrand and ten further towns of the region (Aurillac, Bourgoin-Jallieu, Gex, Issoire, Montluçon, Moulins, Riom, Valence, Vienne, Voiron) (`CRAIG - FEDER Auvergne-Rhône-Alpes - 2021`). Produced by [CRAIG](https://www.craig.fr/), the regional geographic information centre of Auvergne-Rhône-Alpes, with the support of the European Union's [European Regional Development Fund (FEDER)](https://ec.europa.eu/regional_policy/funding/erdf_en).
- **[3D Visualisation Map](https://data.gov.hk/en-data/dataset/hk-landsd-openmap-3d-visualisation-map-tile-based-models)** ([DATA.GOV.HK terms](https://data.gov.hk/en/terms-and-conditions)): Territory-wide textured mesh of Hong Kong (`Lands Department, The Government of the Hong Kong SAR, via DATA.GOV.HK`); the Government owns the intellectual property rights in the data.
- **[City of Melbourne 3D Textured Mesh (Photomesh) 2020](https://data.melbourne.vic.gov.au/explore/dataset/city-of-melbourne-3d-textured-mesh-photomesh-2020/information/)** (`CC BY 4.0`): Textured mesh of Melbourne's central business district, captured in May 2020 at 2 cm (`City of Melbourne`); converted from the city's scene layer to glTF tiles.
- **[Rīgas realitātes modelis 2022](https://georiga.eu/atvertie-dati/lidar-punktu-makonis/)** (`CC BY 4.0`): Textured mesh of Riga's historic centre, captured in August and September 2022 at 2 cm (`Rīgas valstspilsētas pašvaldība`); converted from the municipality's scene layer to glTF tiles.
- **[3DTilesRendererJS](https://github.com/NASA-AMMOS/3DTilesRendererJS)** (`Apache-2.0`): Level-of-detail traversal of published city-model tilesets in the photoreal viewer.
- **[FlightGear Scenery Models](https://scenery.flightgear.org/)** (`GPL-2.0-or-later`): Community 3D landmarks and aviation corridor models (`© FlightGear contributors`).

## 2. 3D Rendering Engines & Open Standards

- **[`maplibre-rs-experimental`](https://github.com/luofang34/maplibre-rs-experimental)**: Pure-Rust WebGPU WASM vector/raster/terrain rendering engine, served from this site's `engine/` directory at a pinned commit, used for the region map, the coverage globe (`coverage-map.html`), and native desktop streaming (`maplibre-demo`).
- **[Three.js](https://threejs.org/)** (`MIT`): WebGL2 PBR renderer powering `photoreal-viewer.html` for S3 frustum/SSE LRU streaming of OGC 3D Tiles 1.1 LoD2 `.glb` payloads, `PMREMGenerator` sky IBL reflections, procedural facade PBR atlases, rooftop superstructures, and `PCFSoftShadowMap` shadows.
- **[MapLibre GL JS](https://maplibre.org/)** (`BSD-3-Clause`): WebGL interactive map engine powering local `earth3d serve` inspections (`viewer.html`).
- **[Protomaps PMTiles v3](https://github.com/protomaps/PMTiles)** (`BSD-3-Clause`): Cloud-native single-file Hilbert-curve pyramid archive supporting HTTP Range streaming without a tile server.
- **[Mapbox Vector Tile (MVT) 2.1](https://github.com/mapbox/vector-tile-spec)** (`CC BY 3.0`): Compact protobuf vector geometry and attribute encoding inside `.pmtiles`.
- **[OGC 3D Tiles 1.1](https://www.ogc.org/standard/3dtiles/)** & **Khronos glTF 2.0** (`KHR_mesh_quantization`): Explicit LoD2.2 3D building meshes (`.glb` / `.3tz`) with pitched roofs, subsurface terrain skirts, and per-vertex feature IDs (`_FEATURE_ID_0`).

## 3. Open-Source Rust Crates & Build Infrastructure

- **Geospatial & Geometry**: [`i_overlay`](https://crates.io/crates/i_overlay), [`earcutr`](https://crates.io/crates/earcutr), [`glam`](https://crates.io/crates/glam), [`libm`](https://crates.io/crates/libm).
- **Columnar & Binary Formats**: [`apache/arrow-rs`](https://crates.io/crates/parquet) (`parquet` / `arrow`), [`pmtiles`](https://crates.io/crates/pmtiles), [`quick-xml`](https://crates.io/crates/quick-xml), [`osmpbf`](https://crates.io/crates/osmpbf), [`gltf`](https://crates.io/crates/gltf), [`draco-core`](https://crates.io/crates/draco-core), [`zip`](https://crates.io/crates/zip), [`image`](https://crates.io/crates/image), [`flate2`](https://crates.io/crates/flate2), [`protobuf`](https://crates.io/crates/protobuf).
- **Runtime, Publishing & Documentation**: [`tokio`](https://crates.io/crates/tokio), [`reqwest`](https://crates.io/crates/reqwest), [`rayon`](https://crates.io/crates/rayon), [`serde`](https://crates.io/crates/serde), [`clap`](https://crates.io/crates/clap), [`sha2`](https://crates.io/crates/sha2), [`hmac`](https://crates.io/crates/hmac), [`mdBook`](https://rust-lang.github.io/mdBook/), **GitHub Actions**, **GitHub Pages**, **Cloudflare R2**, and **Kubo / IPFS**.

## 4. `earth3d` Copyleft License

- **`earth3d` Source Code**: Licensed under **GNU AGPL-3.0-or-later** ([`LICENSE`](https://github.com/SokolySystems/earth3d/blob/main/LICENSE)).
- **Machine-Readable Provenance**: Every generated region bundle embeds full source URLs, upstream licenses, feature counts, and SHA-256 checksums inside [`manifest.json`](https://github.com/SokolySystems/earth3d/blob/main/ATTRIBUTION.md).
