# Open Data Attribution & Licensing (`earth3d`)

`earth3d` is licensed under **GNU AGPL-3.0-or-later** (see [`LICENSE`](LICENSE)).
All generated 3D building tiles, `PMTiles` archives, `OGC 3D Tiles` (`.3tz` / `.glb`), and ML ground-truth datasets inherit the upstream open-data attribution and share-alike terms listed below.

## Upstream Open Data Sources

### 1. Overture Maps Foundation — Buildings Theme
- **License:** Open Database License (`ODbL-1.0`)
- **Attribution:** `© Overture Maps Foundation, © OpenStreetMap contributors, Microsoft Building Footprints, Google Open Buildings, Esri`
- **Catalog:** `https://stac.overturemaps.org/catalog.json`
- **Notes:** Primary global Tier 3 building footprints, `building_part` CBD massing, heights, floors, and roof attributes. Share-alike (`ODbL-1.0`) is satisfied by publishing derived regional archives and manifests openly under ODbL/AGPL terms.

### 2. OpenStreetMap (OSM)
- **License:** Open Database License (`ODbL-1.0`)
- **Attribution:** `© OpenStreetMap contributors`
- **Notes:** Direct `.osm.pbf` ingestion for `building`, `building:part`, roof shapes, facade/roof materials, and landmarks.

### 3. NYC Office of Technology and Innovation (OTI) — Building Footprints & 3D Building Model
- **License:** NYC Open Data Terms of Use (Public / Open Government Data)
- **Attribution:** `City of New York, Office of Technology and Innovation (NYC Open Data)`
- **Endpoints:**
  - Building Footprints (`5zhs-2jue`): `https://data.cityofnewyork.us/resource/5zhs-2jue.geojson`
  - 3D Building Model (CityGML, EPSG:2263): `https://maps.nyc.gov/download/3dmodel/DA_WISE_GML.zip`
- **Notes:** Authoritative photogrammetric roof heights (`height_roof`) and NAVD88 ground elevations (`ground_elevation`) for NYC's five boroughs.

### 4. USGS The National Map — Aerial Imagery & 3DEP Elevation
- **License:** Public Domain (`CC0` / U.S. Government Work)
- **Attribution:** `U.S. Geological Survey (USGS), The National Map`
- **Endpoint:** `https://basemap.nationalmap.gov/arcgis/rest/services/USGSImageryOnly/MapServer`
- **Notes:** Used to sample realistic building roof RGB colors (`roof_rgb`) without third-party proprietary map terms.

### 5. Mapzen / AWS Open Data Elevation Tiles (Terrarium DEM)
- **License:** Open terrain compilation (SRTM / USGS NED / global open DEMs)
- **Endpoint:** `https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png`
- **Notes:** Used to resolve building base ground elevation (`ground_elev_m`) and compute slope-aware subsurface skirts (`skirt_depth_m`).

