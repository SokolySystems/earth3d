//! Table of 3D city models that their owners publish as open 3D Tiles services. Where a
//! region lies inside one, the build mirrors the published layers instead of generating its
//! own geometry for the same role. Entries are data-source configuration only: nothing about
//! an individual building, bridge or tree is recorded here.

use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

use crate::building::GeoBbox;

/// What a published layer shows, and therefore which generated layer it stands in for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CityModelRole {
    /// Building shells.
    Buildings,
    /// Bridge structures with their decks.
    Bridges,
    /// Individual trees.
    Trees,
    /// Ground surfaces (paving, verges, water beds).
    Ground,
    /// The photographed surface of everything, as one textured mesh. Where a region has
    /// one, the mesh is the scene: no generated buildings, bridges, trees, terrain or ground
    /// imagery are drawn inside it.
    Mesh,
}

impl CityModelRole {
    /// Directory and manifest name of the role.
    #[must_use]
    pub const fn as_tag(self) -> &'static str {
        match self {
            Self::Buildings => "buildings",
            Self::Bridges => "bridges",
            Self::Trees => "trees",
            Self::Ground => "ground",
            Self::Mesh => "mesh",
        }
    }
}

/// How the heights inside a published model relate to the WGS84 ellipsoid its tiles are
/// positioned on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeightReference {
    /// Heights above the national sea-level datum are written as if they were ellipsoidal
    /// heights (a tile origin sits at ellipsoidal height 0 where the datum is 0). The scene
    /// places its sea-level terrain model on the ellipsoid the same way, so such a model
    /// needs no vertical shift.
    SeaLevelOnEllipsoid,
    /// True ellipsoidal heights. Such a model stands tens of metres off the scene's sea-level
    /// terrain (by the local geoid height), so it can only be shown where it is the whole
    /// scene, which is what a [`CityModelRole::Mesh`] layer is.
    Ellipsoidal,
}

impl HeightReference {
    /// Whether a layer of `role` with this height convention fits the scene without a
    /// vertical correction.
    #[must_use]
    pub const fn fits_scene(self, role: CityModelRole) -> bool {
        matches!(
            (self, role),
            (Self::SeaLevelOnEllipsoid, _) | (Self::Ellipsoidal, CityModelRole::Mesh)
        )
    }
}

/// How a published layer reaches a region's viewers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CityModelDelivery {
    /// Tiles over the region are downloaded, rewritten as glTF tiles and published with the
    /// region.
    Mirror,
    /// Tiles stay on the publisher's server, which must allow cross-origin reads; the region
    /// publishes only an index of the tiles over it.
    Upstream,
    /// Tiles and nested tileset documents over the region are copied byte for byte into the
    /// store, once per model and shared by every region inside it, and the region's index
    /// names that copy. A region that is not published to a store is indexed as
    /// [`CityModelDelivery::Upstream`].
    Rehost,
}

impl CityModelDelivery {
    /// Manifest name of the delivery.
    #[must_use]
    pub const fn as_tag(self) -> &'static str {
        match self {
            Self::Mirror => "mirror",
            Self::Upstream => "upstream",
            Self::Rehost => "rehost",
        }
    }
}

/// The service format a publisher streams a layer in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CityModelFormat {
    /// OGC 3D Tiles: `tileset_url` is the root `tileset.json`.
    Tiles3d,
    /// An OGC I3S scene layer of an integrated mesh: `tileset_url` is the layer's address
    /// (`…/SceneServer/layers/0`). Viewers read 3D Tiles, so such a layer is always
    /// rewritten ([`CityModelDelivery::Mirror`]).
    I3s,
}

/// One published layer of a city model.
#[derive(Clone, Copy, Debug)]
pub struct CityModelLayer {
    /// What the layer shows.
    pub role: CityModelRole,
    /// How the layer reaches viewers.
    pub delivery: CityModelDelivery,
    /// The format the publisher streams.
    pub format: CityModelFormat,
    /// Address of the layer: its root `tileset.json`, or its I3S scene layer.
    pub tileset_url: &'static str,
    /// How many times coarser the tiles look than the geometric errors their publisher
    /// states: viewers divide their screen-error budget by it. `1.0` takes the publisher at
    /// its word.
    pub error_scale: f64,
}

