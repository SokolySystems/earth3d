//! Multi-typology 3D bridge ingestion: curated iconic spans + global Overture `base/infrastructure` fallback.

use earth3d_core::{BridgeMaterial, BridgeSpec, BridgeStyle, GeoBbox, LonLat, SourceProvenance};

use crate::http_cache::HttpCache;
use crate::overture::DEFAULT_OVERTURE_STAC_URL;
use crate::overture_infra::fetch_overture_infra_bridges;

/// Fetches structural 3D [`BridgeSpec`]s intersecting `bbox`.
#[must_use]
pub fn fetch_bridges_in_bbox(
    cache: &HttpCache,
    bbox: GeoBbox,
) -> (Vec<BridgeSpec>, SourceProvenance) {
    let mut bridges = known_bridges_in_bbox(bbox);
    if let Some(extra) = fetch_overture_infra_bridges(cache, DEFAULT_OVERTURE_STAC_URL, bbox) {
        for cand in extra {
            let overlaps = cand.bbox().is_some_and(|cb| {
                bridges
                    .iter()
                    .any(|b| b.bbox().is_some_and(|bb| bb.intersects(&cb)))
            });
            if !overlaps {
                bridges.push(cand);
            }
        }
    }
    let prov = SourceProvenance {
        source: "overture-infrastructure+curated-bridges".to_string(),
        license: "ODbL-1.0".to_string(),
        reference: DEFAULT_OVERTURE_STAC_URL.to_string(),
        feature_count: bridges.len(),
    };
    (bridges, prov)
}

/// Curated open-data bridge catalog (OSM/USGS-verified WGS84 centerlines & tower coordinates).
#[must_use]
pub fn known_bridges_in_bbox(bbox: GeoBbox) -> Vec<BridgeSpec> {
    catalog_entries()
        .into_iter()
        .filter(|b| b.bbox().is_some_and(|bb| bb.intersects(&bbox)))
        .collect()
}

fn catalog_entries() -> Vec<BridgeSpec> {
    let mut all = nyc_lower_bridges();
    all.extend(nyc_midtown_bridges());
    all.extend(nyc_upper_bridges());
    all.extend(global_bridges());
    all
}

#[allow(clippy::too_many_arguments)]
fn make_bridge(
    id: &str,
    name: &str,
    style: BridgeStyle,
    material: BridgeMaterial,
    pts: &[(f64, f64)],
    towers: &[(f64, f64)],
    anchors: &[(f64, f64)],
    deck_width_m: f32,
    deck_thickness_m: f32,
    deck_clearance_m: f32,
    approach_elev_m: f32,
    deck_levels: u8,
    has_central_promenade: bool,
    cable_count: u8,
    tower_fractions: &[f32],
    tower_height_m: f32,
    tower_width_m: f32,
    cable_sag_m: f32,
    structure_rgb_override: Option<[u8; 3]>,
) -> BridgeSpec {
    BridgeSpec {
        id: id.to_string(),
        name: name.to_string(),
        style,
        material,
        centerline: pts.iter().map(|&(lon, lat)| LonLat { lon, lat }).collect(),
        tower_coords: towers
            .iter()
            .map(|&(lon, lat)| LonLat { lon, lat })
            .collect(),
        anchorage_coords: anchors
            .iter()
            .map(|&(lon, lat)| LonLat { lon, lat })
            .collect(),
        deck_width_m,
        deck_thickness_m,
        deck_clearance_m,
        approach_elev_m,
        deck_levels,
        has_central_promenade,
        cable_count,
        tower_fractions: tower_fractions.to_vec(),
        tower_height_m,
        tower_width_m,
        cable_sag_m,
        structure_rgb_override,
    }
}

fn nyc_lower_bridges() -> Vec<BridgeSpec> {
    vec![
        make_bridge(
            "nyc-brooklyn-bridge",
            "Brooklyn Bridge",
            BridgeStyle::GothicSuspension,
            BridgeMaterial::GothicStone,
            &[
                (-74.00380, 40.71130),
                (-74.00089, 40.70930),
                (-73.99834, 40.70727),
                (-73.99436, 40.70410),
                (-73.99172, 40.70198),
                (-73.98964, 40.70033),
            ],
            &[(-73.99834, 40.70727), (-73.99436, 40.70410)],
            &[(-74.00089, 40.70930), (-73.99172, 40.70198)],
            26.0,
            5.2,
            41.0,
            14.0,
            1,
            true,
            4,
            &[0.34, 0.66],
            82.9,
            42.5,
            42.8,
            Some([178, 170, 154]),
        ),
        make_bridge(
            "nyc-manhattan-bridge",
            "Manhattan Bridge",
            BridgeStyle::BeauxArtsSuspension,
            BridgeMaterial::PaintedSteel,
            &[
                (-73.99490, 40.71485),
                (-73.99264, 40.71083),
                (-73.99149, 40.70881),
                (-73.98944, 40.70512),
                (-73.98828, 40.70308),
                (-73.98632, 40.69978),
            ],
            &[(-73.99149, 40.70881), (-73.98944, 40.70512)],
            &[(-73.99264, 40.71083), (-73.98828, 40.70308)],
            36.0,
            7.6,
            42.0,
            15.0,
            2,
            false,
            4,
            &[0.35, 0.65],
            102.0,
            44.0,
            44.0,
            Some([126, 158, 184]),
        ),
    ]
}

