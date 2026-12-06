use earth3d_core::{
    CameraPreset, ImageryLayer, NetworkStats, RegionStats, VectorGeometry, VectorLayerInfo,
    ViewerHints,
};
use serde_json::Value;

use super::*;

fn vector_layer(id: &str) -> VectorLayerInfo {
    VectorLayerInfo {
        id: id.to_string(),
        description: String::new(),
        geometry: VectorGeometry::Line,
        minzoom: 10,
        maxzoom: 15,
        feature_count: 1,
        fields: Vec::new(),
    }
}

fn manifest(layers: &[&str], imagery: Option<Vec<ImageryLayer>>) -> RegionManifest {
    RegionManifest {
        schema_version: 2,
        region_id: "rotterdam-centre".to_string(),
        created_utc: "2026-12-04T00:00:00Z".to_string(),
        license: "ODbL-1.0".to_string(),
        attribution: "3DBAG, OpenStreetMap contributors".to_string(),
        bounds: [4.465, 51.903, 4.500, 51.925],
        footprint: Vec::new(),
        sources: Vec::new(),
        artifacts: Vec::new(),
        stats: RegionStats {
            building_count: 1,
            building_part_count: 0,
            airport_clipped_count: 0,
            max_height_m: 30.0,
            pmtiles_tile_count: 1,
            tiles3d_glb_count: 1,
            network: NetworkStats::default(),
        },
        vector_layers: layers.iter().map(|id| vector_layer(id)).collect(),
        build: None,
        viewer: imagery.map(|imagery| ViewerHints {
            origin: [4.4825, 51.914],
            terrain_bounds: [4.45, 51.89, 4.51, 51.93],
            imagery,
            presets: vec![CameraPreset {
                id: "overview".to_string(),
                label: "Overview".to_string(),
                target: [4.4825, 51.914, 0.0],
                camera: [4.4825, 51.900, 900.0],
            }],
            city_model: Vec::new(),
        }),
    }
}

fn layer_ids(style: &Value) -> Vec<&str> {
    style["layers"]
        .as_array()
        .expect("layers")
        .iter()
        .filter_map(|l| l["id"].as_str())
        .collect()
}

#[test]
fn style_layers_follow_the_vector_layers_the_manifest_lists() {
    let full = manifest(
        &[
            "buildings",
            "water",
            "roads",
            "bridges",
            "tunnels",
            "tunnel_portals",
            "trees",
        ],
        Some(Vec::new()),
    );
    let style = region_style(&full, "../data/rotterdam-centre/buildings.pmtiles");
    let ids = layer_ids(&style);
    let at = |id: &str| {
        ids.iter()
            .position(|l| *l == id)
            .unwrap_or_else(|| panic!("{id}"))
    };
    assert!(at("water") < at("roads"));
    assert!(
        at("roads") < at("bridges"),
        "bridge decks draw above ground roads"
    );
    assert!(
        at("bridges") < at("roads-bridge"),
        "carriageways draw on their deck"
    );
    assert!(at("roads-bridge") < at("buildings"));
    assert_eq!(
        style["sources"]["earth3d"]["url"],
        "pmtiles://../data/rotterdam-centre/buildings.pmtiles"
    );

    let buildings_only = region_style(&manifest(&["buildings"], Some(Vec::new())), "x.pmtiles");
    assert_eq!(
        layer_ids(&buildings_only),
        ["background", "hillshade", "buildings"]
    );
}

#[test]
fn road_width_is_true_to_ground_scale_at_the_region_latitude() {
    let style = region_style(&manifest(&["roads"], Some(Vec::new())), "x.pmtiles");
    let road = style["layers"]
        .as_array()
        .and_then(|layers| layers.iter().find(|l| l["id"] == "roads"))
        .expect("roads layer");
    let width = road["paint"]["line-width"].as_array().expect("interpolate");
    assert_eq!(width[0], "interpolate");
    assert_eq!(width[1], serde_json::json!(["exponential", 2]));
    // Stop at z20: ["max", min, ["+", extra, ["*", width_m, px_per_m]]].
    let z20 = width.iter().position(|v| *v == 20).expect("z20 stop");
    let px_per_m = width[z20 + 1][2][2][2].as_f64().expect("scale");
    let expected = f64::from(1_u32 << 20) / (78_271.516_964 * 51.914_f64.to_radians().cos());
    assert!(
        (px_per_m - expected).abs() < 1e-3,
        "{px_per_m} vs {expected}"
    );
    assert_eq!(road["paint"]["line-color"][0], "match");
}

#[test]
fn imagery_comes_from_the_manifest_and_bearing_from_its_first_preset() {
    let pdok = ImageryLayer {
        id: "pdok-luchtfoto-hr".to_string(),
        url_template: "https://example.test/{z}/{x}/{y}.jpeg".to_string(),
        min_zoom: 0,
        max_zoom: 21,
        bounds: Some([3.2, 50.7, 7.3, 53.6]),
        attribution: "PDOK".to_string(),
    };
    let style = region_style(&manifest(&["buildings"], Some(vec![pdok])), "x.pmtiles");
    let source = &style["sources"]["imagery-pdok-luchtfoto-hr"];
    assert_eq!(source["tiles"][0], "https://example.test/{z}/{x}/{y}.jpeg");
    assert_eq!(source["maxzoom"], 21);
    assert!(layer_ids(&style).contains(&"imagery-pdok-luchtfoto-hr"));
    // The preset camera stands due south of its target, looking north.
    assert_eq!(style["bearing"], 0.0);
    assert_eq!(style["center"], serde_json::json!([4.4825, 51.914]));
}

#[test]
fn a_manifest_without_viewer_hints_gets_registry_imagery_for_its_bounds() {
    let style = region_style(&manifest(&["buildings"], None), "x.pmtiles");
    assert!(style["sources"]["imagery-pdok-luchtfoto-hr"].is_object());
    assert!(style["sources"]["imagery-nyc-orthos-2024"].is_null());
}

#[test]
fn coverage_style_keeps_built_and_candidate_symbols_apart() {
    let style = coverage_globe_style("../data/coverage_regions.geojson");
    assert_eq!(style["projection"]["type"], "globe");
    assert_eq!(
        style["sources"]["coverage"]["data"],
        "../data/coverage_regions.geojson"
    );
    let ids = layer_ids(&style);
    for id in [
        "built-fill",
        "built-outline",
        "built-pin",
        "candidate-outline",
        "candidate-ring",
    ] {
        assert!(ids.contains(&id), "{id}");
    }
    let filters: Vec<String> = style["layers"]
        .as_array()
        .expect("layers")
        .iter()
        .filter(|l| l["source"] == "coverage")
        .map(|l| l["filter"].to_string())
        .collect();
    assert!(
        filters
            .iter()
            .all(|f| f.contains("built") != f.contains("candidate"))
    );
}