/// One openly published 3D city model.
#[derive(Clone, Copy, Debug)]
pub struct CityModelSource {
    /// Stable identifier.
    pub id: &'static str,
    /// Areas the model is published for; a build uses it when its bbox intersects one.
    pub coverage: &'static [GeoBbox],
    /// Terms the owner publishes the model under.
    pub license: &'static str,
    /// Credit line shown wherever the model is.
    pub attribution: &'static str,
    /// Page on which the owner states the terms and lists the services.
    pub reference: &'static str,
    /// Vertical convention of the model's heights.
    pub height_reference: HeightReference,
    /// Published layers.
    pub layers: &'static [CityModelLayer],
}

impl CityModelSource {
    /// Whether any coverage box intersects `bbox`.
    #[must_use]
    pub fn covers(&self, bbox: &GeoBbox) -> bool {
        self.coverage.iter().any(|c| c.intersects(bbox))
    }

    /// The layer published for `role`, if any.
    #[must_use]
    pub fn layer(&self, role: CityModelRole) -> Option<&'static CityModelLayer> {
        self.layers.iter().find(|l| l.role == role)
    }
}

/// Rotterdam 3D, the municipality's own city model: buildings with aerial-photo textures,
/// bridges and the tree inventory, each a 3D Tiles 1.0 service. The municipality makes the
/// model "vrij ter beschikking aan iedereen" on the reference page, and the national open
/// data register lists the buildings and their textures as public domain; no separate
/// licence text is published for the bridge and tree services listed on the same page. The coverage box is the extent of the
/// building service's root tile; the ground layer is the municipal large-scale topography
/// (BGT) as untextured surfaces.
pub const ROTTERDAM_3D: CityModelSource = CityModelSource {
    id: "rotterdam-3d",
    coverage: &[GeoBbox {
        min_lon: 3.966,
        min_lat: 51.844,
        max_lon: 4.604,
        max_lat: 51.999,
    }],
    license: "Made freely available to everyone by Gemeente Rotterdam; buildings registered as Public Domain Mark 1.0",
    attribution: "Rotterdam 3D, Gemeente Rotterdam",
    reference: "https://www.rotterdam.nl/rotterdam-in-3d",
    height_reference: HeightReference::SeaLevelOnEllipsoid,
    layers: &[
        CityModelLayer {
            role: CityModelRole::Buildings,
            delivery: CityModelDelivery::Mirror,
            format: CityModelFormat::Tiles3d,
            tileset_url: "https://www.3drotterdam.nl/datasource-data/a6aee273-9406-41c4-a504-de2a59f7d514/tileset.json",
            error_scale: 1.0,
        },
        CityModelLayer {
            role: CityModelRole::Bridges,
            delivery: CityModelDelivery::Mirror,
            format: CityModelFormat::Tiles3d,
            tileset_url: "https://www.3drotterdam.nl/datasource-data/69926a30-444d-46bb-995e-bb14b151d3ab/tileset.json",
            error_scale: 1.0,
        },
        CityModelLayer {
            role: CityModelRole::Trees,
            delivery: CityModelDelivery::Mirror,
            format: CityModelFormat::Tiles3d,
            tileset_url: "https://www.3drotterdam.nl/datasource-data/77256bbf-f240-45ac-8114-04d40d654431/tileset.json",
            error_scale: 1.0,
        },
        CityModelLayer {
            role: CityModelRole::Ground,
            delivery: CityModelDelivery::Mirror,
            format: CityModelFormat::Tiles3d,
            tileset_url: "https://www.3drotterdam.nl/datasource-data/0025cb58-e0f5-4169-bb4c-5339a3bc2a7e/tileset.json",
            error_scale: 1.0,
        },
    ],
};