fn nyc_midtown_bridges() -> Vec<BridgeSpec> {
    vec![
        make_bridge(
            "nyc-williamsburg-bridge",
            "Williamsburg Bridge",
            BridgeStyle::LatticeSuspension,
            BridgeMaterial::PaintedSteel,
            &[
                (-73.98150, 40.71660),
                (-73.97703, 40.71509),
                (-73.97479, 40.71442),
                (-73.96943, 40.71279),
                (-73.96725, 40.71208),
                (-73.96160, 40.71050),
            ],
            &[(-73.97479, 40.71442), (-73.96943, 40.71279)],
            &[(-73.97703, 40.71509), (-73.96725, 40.71208)],
            36.0,
            8.0,
            41.0,
            14.0,
            2,
            false,
            4,
            &[0.34, 0.66],
            94.0,
            42.0,
            42.8,
            Some([128, 134, 140]),
        ),
        make_bridge(
            "nyc-queensboro-bridge",
            "Ed Koch Queensboro Bridge",
            BridgeStyle::CantileverTruss,
            BridgeMaterial::PaintedSteel,
            &[
                (-73.9619, 40.7594),
                (-73.9585, 40.7579),
                (-73.9554, 40.7566),
                (-73.9518, 40.7550),
                (-73.9488, 40.7537),
                (-73.9452, 40.7522),
                (-73.9408, 40.7508),
            ],
            &[
                (-73.9585, 40.7579),
                (-73.9554, 40.7566),
                (-73.9518, 40.7550),
                (-73.9488, 40.7537),
            ],
            &[(-73.9619, 40.7594), (-73.9408, 40.7508)],
            30.0,
            9.0,
            41.0,
            18.0,
            2,
            false,
            0,
            &[0.22, 0.39, 0.56, 0.72],
            107.0,
            32.0,
            44.0,
            Some([118, 124, 130]),
        ),
    ]
}

fn nyc_upper_bridges() -> Vec<BridgeSpec> {
    vec![
        make_bridge(
            "nyc-rfk-harlem-bridge",
            "Robert F. Kennedy Bridge",
            BridgeStyle::Viaduct,
            BridgeMaterial::PaintedSteel,
            &[(-73.9288, 40.8022), (-73.9202, 40.7978)],
            &[],
            &[],
            28.0,
            6.0,
            22.0,
            14.0,
            1,
            false,
            0,
            &[],
            55.0,
            30.0,
            24.0,
            Some([116, 124, 132]),
        ),
        make_bridge(
            "nyc-high-bridge",
            "High Bridge",
            BridgeStyle::SteelArch,
            BridgeMaterial::GothicStone,
            &[(-73.9316, 40.8428), (-73.9265, 40.8414)],
            &[],
            &[],
            8.0,
            3.0,
            42.0,
            38.0,
            1,
            true,
            0,
            &[],
            44.0,
            10.0,
            40.0,
            Some([148, 136, 118]),
        ),
        make_bridge(
            "nyc-george-washington-bridge",
            "George Washington Bridge",
            BridgeStyle::LatticeSuspension,
            BridgeMaterial::PaintedSteel,
            &[
                (-73.9632, 40.8536),
                (-73.9577, 40.8525),
                (-73.9477, 40.8505),
                (-73.9412, 40.8492),
            ],
            &[(-73.9577, 40.8525), (-73.9477, 40.8505)],
            &[(-73.9632, 40.8536), (-73.9412, 40.8492)],
            36.0,
            9.0,
            65.0,
            42.0,
            2,
            false,
            4,
            &[0.29, 0.71],
            184.0,
            44.0,
            74.0,
            Some([152, 160, 168]),
        ),
    ]
}

fn global_bridges() -> Vec<BridgeSpec> {
    vec![
        make_bridge(
            "us-sf-golden-gate",
            "Golden Gate Bridge",
            BridgeStyle::LatticeSuspension,
            BridgeMaterial::PaintedSteel,
            &[
                (-122.4783, 37.8075),
                (-122.4785, 37.8199),
                (-122.4787, 37.8323),
            ],
            &[(-122.4784, 37.8139), (-122.4786, 37.8258)],
            &[],
            27.4,
            7.6,
            67.0,
            45.0,
            1,
            false,
            2,
            &[0.26, 0.74],
            227.4,
            32.0,
            76.0,
            Some([188, 66, 48]),
        ),
        make_bridge(
            "uk-london-tower-bridge",
            "Tower Bridge",
            BridgeStyle::GothicSuspension,
            BridgeMaterial::GothicStone,
            &[(-0.0762, 51.5037), (-0.0754, 51.5055), (-0.0746, 51.5073)],
            &[],
            &[],
            18.0,
            4.0,
            14.0,
            9.0,
            1,
            false,
            2,
            &[0.34, 0.66],
            65.0,
            24.0,
            18.0,
            None,
        ),
        make_bridge(
            "jp-tokyo-rainbow-bridge",
            "Rainbow Bridge",
            BridgeStyle::BeauxArtsSuspension,
            BridgeMaterial::Concrete,
            &[
                (139.7586, 35.6378),
                (139.7631, 35.6366),
                (139.7677, 35.6353),
            ],
            &[],
            &[],
            29.0,
            6.5,
            52.0,
            20.0,
            2,
            false,
            2,
            &[0.28, 0.72],
            126.0,
            34.0,
            58.0,
            None,
        ),
    ]
}
