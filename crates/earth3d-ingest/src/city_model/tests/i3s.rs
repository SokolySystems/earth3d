//! A layer published as an I3S scene layer: its nodes over a region mirrored as glTF tiles
//! that stand where the service places them, and the layers a mirror refuses.

use std::f64::consts::PI;

use serde_json::{Value, json};

use super::fixtures::{Offline, ecef, read_json};
use super::{area, source};
use crate::city_model::check::{CheckStatus, Probes, check_layer};
use crate::city_model::error::CityModelError;
use crate::city_model::frame::y_up_to_z_up;
use crate::city_model::glb::Gltf;
use crate::city_model::mirror_city_model_layer;
use earth3d_core::{
    CityModelDelivery, CityModelFormat, CityModelLayer, CityModelRole, CityModelSource, GeoBbox,
    HeightReference,
};

const LAYER: &str = "https://scene.example.test/rest/services/City/SceneServer/layers/0";
const LEAF: [f64; 3] = [4.4801, 51.9101, 12.0];
/// Corner offsets from the leaf's centre: degrees east, degrees north, metres up.
const CORNERS: [[f32; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [1e-4, 0.0, 0.0],
    [0.0, 1e-4, 5.0],
    [1e-4, 1e-4, 5.0],
];

fn scene_layer() -> CityModelLayer {
    CityModelLayer {
        role: CityModelRole::Mesh,
        delivery: CityModelDelivery::Mirror,
        format: CityModelFormat::I3s,
        tileset_url: LAYER,
        error_scale: 1.0,
    }
}

fn layer_doc(wkid: u32, uncompressed: bool) -> Value {
    let plain = json!({
        "offset": 8,
        "position": { "type": "Float32", "component": 3 },
        "normal": { "type": "Float32", "component": 3 },
        "uv0": { "type": "Float32", "component": 2 },
        "color": { "type": "UInt8", "component": 4 }
    });
    let draco = json!({ "compressedAttributes": { "encoding": "draco" } });
    let buffers = if uncompressed {
        json!([plain, draco])
    } else {
        json!([draco])
    };
    json!({
        "layerType": "IntegratedMesh",
        "spatialReference": { "wkid": wkid, "latestWkid": wkid },
        "nodePages": { "nodesPerPage": 4, "lodSelectionMetricType": "maxScreenThresholdSQ" },
        "geometryDefinitions": [{ "geometryBuffers": buffers }],
        "materialDefinitions": [
            { "doubleSided": true },
            { "pbrMetallicRoughness": { "baseColorTexture": { "textureSetDefinitionId": 0 } } }
        ],
        "textureSetDefinitions": [{ "formats": [
            { "name": "0", "format": "jpg" }, { "name": "0_0_1", "format": "dds" }
        ] }]
    })
}

fn mesh(resource: i64, material: (u32, i64)) -> Value {
    json!({
        "material": { "definition": material.0, "resource": material.1 },
        "geometry": { "definition": 0, "resource": resource, "vertexCount": 6 }
    })
}

/// A root without a model, one coarse node, a leaf inside the area and a leaf far outside
/// it whose files are never seeded.
fn node_page() -> Value {
    let obb = |center: [f64; 3], half: [f64; 3]| json!({ "center": center, "halfSize": half });
    json!({ "nodes": [
        { "index": 0, "obb": obb([4.48, 51.91, 12.0], [800.0, 800.0, 100.0]), "children": [1] },
        { "index": 1, "lodThreshold": 2000.0, "children": [2, 3],
          "obb": obb([4.48, 51.91, 12.0], [300.0, 400.0, 0.0]), "mesh": mesh(10, (0, -1)) },
        { "index": 2, "lodThreshold": 90000.0,
          "obb": obb(LEAF, [30.0, 40.0, 0.0]), "mesh": mesh(20, (1, 20)) },
        { "index": 3, "lodThreshold": 90000.0,
          "obb": obb([4.9, 51.05, 12.0], [30.0, 40.0, 0.0]), "mesh": mesh(30, (1, 30)) }
    ] })
}

/// Two triangles sharing an edge, every corner written out as I3S does.
fn geometry(corners: usize) -> Vec<u8> {
    geometry_of(&CORNERS, corners)
}

fn geometry_of(offsets: &[[f32; 3]; 4], corners: usize) -> Vec<u8> {
    let order = [0_usize, 1, 2, 1, 3, 2];
    let mut out = Vec::new();
    out.extend(6_u32.to_le_bytes());
    out.extend(1_u32.to_le_bytes());
    for &i in order.iter().take(corners) {
        out.extend(offsets[i].iter().flat_map(|v| v.to_le_bytes()));
    }
    for _ in 0..corners {
        out.extend([0.0_f32, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()));
    }
    for &i in order.iter().take(corners) {
        let uv = [CORNERS[i][0] * 1e4, CORNERS[i][1] * 1e4];
        out.extend(uv.iter().flat_map(|v| v.to_le_bytes()));
    }
    out.extend(std::iter::repeat_n(255_u8, corners * 4));
    out
}

fn seed(offline: &Offline, doc: &Value, leaf_corners: usize) {
    let put = |path: &str, bytes: &[u8]| offline.seed(&format!("{LAYER}{path}"), bytes);
    put("?f=json", &serde_json::to_vec(doc).expect("json"));
    put(
        "/nodepages/0",
        &serde_json::to_vec(&node_page()).expect("json"),
    );
    put("/nodes/10/geometries/0", &geometry(6));
    put("/nodes/20/geometries/0", &geometry(leaf_corners));
    put(
        "/nodes/20/textures/0",
        &[0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4],
    );
}

fn mirror(offline: &Offline) -> Result<Option<crate::city_model::MirroredLayer>, CityModelError> {
    mirror_city_model_layer(
        &offline.cache,
        &source(HeightReference::SeaLevelOnEllipsoid),
        &scene_layer(),
        area(),
        &offline.out_dir(),
        &[],
    )
}

fn translation(tile: &Value) -> [f64; 3] {
    [12, 13, 14].map(|i| tile["transform"][i].as_f64().expect("translation"))
}

#[test]
fn a_scene_layer_is_mirrored_as_tiles_standing_where_its_nodes_do() {
    let offline = Offline::new("i3s");
    seed(&offline, &layer_doc(4326, true), 6);
    let mirrored = mirror(&offline)
        .expect("mirror")
        .expect("nodes over the area");

    assert_eq!(mirrored.tile_count, 2);
    assert_eq!(mirrored.ground_height_m, Some(LEAF[2]));
    assert!(mirrored.footprint.covers(LEAF[0] + 3e-5, LEAF[1] + 3e-5));
    assert!(!mirrored.footprint.covers(4.4850, 51.9150));

    let tileset = read_json(&offline.out_dir().join("tileset.json"));
    let root = &tileset["root"];
    assert_eq!(root["refine"], "REPLACE");
    assert!(root.get("content").is_none(), "{root}");
    let coarse = &root["children"][0];
    assert_eq!(coarse["content"]["uri"], "tiles/0/nodes/1.glb");
    // A sphere of 500 m that gives way at 2000 square pixels, at 16 pixels of screen error.
    let expected = 16.0 * 2.0 * 500.0 / (2000.0 / (PI * 0.25)).sqrt();
    let stated = coarse["geometricError"].as_f64().expect("error");
    assert!((stated - expected).abs() < 1e-6, "{stated} vs {expected}");
    let kept = coarse["children"].as_array().expect("children");
    assert_eq!(kept.len(), 1, "the node outside the area is not kept");
    let leaf = &kept[0];
    assert_eq!(leaf["content"]["uri"], "tiles/0/nodes/2.glb");
    assert_eq!(leaf["geometricError"], 0.0);

    let glb = std::fs::read(offline.out_dir().join("tiles/0/nodes/2.glb")).expect("tile");
    let gltf = Gltf::parse(&glb, "leaf").expect("glb");
    assert_eq!(gltf.json["asset"]["copyright"], "Test Municipality");
    assert_eq!(gltf.json["images"][0]["mimeType"], "image/jpeg");
    let primitive = &gltf.json["meshes"][0]["primitives"][0];
    let accessor = |key: &Value| usize::try_from(key.as_u64().expect("accessor")).expect("index");
    let positions = gltf
        .read_accessor(accessor(&primitive["attributes"]["POSITION"]))
        .expect("positions");
    assert_eq!(
        positions.len(),
        4,
        "corners shared by triangles are kept once"
    );
    let indices = &gltf.json["accessors"][accessor(&primitive["indices"])];
    assert_eq!(indices["count"], 6);

    // Tile transforms add up to the leaf's origin; its last corner is 1e-4° east and north
    // of the node's centre and 5 m above it.
    let (a, b) = (translation(coarse), translation(leaf));
    let far = y_up_to_z_up([0, 1, 2].map(|i| f64::from(positions[3][i])));
    let stands = [0, 1, 2].map(|i| a[i] + b[i] + far[i]);
    let wanted = ecef(LEAF[0] + 1e-4, LEAF[1] + 1e-4, LEAF[2] + 5.0);
    for (got, want) in stands.iter().zip(wanted) {
        assert!((got - want).abs() < 0.02, "{stands:?} vs {wanted:?}");
    }
}

/// Mesh pyramids state the sphere's diameter in pixels where other layers state its area;
/// read as an area, a diameter would make every node give way far too late.
#[test]
fn a_layer_stating_sphere_diameters_refines_at_the_size_it_states() {
    let offline = Offline::new("i3s_diameter");
    let mut doc = layer_doc(4326, true);
    doc["nodePages"]["lodSelectionMetricType"] = json!("maxScreenThreshold");
    seed(&offline, &doc, 6);
    mirror(&offline)
        .expect("mirror")
        .expect("nodes over the area");

    let tileset = read_json(&offline.out_dir().join("tileset.json"));
    let coarse = &tileset["root"]["children"][0];
    // A sphere of 500 m that gives way at 2000 pixels across, at 16 pixels of screen error.
    let expected = 16.0 * 2.0 * 500.0 / 2000.0;
    let stated = coarse["geometricError"].as_f64().expect("error");
    assert!((stated - expected).abs() < 1e-6, "{stated} vs {expected}");

    let unknown = Offline::new("i3s_unknown_measure");
    doc["nodePages"]["lodSelectionMetricType"] = json!("density-threshold");
    seed(&unknown, &doc, 6);
    let refused = mirror(&unknown);
    assert!(
        matches!(refused, Err(CityModelError::Unsupported { .. })),
        "{refused:?}"
    );
}

#[test]
fn a_scene_layer_the_mirror_cannot_read_whole_is_refused() {
    let projected = Offline::new("i3s_projected");
    seed(&projected, &layer_doc(2154, true), 6);
    let refused = mirror(&projected);
    assert!(
        matches!(refused, Err(CityModelError::Unsupported { .. })),
        "{refused:?}"
    );

    let compressed = Offline::new("i3s_compressed");
    seed(&compressed, &layer_doc(4326, false), 6);
    let refused = mirror(&compressed);
    assert!(
        matches!(refused, Err(CityModelError::Unsupported { .. })),
        "{refused:?}"
    );

    let truncated = Offline::new("i3s_truncated");
    seed(&truncated, &layer_doc(4326, true), 3);
    let refused = mirror(&truncated);
    assert!(
        matches!(refused, Err(CityModelError::Content { .. })),
        "{refused:?}"
    );
}

#[test]
fn a_buffer_written_without_the_normals_it_declares_is_read_as_written() {
    let offline = Offline::new("i3s_no_normals");
    seed(&offline, &layer_doc(4326, true), 6);
    // The leaf's buffer as `geometry` writes it, less its run of normals.
    let whole = geometry(6);
    let (head, rest) = whole.split_at(8 + 6 * 12);
    let bare = [head, &rest[6 * 12..]].concat();
    offline.seed(&format!("{LAYER}/nodes/20/geometries/0"), &bare);
    mirror(&offline)
        .expect("mirror")
        .expect("nodes over the area");

    let declared = Offline::new("i3s_with_normals");
    seed(&declared, &layer_doc(4326, true), 6);
    mirror(&declared)
        .expect("mirror")
        .expect("nodes over the area");
    let tile =
        |run: &Offline| std::fs::read(run.out_dir().join("tiles/0/nodes/2.glb")).expect("tile");
    assert_eq!(tile(&offline), tile(&declared));
}

const COVERAGE: [GeoBbox; 1] = [GeoBbox {
    min_lon: 4.47,
    min_lat: 51.90,
    max_lon: 4.49,
    max_lat: 51.92,
}];

fn checked(offline: &Offline, terrain_m: f64) -> Vec<(&'static str, CheckStatus)> {
    let declared = CityModelSource {
        coverage: &COVERAGE,
        ..source(HeightReference::SeaLevelOnEllipsoid)
    };
    let check = check_layer(
        &Probes {
            cache: &offline.cache,
            allow_origin: &|_| Ok(None),
            terrain_m: &|_, _| Some(terrain_m),
        },
        &declared,
        &scene_layer(),
    );
    check
        .lines
        .iter()
        .map(|line| (line.name, line.status))
        .collect()
}

#[test]
fn the_registry_check_reads_a_scene_layer_as_a_build_would() {
    use CheckStatus::{Fail, Pass, Skipped};
    let offline = Offline::new("i3s_check");
    seed(&offline, &layer_doc(4326, true), 6);
    // The leaf's ground is at 12 m; no cross-origin question is asked of a mirrored layer.
    assert_eq!(
        checked(&offline, 11.0),
        [
            ("tileset", Pass),
            ("coverage", Pass),
            ("content", Pass),
            ("height", Pass)
        ]
    );
    // Sea-level heights are declared, yet the mesh stands 72 m above the terrain.
    assert_eq!(checked(&offline, -60.0).last(), Some(&("height", Fail)));

    let projected = Offline::new("i3s_check_projected");
    seed(&projected, &layer_doc(2154, true), 6);
    assert_eq!(
        checked(&projected, 11.0),
        [
            ("tileset", Fail),
            ("coverage", Skipped),
            ("content", Skipped),
            ("height", Skipped)
        ]
    );
}

#[test]
fn an_estimate_counts_every_tile_and_weighs_the_whole_by_its_sample() {
    use crate::city_model::estimate_scene_layer;

    let offline = Offline::new("i3s_estimate");
    seed(&offline, &layer_doc(4326, true), 6);
    let whole = estimate_scene_layer(&offline.cache, LAYER, area(), 8).expect("estimate");
    assert_eq!((whole.tiles, whole.sampled), (2, 2));
    assert!(whole.sampled_bytes > 0);
    assert_eq!(whole.estimated_bytes(), whole.sampled_bytes);

    let one = estimate_scene_layer(&offline.cache, LAYER, area(), 1).expect("estimate");
    assert_eq!((one.tiles, one.sampled), (2, 1));
    assert_eq!(one.estimated_bytes(), one.sampled_bytes * 2);

    let elsewhere = GeoBbox::new(10.0, 10.0, 10.01, 10.01).expect("bbox");
    let none = estimate_scene_layer(&offline.cache, LAYER, elsewhere, 8).expect("estimate");
    assert_eq!((none.tiles, none.estimated_bytes()), (0, 0));

    let projected = Offline::new("i3s_estimate_projected");
    seed(&projected, &layer_doc(2154, true), 6);
    let refused = estimate_scene_layer(&projected.cache, LAYER, area(), 8);
    let text = refused.expect_err("a projected layer is named").to_string();
    assert!(text.contains("WGS 84"), "{text}");
}

/// Web Mercator metres of a point in degrees.
fn mercator(lon: f64, lat: f64) -> [f64; 2] {
    const R: f64 = 6_378_137.0;
    [
        R * lon.to_radians(),
        R * (PI / 4.0 + lat.to_radians() / 2.0).tan().ln(),
    ]
}

#[test]
fn a_web_mercator_scene_layer_stands_where_its_metres_say() {
    let offline = Offline::new("i3s_mercator");
    let at = |lon: f64, lat: f64| {
        let [x, y] = mercator(lon, lat);
        [x, y, 12.0]
    };
    let obb = |center: [f64; 3], half: [f64; 3]| json!({ "center": center, "halfSize": half });
    let page = json!({ "nodes": [
        { "index": 0, "obb": obb(at(4.48, 51.91), [800.0, 800.0, 100.0]), "children": [1] },
        // Turned a quarter about its first axis, so its second axis stands upright and the
        // third lies level.
        { "index": 1, "lodThreshold": 2000.0, "children": [2, 3],
          "obb": { "center": at(4.48, 51.91), "halfSize": [300.0, 0.0, 400.0],
                   "quaternion": [0.5_f64.sqrt(), 0.0, 0.0, 0.5_f64.sqrt()] },
          "mesh": mesh(10, (0, -1)) },
        { "index": 2, "lodThreshold": 90000.0,
          "obb": obb(at(LEAF[0], LEAF[1]), [30.0, 40.0, 0.0]), "mesh": mesh(20, (1, 20)) },
        { "index": 3, "lodThreshold": 90000.0,
          "obb": obb(at(4.9, 51.05), [30.0, 40.0, 0.0]), "mesh": mesh(30, (1, 30)) }
    ] });
    // Offsets in Mercator metres east and north, metres up.
    let metres = [
        [0.0_f32, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 5.0],
        [10.0, 10.0, 5.0],
    ];
    let put = |path: &str, bytes: &[u8]| offline.seed(&format!("{LAYER}{path}"), bytes);
    let doc = layer_doc(3857, true);
    put("?f=json", &serde_json::to_vec(&doc).expect("json"));
    put("/nodepages/0", &serde_json::to_vec(&page).expect("json"));
    put("/nodes/10/geometries/0", &geometry_of(&metres, 6));
    put("/nodes/20/geometries/0", &geometry_of(&metres, 6));
    put(
        "/nodes/20/textures/0",
        &[0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4],
    );

    let mirrored = mirror(&offline)
        .expect("mirror")
        .expect("nodes over the area");
    assert_eq!(mirrored.tile_count, 2, "the node far outside is not kept");

    let tileset = read_json(&offline.out_dir().join("tileset.json"));
    let coarse = &tileset["root"]["children"][0];
    // The 500 Mercator metres of the box are fewer on the ground at this latitude.
    let on_ground = 500.0 * 51.91_f64.to_radians().cos();
    let expected = 16.0 * 2.0 * on_ground / (2000.0 / (PI * 0.25)).sqrt();
    let stated = coarse["geometricError"].as_f64().expect("error");
    assert!((stated - expected).abs() < 1e-3, "{stated} vs {expected}");

    let leaf = &coarse["children"][0];
    let glb = std::fs::read(offline.out_dir().join("tiles/0/nodes/2.glb")).expect("tile");
    let gltf = Gltf::parse(&glb, "leaf").expect("glb");
    let primitive = &gltf.json["meshes"][0]["primitives"][0];
    let accessor = usize::try_from(
        primitive["attributes"]["POSITION"]
            .as_u64()
            .expect("accessor"),
    )
    .expect("index");
    let positions = gltf.read_accessor(accessor).expect("positions");
    let (a, b) = (translation(coarse), translation(leaf));
    let far = y_up_to_z_up([0, 1, 2].map(|i| f64::from(positions[3][i])));
    let stands = [0, 1, 2].map(|i| a[i] + b[i] + far[i]);
    // Ten Mercator metres east and north of the leaf's centre, back in degrees.
    let [x, y] = mercator(LEAF[0], LEAF[1]);
    let lon = ((x + 10.0) / 6_378_137.0).to_degrees();
    let lat = (2.0 * ((y + 10.0) / 6_378_137.0).exp().atan() - PI / 2.0).to_degrees();
    let wanted = ecef(lon, lat, 17.0);
    for (got, want) in stands.iter().zip(wanted) {
        assert!((got - want).abs() < 0.02, "{stands:?} vs {wanted:?}");
    }
}