/// The Métropole de Lyon photomesh: one textured mesh of the whole metropolitan area from
/// the summer 2023 aerial survey (5.5 cm pixels), a 3D Tiles 1.0 service with open
/// cross-origin access. The Métropole publishes it under Licence Ouverte 2.0, which asks for
/// the source and the date of the data and allows redistribution. A region of it is gigabytes
/// of tiles the viewer reads as published, so they are rehosted unchanged. The coverage box is
/// the extent of the service's root tile.
pub const GRAND_LYON_PHOTOMESH_2023: CityModelSource = CityModelSource {
    id: "grandlyon-photomesh-2023",
    coverage: &[GeoBbox {
        min_lon: 4.676,
        min_lat: 45.550,
        max_lon: 5.069,
        max_lat: 45.940,
    }],
    license: "Licence Ouverte / Open Licence 2.0 (Etalab)",
    attribution: "Photomaillage 3D 2023, Métropole de Lyon (Licence Ouverte 2.0)",
    reference: "https://www.data.gouv.fr/datasets/6752312729bbdda4ba8f637f",
    height_reference: HeightReference::Ellipsoidal,
    layers: &[CityModelLayer {
        role: CityModelRole::Mesh,
        delivery: CityModelDelivery::Rehost,
        format: CityModelFormat::Tiles3d,
        tileset_url: "https://data.grandlyon.com/files/grandlyon/2023/mesh/tileset.json",
        error_scale: 1.0,
    }],
};

/// The City of Helsinki 3D mesh: one textured mesh of the whole city from the 2024 aerial
/// survey, a 3D Tiles 1.0 service with open cross-origin access whose tiles are binary
/// glTF 2.0 with Draco-compressed geometry. The city licenses it under CC BY 4.0 on the
/// reference page and asks for no particular credit wording; the viewer reads its tiles as
/// published, so they are rehosted unchanged. Its heights are N2000 sea-level
/// heights written as ellipsoidal ones: the sea surface of the South Harbour lies near 0 m,
/// where the ellipsoid is some 18 m below it. The coverage box is the extent of the service's
/// root tile.
pub const HELSINKI_3D_MESH_2024: CityModelSource = CityModelSource {
    id: "helsinki-3d-mesh-2024",
    coverage: &[GeoBbox {
        min_lon: 24.829,
        min_lat: 60.125,
        max_lon: 25.256,
        max_lat: 60.299,
    }],
    license: "CC BY 4.0",
    attribution: "City of Helsinki, 3D mesh 2024 (CC BY 4.0)",
    reference: "https://www.hel.fi/en/decision-making/information-on-helsinki/maps-and-geospatial-data/helsinki-3d",
    height_reference: HeightReference::SeaLevelOnEllipsoid,
    layers: &[CityModelLayer {
        role: CityModelRole::Mesh,
        delivery: CityModelDelivery::Rehost,
        format: CityModelFormat::Tiles3d,
        tileset_url: "https://kartta.hel.fi/3d/mesh/Helsinki_2024/tileset.json",
        error_scale: 4.0,
    }],
};

/// Hamburg's photogrammetric city mesh, published as open data by the state survey office (LGV)
/// at a reduced resolution. The coverage box is the extent of the service's root tile.
pub const HAMBURG_3D_MESH_2022: CityModelSource = CityModelSource {
    id: "hamburg-3d-mesh-2022",
    coverage: &[GeoBbox {
        min_lon: 9.724,
        min_lat: 53.391,
        max_lon: 10.333,
        max_lat: 53.743,
    }],
    license: "Datenlizenz Deutschland Namensnennung 2.0",
    attribution: "Freie und Hansestadt Hamburg, zuständige Behörde, 3D-Mesh Hamburg 2022 (dl-de/by-2-0)",
    reference: "https://metaver.de/trefferanzeige?docuuid=F9B0D43A-4E69-4005-81C8-A3BC621AEC18",
    height_reference: HeightReference::SeaLevelOnEllipsoid,
    layers: &[CityModelLayer {
        role: CityModelRole::Mesh,
        delivery: CityModelDelivery::Rehost,
        format: CityModelFormat::Tiles3d,
        tileset_url: "https://www.daten-hamburg.de/gdi3d/datasource-data/3D_Mesh_Cesium_2022/3Dtiles_reduziert-aufgeloest/tileset.json",
        error_scale: 1.0,
    }],
};