### 6. Additional Sources
- **TU Delft / 3DGI `roofer`:** Open-source LoD2.2 roof reconstruction from LiDAR point clouds + footprints (`CityJSONSequence`).
- **Netherlands 3DBAG:** `CC BY 4.0` (`© 3DBAG by tudelft3d and 3DGI`); LoD2 buildings for Dutch regions (`--sources 3dbag`).
- **PDOK / Beeldmateriaal Nederland:** `CC BY 4.0` (`Beeldmateriaal.nl / PDOK`); Dutch aerial orthophotos (`Actueel_orthoHR` WMTS) for the viewer basemap and roof colours.
- **EOX Sentinel-2 cloudless 2016:** `CC BY 4.0` (`EOxCloudless https://cloudless.eox.at by EOX IT Services GmbH (Contains modified Copernicus Sentinel data 2016)`); 10 m global satellite mosaic (`s2cloudless_3857` WMTS on `tiles.maps.eox.at`) used as the base imagery layer everywhere and as the only imagery where no national service is registered. The editions from 2018 on are `CC BY-NC-SA 4.0` and are not used.
- **Geospatial Information Authority of Japan (GSI):** GSI Content Terms of Use (`PDL 1.0`, `CC BY 4.0` compatible), source credit `地理院タイル (国土地理院)` with a link to `https://maps.gsi.go.jp/development/ichiran.html`; seamless aerial photo tiles (`seamlessphoto`, zoom 14–18) for the viewer basemap and roof colours in Japan.
- **ESA WorldCover (via Overture Maps `base/land_cover`):** `CC BY 4.0` (`© ESA WorldCover project / Contains modified Copernicus Sentinel data (2021) processed by ESA WorldCover consortium`); 10 m land-cover classes, used to scatter trees in forest cover.
- **Overpass API:** queries OpenStreetMap bridge and tunnel ways (data `© OpenStreetMap contributors`, `ODbL-1.0`).
- **Japan MLIT Project PLATEAU:** Public Data License 1.0 (`PDL 1.0`), under which the Ministry also permits use on `CC BY 4.0` terms ([site policy](https://www.mlit.go.jp/plateau/site-policy/); copyright in the city models rests with each local government); source credit `国土交通省 Project PLATEAU (https://www.mlit.go.jp/plateau/) を加工して作成`; CityGML LoD2 and LoD1 buildings for Japanese regions (`--sources plateau`).
- **Rotterdam 3D (Gemeente Rotterdam):** the municipality makes its 3D city model freely available to everyone ([Rotterdam in 3D](https://www.rotterdam.nl/rotterdam-in-3d)) and the national open-data register lists the buildings and their textures under Public Domain Mark 1.0, with no separate licence text for the bridge and tree services; credit `Rotterdam 3D, Gemeente Rotterdam`; textured buildings, bridges and the tree inventory, mirrored from the municipal 3D Tiles services as glTF tiles where a region lists `--sources city-model`.
- **Photomaillage 3D 2023 (Métropole de Lyon):** Licence Ouverte / Open Licence 2.0 ([dataset](https://www.data.gouv.fr/datasets/6752312729bbdda4ba8f637f)); credit `Photomaillage 3D 2023, Métropole de Lyon (Licence Ouverte 2.0)`; the textured mesh of the metropolitan area (`--sources city-model`); the Métropole's 3D Tiles files over a region are copied unchanged into the store, and a region not published to a store shows them from the Métropole's own service.
- **Helsinki 3D mesh 2024 (City of Helsinki):** `CC BY 4.0` ([Helsinki 3D](https://www.hel.fi/en/decision-making/information-on-helsinki/maps-and-geospatial-data/helsinki-3d)); credit `City of Helsinki, 3D mesh 2024 (CC BY 4.0)`; the textured mesh of the city (`--sources city-model`); the city's 3D Tiles files over a region are copied unchanged into the store, and a region not published to a store shows them from the city's own service.
- **3D-Mesh Hamburg 2022 (Landesbetrieb Geoinformation und Vermessung):** `Datenlizenz Deutschland Namensnennung 2.0` ([metadata record](https://metaver.de/trefferanzeige?docuuid=F9B0D43A-4E69-4005-81C8-A3BC621AEC18), [licence](https://www.govdata.de/dl-de/by-2-0)); credit `Freie und Hansestadt Hamburg, zuständige Behörde`; the reduced-resolution textured mesh of the city (`--sources city-model`); the city's 3D Tiles files over a region are copied unchanged into the store, and a region not published to a store shows them from the city's own service.
- **Photomaillage 3D 2022 (Ville et Eurométropole de Strasbourg):** `Licence Ouverte v2.0 (Etalab)` ([dataset](https://data.strasbourg.eu/explore/dataset/pm3d_2022/information/), [licence](https://www.etalab.gouv.fr/wp-content/uploads/2017/04/ETALAB-Licence-Ouverte-v2.0.pdf)); credit `Ville et Eurométropole de Strasbourg - Données produites avec le soutien du FEDER et de DataGrandEst`; the textured mesh of the metropolitan area (`--sources city-model`); the publisher's 3D Tiles files are copied unchanged.
- **3D-Meshes Brandenburg (Landesvermessung und Geobasisinformation Brandenburg):** `Datenlizenz Deutschland Namensnennung 2.0` ([product page](https://geobroker.geobasis-bb.de/gbss.php?MODE=GetProductInformation&PRODUCTID=44533546-9fa8-4425-950c-abb52ed1c30a), [licence](https://www.govdata.de/dl-de/by-2-0)); credit `GeoBasis-DE/LGB`; the textured mesh of Potsdam (`--sources city-model`); the publisher's 3D Tiles files are copied unchanged.
- **Photomaillage 3D - Auvergne-Rhône-Alpes - 2021 (CRAIG):** `Licence Ouverte v2.0 (Etalab)` ([metadata record](https://ids.craig.fr/geocat/srv/api/records/60eabec9-6780-4dae-acb7-a211f195188b), [licence](https://www.etalab.gouv.fr/wp-content/uploads/2017/04/ETALAB-Licence-Ouverte-v2.0.pdf)); credit `CRAIG - FEDER Auvergne-Rhône-Alpes - 2021`; the textured meshes of Saint-Étienne, Vichy, Clermont-Ferrand and ten further towns of the region (Aurillac, Bourgoin-Jallieu, Gex, Issoire, Montluçon, Moulins, Riom, Valence, Vienne, Voiron) (`--sources city-model`); the publisher's 3D Tiles files are copied unchanged.
- **3D Visualisation Map (Lands Department, Hong Kong SAR Government):** [DATA.GOV.HK Terms and Conditions](https://data.gov.hk/en/terms-and-conditions) ([dataset](https://data.gov.hk/en-data/dataset/hk-landsd-openmap-3d-visualisation-map-tile-based-models)); credit `Lands Department, The Government of the Hong Kong SAR, 3D Visualisation Map, via DATA.GOV.HK; the Government owns the intellectual property rights in the data`; the territory-wide textured mesh (`--sources city-model`); the department's 3D Tiles files over a region are copied unchanged into the store, and a region not published to a store shows them from the department's own service.
- **City of Melbourne 3D Textured Mesh (Photomesh) 2020 (City of Melbourne):** `CC BY 4.0` ([dataset](https://data.melbourne.vic.gov.au/explore/dataset/city-of-melbourne-3d-textured-mesh-photomesh-2020/information/), [licence](https://creativecommons.org/licenses/by/4.0/legalcode)); credit `City of Melbourne, 3D Textured Mesh (Photomesh) 2020 (CC BY 4.0)`; the textured mesh of the central business district (`--sources city-model`); the city's I3S scene layer over a region is rewritten as glTF tiles (shared corners merged, positions moved to an Earth-centred frame, textures unchanged) and published with the region.
- **Rīgas realitātes modelis 2022 (Rīgas valstspilsētas pašvaldība):** `CC BY 4.0` ([dataset](https://georiga.eu/atvertie-dati/lidar-punktu-makonis/), [open-data terms](https://georiga.eu/atvertie-dati/), [licence](https://creativecommons.org/licenses/by/4.0/legalcode.lv)); credit `Rīgas valstspilsētas pašvaldība, Rīgas realitātes modelis 2022 (CC BY 4.0)`; the textured mesh of the centre east of the old town, converted from the municipality's I3S scene layer to glTF tiles and published with the region.
- **3DTilesRendererJS (`3d-tiles-renderer`, NASA-AMMOS):** `Apache-2.0`; level-of-detail traversal of the city-model layers in the photoreal viewer.
- **FlightGear Scenery Models:** `GPL-2.0-or-later` (`© FlightGear contributors`).
