# Copyleft Licensing & Attribution

`earth3d` is free software licensed under **GNU AGPL-3.0-or-later** (see [`LICENSE`](https://github.com/SokolySystems/earth3d/blob/main/LICENSE)).

Generated 3D building archives (`PMTiles`, `OGC 3D Tiles`, `.3tz`, `.glb`), ML ground-truth datasets, and live visualizations incorporate open geospatial data under the following upstream licenses and attributions (also documented in [`ATTRIBUTION.md`](https://github.com/SokolySystems/earth3d/blob/main/ATTRIBUTION.md)):

| Upstream Source | License | Scope |
|---|---|---|
| **Overture Maps Foundation (Buildings)** | `ODbL-1.0` | Global `building` footprints, `building_part` CBD massing, heights, roof shapes |
| **OpenStreetMap Contributors** | `ODbL-1.0` | Direct `.osm.pbf` `building` / `building:part` tags and basemap raster tiles |
| **NYC Office of Technology and Innovation (OTI)** | NYC Open Data Terms of Use | Building Footprints (`5zhs-2jue`) & 3D Building Model (`DA_WISE_GML.zip`) |
| **USGS The National Map** | Public Domain (`CC0`) | Aerial orthophoto imagery (`USGSImageryOnly`) & 3DEP elevation |
| **Mapzen / AWS Open Data Elevation Tiles** | Open Terrain Compilation | Terrarium DEM PNG tiles |
| **Japan MLIT Project PLATEAU** | `PDL 1.0` (`CC BY 4.0` compatible) | CityGML LoD2 / LoD1 buildings across Japan (`--sources plateau`) |
| **Gemeente Rotterdam (Rotterdam 3D)** | Freely available to everyone per the municipality; buildings registered as Public Domain Mark 1.0 | Textured buildings, bridges and tree inventory, mirrored (`--sources city-model`) |
| **Métropole de Lyon (Photomaillage 3D 2023)** | Licence Ouverte / Open Licence 2.0 | Whole-scene photomesh, the publisher's 3D Tiles files copied unchanged (`--sources city-model`) |
| **City of Helsinki (3D mesh 2024)** | CC BY 4.0 | Whole-scene photomesh, the publisher's 3D Tiles files copied unchanged (`--sources city-model`) |
| **Freie und Hansestadt Hamburg (3D-Mesh 2022)** | Datenlizenz Deutschland Namensnennung 2.0 | Whole-scene photomesh at reduced resolution, the publisher's 3D Tiles files copied unchanged (`--sources city-model`) |
| **Ville et Eurométropole de Strasbourg (Photomaillage 3D 2022)** | Licence Ouverte v2.0 (Etalab) | Whole-scene photomesh, the publisher's 3D Tiles files copied unchanged (`--sources city-model`) |
| **GeoBasis-DE/LGB (3D-Meshes Brandenburg)** | Datenlizenz Deutschland Namensnennung 2.0 | Whole-scene mesh of Potsdam, the publisher's 3D Tiles files copied unchanged (`--sources city-model`) |
| **CRAIG (Photomaillage 3D - Auvergne-Rhône-Alpes - 2021)** | Licence Ouverte v2.0 (Etalab) | Whole-scene photomeshes of Saint-Étienne, Vichy, Clermont-Ferrand and ten further towns, the publisher's 3D Tiles files copied unchanged (`--sources city-model`) |
| **Lands Department, Hong Kong SAR Government (3D Visualisation Map)** | DATA.GOV.HK Terms and Conditions (reuse and redistribution with attribution and an ownership notice) | Whole-scene photomesh, the publisher's 3D Tiles files copied unchanged (`--sources city-model`) |
| **City of Melbourne (3D Textured Mesh (Photomesh) 2020)** | CC BY 4.0 | Whole-scene photomesh of the central business district, the publisher's I3S scene layer rewritten as glTF tiles (`--sources city-model`) |
| **Rīgas valstspilsētas pašvaldība (Rīgas realitātes modelis 2022)** | CC BY 4.0 | Whole-scene photomesh of part of the historic centre, the publisher's Web Mercator I3S scene layer rewritten as glTF tiles (`--sources city-model`) |
| **Future Tier 0–2 Sources** | `CC BY 4.0` / `GPL-2.0-or-later` | TU Delft `roofer`, 3DBAG, FlightGear Scenery Models |

For complete credits covering upstream datasets, rendering engines (`maplibre-rs-experimental`, MapLibre GL JS), open specifications (`PMTiles`, MVT 2.1, OGC 3D Tiles 1.1), and Rust crates, see [Credits & Attribution](./credits.md).