/// The Lands Department's territory-wide photogrammetric mesh of Hong Kong, published under the
/// DATA.GOV.HK terms, which allow redistribution with attribution. Heights are Hong Kong
/// Principal Datum values written as ellipsoidal ones: the harbour surface lies near 1 m. The
/// coverage box is the territory, since one stray tile inflates the service's root volume far
/// beyond it.
pub const HONG_KONG_3D_MESH: CityModelSource = CityModelSource {
    id: "hongkong-3d-visualisation-map",
    coverage: &[GeoBbox {
        min_lon: 113.82,
        min_lat: 22.14,
        max_lon: 114.45,
        max_lat: 22.57,
    }],
    license: "DATA.GOV.HK Terms and Conditions",
    attribution: "Lands Department, The Government of the Hong Kong SAR, 3D Visualisation Map, via DATA.GOV.HK; the Government owns the intellectual property rights in the data",
    reference: "https://data.gov.hk/en-data/dataset/hk-landsd-openmap-3d-visualisation-map-tile-based-models",
    height_reference: HeightReference::SeaLevelOnEllipsoid,
    layers: &[CityModelLayer {
        role: CityModelRole::Mesh,
        delivery: CityModelDelivery::Rehost,
        format: CityModelFormat::Tiles3d,
        tileset_url: "https://data.map.gov.hk/api/3d-data/3dtiles/f2/tileset.json",
        error_scale: 4.0,
    }],
};

/// The Eurométropole de Strasbourg's photomesh from its June and August 2022 flights, published
/// under the Licence Ouverte with a mandatory credit line. Heights are ellipsoidal: the ground
/// lies a geoid's height, about 47 m, above the sea-level terrain. The coverage box is the
/// extent of the service's root tile.
pub const STRASBOURG_PHOTOMESH_2022: CityModelSource = CityModelSource {
    id: "strasbourg-photomesh-2022",
    coverage: &[GeoBbox {
        min_lon: 7.522,
        min_lat: 48.430,
        max_lon: 7.900,
        max_lat: 48.710,
    }],
    license: "Licence Ouverte v2.0 (Etalab)",
    attribution: "Ville et Eurométropole de Strasbourg - Données produites avec le soutien du FEDER et de DataGrandEst, Photomaillage 3D 2022 (Licence Ouverte v2.0)",
    reference: "https://data.strasbourg.eu/explore/dataset/pm3d_2022/information/",
    height_reference: HeightReference::Ellipsoidal,
    layers: &[CityModelLayer {
        role: CityModelRole::Mesh,
        delivery: CityModelDelivery::Rehost,
        format: CityModelFormat::Tiles3d,
        tileset_url: "https://s3.eu-west-2.wasabisys.com/ems-sgct-photomaillage/ODACIT/EMS_PM2022/tileset.json",
        error_scale: 2.0,
    }],
};

/// Brandenburg's state survey (LGB) serves one mesh per town from a single service whose root
/// spans far more than the state. The coverage lists the towns regions are built for, each as
/// the extent of its own tileset under the root: Potsdam. The meshes are computed from nadir
/// flights, so roofs are sharp and facades are not.
pub const BRANDENBURG_3D_MESHES: CityModelSource = CityModelSource {
    id: "brandenburg-3d-meshes",
    coverage: &[GeoBbox {
        min_lon: 12.732,
        min_lat: 52.264,
        max_lon: 13.285,
        max_lat: 52.614,
    }],
    license: "Datenlizenz Deutschland Namensnennung 2.0",
    attribution: "GeoBasis-DE/LGB, 3D-Meshes Brandenburg (dl-de/by-2-0)",
    reference: "https://geobroker.geobasis-bb.de/gbss.php?MODE=GetProductInformation&PRODUCTID=44533546-9fa8-4425-950c-abb52ed1c30a",
    height_reference: HeightReference::SeaLevelOnEllipsoid,
    layers: &[CityModelLayer {
        role: CityModelRole::Mesh,
        delivery: CityModelDelivery::Rehost,
        format: CityModelFormat::Tiles3d,
        tileset_url: "https://isk.geobasis-bb.de/geodienste/lgb/3d_sentinel/3dmeshes/tileset.json",
        error_scale: 1.0,
    }],
};

