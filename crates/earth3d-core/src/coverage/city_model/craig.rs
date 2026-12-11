//! CRAIG, the regional geographic information centre of Auvergne-Rhône-Alpes, publishes one
//! photomesh per town under the Licence Ouverte with a mandatory credit. Vichy and central
//! Saint-Étienne come from oblique flights; the other towns come from nadir flights, so their
//! roofs are sharp and their facades are not. The coverage box of each entry is the extent of
//! its service's root tile.

use super::{
    CityModelDelivery, CityModelFormat, CityModelLayer, CityModelRole, CityModelSource, GeoBbox,
    HeightReference,
};

const fn bbox(min_lon: f64, min_lat: f64, max_lon: f64, max_lat: f64) -> GeoBbox {
    GeoBbox {
        min_lon,
        min_lat,
        max_lon,
        max_lat,
    }
}

const fn mesh(tileset_url: &'static str, error_scale: f64) -> CityModelLayer {
    CityModelLayer {
        role: CityModelRole::Mesh,
        delivery: CityModelDelivery::Rehost,
        format: CityModelFormat::Tiles3d,
        tileset_url,
        error_scale,
    }
}

const fn town(
    id: &'static str,
    coverage: &'static [GeoBbox],
    height_reference: HeightReference,
    layers: &'static [CityModelLayer],
) -> CityModelSource {
    CityModelSource {
        id,
        coverage,
        license: "Licence Ouverte v2.0",
        attribution: "CRAIG - FEDER Auvergne-Rhône-Alpes - 2021 (Licence Ouverte v2.0)",
        reference: "https://ids.craig.fr/geocat/srv/api/records/60eabec9-6780-4dae-acb7-a211f195188b",
        height_reference,
        layers,
    }
}

/// Clermont-Ferrand.
pub const CRAIG_CLERMONT_PHOTOMESH_2021: CityModelSource = town(
    "craig-clermont-photomesh-2021",
    &[bbox(3.041, 45.704, 3.294, 45.885)],
    HeightReference::SeaLevelOnEllipsoid,
    &[mesh(
        "https://3d.craig.fr/datasets/Clermont/3dtiles/tileset.json",
        2.0,
    )],
);

/// Central Saint-Étienne from oblique flights, with ellipsoidal heights.
pub const CRAIG_SAINT_ETIENNE_PHOTOMESH_2021: CityModelSource = town(
    "craig-saint-etienne-photomesh-2021",
    &[bbox(4.377, 45.425, 4.425, 45.460)],
    HeightReference::Ellipsoidal,
    &[mesh(
        "https://3d.craig.fr/datasets/St-Etienne_oblique/3dtiles/tileset.json",
        2.0,
    )],
);

/// Vichy from oblique flights.
pub const CRAIG_VICHY_PHOTOMESH_2021: CityModelSource = town(
    "craig-vichy-photomesh-2021",
    &[bbox(3.398, 46.110, 3.457, 46.159)],
    HeightReference::SeaLevelOnEllipsoid,
    &[mesh(
        "https://3d.craig.fr/datasets/Vichy/3dtiles/tileset.json",
        4.0,
    )],
);

/// Aurillac.
pub const CRAIG_AURILLAC_PHOTOMESH_2021: CityModelSource = town(
    "craig-aurillac-photomesh-2021",
    &[bbox(2.414, 44.902, 2.458, 44.944)],
    HeightReference::SeaLevelOnEllipsoid,
    &[mesh(
        "https://3d.craig.fr/datasets/Aurillac/3dtiles/tileset.json",
        2.0,
    )],
);

/// Bourgoin-Jallieu.
pub const CRAIG_BOURGOIN_PHOTOMESH_2021: CityModelSource = town(
    "craig-bourgoin-photomesh-2021",
    &[bbox(5.254, 45.572, 5.313, 45.608)],
    HeightReference::SeaLevelOnEllipsoid,
    &[mesh(
        "https://3d.craig.fr/datasets/Bourgoin/3dtiles/tileset.json",
        2.0,
    )],
);

/// Gex.
pub const CRAIG_GEX_PHOTOMESH_2021: CityModelSource = town(
    "craig-gex-photomesh-2021",
    &[bbox(6.036, 46.238, 6.139, 46.347)],
    HeightReference::SeaLevelOnEllipsoid,
    &[mesh(
        "https://3d.craig.fr/datasets/Gex/3dtiles/tileset.json",
        2.0,
    )],
);

/// Issoire.
pub const CRAIG_ISSOIRE_PHOTOMESH_2021: CityModelSource = town(
    "craig-issoire-photomesh-2021",
    &[bbox(3.228, 45.524, 3.272, 45.568)],
    HeightReference::SeaLevelOnEllipsoid,
    &[mesh(
        "https://3d.craig.fr/datasets/Issoire/3dtiles/tileset.json",
        2.0,
    )],
);

/// Montluçon.
pub const CRAIG_MONTLUCON_PHOTOMESH_2021: CityModelSource = town(
    "craig-montlucon-photomesh-2021",
    &[bbox(2.514, 46.296, 2.641, 46.378)],
    HeightReference::SeaLevelOnEllipsoid,
    &[mesh(
        "https://3d.craig.fr/datasets/Montlucon/3dtiles/tileset.json",
        2.0,
    )],
);

/// Moulins.
pub const CRAIG_MOULINS_PHOTOMESH_2021: CityModelSource = town(
    "craig-moulins-photomesh-2021",
    &[bbox(3.296, 46.524, 3.370, 46.592)],
    HeightReference::SeaLevelOnEllipsoid,
    &[mesh(
        "https://3d.craig.fr/datasets/Moulins/3dtiles/tileset.json",
        2.0,
    )],
);

/// Riom.
pub const CRAIG_RIOM_PHOTOMESH_2021: CityModelSource = town(
    "craig-riom-photomesh-2021",
    &[bbox(3.088, 45.876, 3.144, 45.899)],
    HeightReference::SeaLevelOnEllipsoid,
    &[mesh(
        "https://3d.craig.fr/datasets/Riom/3dtiles/tileset.json",
        2.0,
    )],
);

/// Valence.
pub const CRAIG_VALENCE_PHOTOMESH_2021: CityModelSource = town(
    "craig-valence-photomesh-2021",
    &[bbox(4.866, 44.895, 4.944, 44.948)],
    HeightReference::SeaLevelOnEllipsoid,
    &[mesh(
        "https://3d.craig.fr/datasets/Valence/3dtiles/tileset.json",
        2.0,
    )],
);

/// Vienne.
pub const CRAIG_VIENNE_PHOTOMESH_2021: CityModelSource = town(
    "craig-vienne-photomesh-2021",
    &[bbox(4.855, 45.509, 4.886, 45.533)],
    HeightReference::SeaLevelOnEllipsoid,
    &[mesh(
        "https://3d.craig.fr/datasets/Vienne/3dtiles/tileset.json",
        2.0,
    )],
);

/// Voiron.
pub const CRAIG_VOIRON_PHOTOMESH_2021: CityModelSource = town(
    "craig-voiron-photomesh-2021",
    &[bbox(5.577, 45.349, 5.610, 45.385)],
    HeightReference::SeaLevelOnEllipsoid,
    &[mesh(
        "https://3d.craig.fr/datasets/Voiron/3dtiles/tileset.json",
        2.0,
    )],
);