/// The City of Melbourne's photomesh of its central business district, flown in May 2020
/// at 2 cm and streamed as an I3S scene layer with heights on the Australian Height Datum.
/// The coverage box is the extent the layer states.
pub const MELBOURNE_CBD_PHOTOMESH_2020: CityModelSource = CityModelSource {
    id: "melbourne-cbd-photomesh-2020",
    coverage: &[GeoBbox {
        min_lon: 144.944,
        min_lat: -37.819,
        max_lon: 144.982,
        max_lat: -37.807,
    }],
    license: "CC BY 4.0",
    attribution: "City of Melbourne, 3D Textured Mesh (Photomesh) 2020 (CC BY 4.0)",
    reference: "https://data.melbourne.vic.gov.au/explore/dataset/city-of-melbourne-3d-textured-mesh-photomesh-2020/information/",
    height_reference: HeightReference::SeaLevelOnEllipsoid,
    layers: &[CityModelLayer {
        role: CityModelRole::Mesh,
        delivery: CityModelDelivery::Mirror,
        format: CityModelFormat::I3s,
        tileset_url: "https://tiles.arcgis.com/tiles/KGdHCCUjGBpOPPac/arcgis/rest/services/CBD_WGS84/SceneServer/layers/0",
        error_scale: 1.0,
    }],
};

/// Riga's reality model of its historic centre, flown in August and September 2022 at 2 cm
/// and streamed by the municipality as I3S scene layers in Web Mercator, one per part of the
/// centre. This is the part south-east of the old town, around the railway station and the
/// central market; the coverage box is the extent the layer states, which the mesh fills
/// only south-east of a diagonal edge. The same model is offered for download as open data.
pub const RIGA_REALITY_MODEL_2022: CityModelSource = CityModelSource {
    id: "riga-reality-model-2022",
    coverage: &[GeoBbox {
        min_lon: 24.109,
        min_lat: 56.936,
        max_lon: 24.130,
        max_lat: 56.951,
    }],
    license: "CC BY 4.0",
    attribution: "Rīgas valstspilsētas pašvaldība, Rīgas realitātes modelis 2022 (CC BY 4.0)",
    reference: "https://georiga.eu/atvertie-dati/lidar-punktu-makonis/",
    height_reference: HeightReference::SeaLevelOnEllipsoid,
    layers: &[CityModelLayer {
        role: CityModelRole::Mesh,
        delivery: CityModelDelivery::Mirror,
        format: CityModelFormat::I3s,
        tileset_url: "https://tiles-eu1.arcgis.com/JzVauvrMa89dBJ9D/arcgis/rest/services/region_4_11122023_WGS/SceneServer/layers/0",
        error_scale: 1.0,
    }],
};

/// All registered city models.
pub const CITY_MODEL_SOURCES: &[CityModelSource] = &[
    ROTTERDAM_3D,
    GRAND_LYON_PHOTOMESH_2023,
    HELSINKI_3D_MESH_2024,
    HAMBURG_3D_MESH_2022,
    HONG_KONG_3D_MESH,
    STRASBOURG_PHOTOMESH_2022,
    BRANDENBURG_3D_MESHES,
    MELBOURNE_CBD_PHOTOMESH_2020,
    RIGA_REALITY_MODEL_2022,
    craig::CRAIG_CLERMONT_PHOTOMESH_2021,
    craig::CRAIG_SAINT_ETIENNE_PHOTOMESH_2021,
    craig::CRAIG_VICHY_PHOTOMESH_2021,
    craig::CRAIG_AURILLAC_PHOTOMESH_2021,
    craig::CRAIG_BOURGOIN_PHOTOMESH_2021,
    craig::CRAIG_GEX_PHOTOMESH_2021,
    craig::CRAIG_ISSOIRE_PHOTOMESH_2021,
    craig::CRAIG_MONTLUCON_PHOTOMESH_2021,
    craig::CRAIG_MOULINS_PHOTOMESH_2021,
    craig::CRAIG_RIOM_PHOTOMESH_2021,
    craig::CRAIG_VALENCE_PHOTOMESH_2021,
    craig::CRAIG_VIENNE_PHOTOMESH_2021,
    craig::CRAIG_VOIRON_PHOTOMESH_2021,
];

/// City models published for an area intersecting `bbox`.
#[must_use]
pub fn city_models_for_bbox(bbox: &GeoBbox) -> Vec<&'static CityModelSource> {
    CITY_MODEL_SOURCES
        .iter()
        .filter(|s| s.covers(bbox))
        .collect()
}

pub mod craig;

#[cfg(test)]
mod tests;
