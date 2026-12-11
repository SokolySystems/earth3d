mod check;
mod documents;
mod fixtures;
mod i3s;
mod rehost;
mod untextured;
mod volumes;

use earth3d_core::{
    BuildingClass, BuildingRecord, CityModelDelivery, CityModelFormat, CityModelLayer,
    CityModelRole, CityModelSource, GeoBbox, HeightReference, RoofShape, SourceTier,
};
use serde_json::{Value, json};

use self::fixtures::{
    Offline, b3dm, cmpt, ecef, legacy_glb, read_json, region, technique_glb, vctr,
};
use super::container::{InstancedGltf, InstancedModel, unwrap_tile};
use super::glb::Gltf;
use super::instances::read_instances;
use super::legacy_gltf::LegacyGltf;
use super::plan::{Nested, plan_tileset, resolve_url};
use super::*;

const BASE: &str = "https://tiles.example.test/model";
const AREA: [f64; 4] = [4.47, 51.90, 4.49, 51.92];

fn area() -> GeoBbox {
    GeoBbox::new(AREA[0], AREA[1], AREA[2], AREA[3]).expect("bbox")
}

fn source(height_reference: HeightReference) -> CityModelSource {
    CityModelSource {
        id: "test-model",
        coverage: &[],
        license: "Test licence",
        attribution: "Test Municipality",
        reference: "https://example.test/terms",
        height_reference,
        layers: &[],
    }
}

fn layer(role: CityModelRole, delivery: CityModelDelivery) -> CityModelLayer {
    CityModelLayer {
        role,
        delivery,
        format: CityModelFormat::Tiles3d,
        tileset_url: "https://tiles.example.test/model/tileset.json",
        error_scale: 1.0,
    }
}

/// Root document → nested document → one batched tile inside the area, beside a tile far
/// outside it whose content is never seeded.
fn seed_nested_tileset(offline: &Offline, tile: &[u8]) {
    let root = json!({
        "asset": { "version": "1.0" },
        "geometricError": 500.0,
        "root": {
            "boundingVolume": { "region": region(4.0, 51.0, 5.0, 52.0, [0.0, 100.0]) },
            "geometricError": 200.0,
            "children": [
                { "boundingVolume": { "region": region(4.47, 51.90, 4.49, 51.92, [0.0, 100.0]) },
                  "geometricError": 50.0, "content": { "url": "sub/nested.json" } },
                { "boundingVolume": { "region": region(4.9, 51.0, 5.0, 51.1, [0.0, 100.0]) },
                  "geometricError": 50.0, "content": { "uri": "far/away.b3dm" } }
            ]
        }
    });
    let nested = json!({
        "asset": { "version": "1.0" },
        "geometricError": 50.0,
        "root": {
            "boundingVolume": { "region": region(4.47, 51.90, 4.49, 51.92, [0.0, 100.0]) },
            "geometricError": 0.0,
            "refine": "REPLACE",
            "content": { "uri": "tiles/a.b3dm" }
        }
    });
    offline.seed(
        &format!("{BASE}/tileset.json"),
        &serde_json::to_vec(&root).expect("json"),
    );
    offline.seed(
        &format!("{BASE}/sub/nested.json"),
        &serde_json::to_vec(&nested).expect("json"),
    );
    offline.seed(&format!("{BASE}/sub/tiles/a.b3dm"), tile);
}

#[test]
fn composites_are_unwrapped_and_payloads_without_a_gltf_form_counted() {
    let glb = technique_glb();
    let tile = cmpt(&[
        b3dm(&json!({ "BATCH_LENGTH": 1 }), &Value::Null, &glb),
        vctr(),
    ]);
    let payloads = unwrap_tile(&tile, "t").expect("unwrap");
    assert_eq!(payloads.batched.len(), 1);
    assert_eq!(payloads.skipped, 1);
    assert_eq!(
        payloads.batched.first().map(|m| m.glb),
        Some(glb.as_slice())
    );
    assert!(unwrap_tile(b"b3d", "t").is_err(), "truncated header");
}

#[test]
fn a_nested_legacy_tileset_is_mirrored_as_placed_gltf_tiles() {
    let offline = Offline::new("mirror");
    let origin = ecef(4.48, 51.91, 0.0);
    let tile = b3dm(
        &json!({ "BATCH_LENGTH": 1, "RTC_CENTER": origin }),
        &json!({ "id": ["building-7"] }),
        &technique_glb(),
    );
    seed_nested_tileset(&offline, &cmpt(&[tile, vctr()]));
    let out = offline.out_dir();
    let mirrored = mirror_city_model_layer(
        &offline.cache,
        &source(HeightReference::SeaLevelOnEllipsoid),
        &layer(CityModelRole::Buildings, CityModelDelivery::Mirror),
        area(),
        &out,
        &[],
    )
    .expect("mirror")
    .expect("tiles over the area");

    assert_eq!(mirrored.tile_count, 1);
    assert_eq!(mirrored.feature_count, 1);
    assert_eq!(mirrored.skipped_payloads, 1);
    assert!(mirrored.footprint.covers(4.480_044, 51.909_975));
    assert!(!mirrored.footprint.covers(4.4850, 51.9150));

    let tileset = read_json(&out.join("tileset.json"));
    assert_eq!(tileset["asset"]["version"], "1.1");
    assert_eq!(tileset["root"]["refine"], "REPLACE");
    let kept = tileset["root"]["children"].as_array().expect("children");
    assert_eq!(kept.len(), 1, "the tile outside the area is not kept");
    let placed = &kept[0]["children"][0];
    assert_eq!(placed["content"]["uri"], "tiles/sub/tiles/a.glb");
    assert_eq!(placed["geometricError"], 0.0);
    let translation: Vec<f64> = placed["transform"]
        .as_array()
        .expect("transform")
        .iter()
        .skip(12)
        .take(3)
        .filter_map(Value::as_f64)
        .collect();
    assert_eq!(translation, origin);

    let glb = std::fs::read(out.join("tiles/sub/tiles/a.glb")).expect("tile");
    let gltf = Gltf::parse(&glb, "a.glb").expect("glTF 2.0");
    let json = &gltf.json;
    assert_eq!(json["scenes"].as_array().map(Vec::len), Some(1));
    assert_eq!(json["asset"]["copyright"], "Test Municipality");
    let material = &json["materials"][0];
    assert!(material.get("extensions").is_none());
    assert_eq!(material["pbrMetallicRoughness"]["metallicFactor"], 0.0);
    assert_eq!(
        material["pbrMetallicRoughness"]["baseColorFactor"],
        json!([0.5, 0.25, 0.125, 1.0])
    );
    let used = json["extensionsUsed"].as_array().expect("extensionsUsed");
    assert!(!used.iter().any(|e| e == "KHR_techniques_webgl"));
    assert!(used.iter().any(|e| e == "EXT_mesh_features"));
    let attributes = &json["meshes"][0]["primitives"][0]["attributes"];
    assert!(attributes.get("_BATCHID").is_none());
    assert!(attributes.get("_FEATURE_ID_0").is_some());
    assert_eq!(json["extras"]["featureIds"], json!(["building-7"]));
}

#[test]
fn a_model_on_another_height_datum_is_refused_for_object_layers() {
    let offline = Offline::new("datum");
    let refused = mirror_city_model_layer(
        &offline.cache,
        &source(HeightReference::Ellipsoidal),
        &layer(CityModelRole::Buildings, CityModelDelivery::Mirror),
        area(),
        &offline.out_dir(),
        &[],
    );
    assert!(matches!(refused, Err(CityModelError::Unsupported { .. })));
}

#[test]
fn inline_planning_grafts_nested_documents_and_drops_tiles_outside() {
    let offline = Offline::new("plan");
    seed_nested_tileset(&offline, b"unused");
    let url = format!("{BASE}/tileset.json");
    let plan = plan_tileset(&offline.cache, &url, area(), Nested::Inline)
        .expect("plan")
        .expect("root");
    let contents = plan.root.contents();
    assert_eq!(contents.len(), 1);
    assert_eq!(contents[0].0, format!("{BASE}/sub/tiles/a.b3dm"));
    assert!(contents[0].1, "finest level");

    let elsewhere = GeoBbox::new(10.0, 10.0, 10.1, 10.1).expect("bbox");
    let none = plan_tileset(&offline.cache, &url, elsewhere, Nested::Inline).expect("plan");
    assert!(none.is_none());
}

/// Root reference → document whose root has a model, a child that refers to a deeper
/// document (never seeded) and garbage region heights.
fn seed_photomesh(offline: &Offline, height: f64) {
    let volume = |heights| json!({ "region": region(4.47, 51.90, 4.49, 51.92, heights) });
    let root = json!({
        "asset": { "version": "1.0" },
        "geometricError": 400.0,
        "root": { "boundingVolume": volume([-5000.0, 9000.0]), "geometricError": 400.0,
                  "content": { "uri": "top.json" } }
    });
    let top = json!({
        "asset": { "version": "1.0" },
        "geometricError": 64.0,
        "root": {
            "boundingVolume": volume([-5000.0, 9000.0]),
            "geometricError": 32.0,
            "content": { "uri": "a.b3dm" },
            "children": [{ "boundingVolume": volume([-5000.0, 9000.0]),
                           "geometricError": 16.0, "content": { "uri": "deep/deeper.json" } }]
        }
    });
    let model = legacy_glb(ecef(4.48, 51.91, height));
    offline.seed(
        &format!("{BASE}/tileset.json"),
        &serde_json::to_vec(&root).expect("json"),
    );
    offline.seed(
        &format!("{BASE}/top.json"),
        &serde_json::to_vec(&top).expect("json"),
    );
    offline.seed(
        &format!("{BASE}/a.b3dm"),
        &b3dm(&json!({ "BATCH_LENGTH": 0 }), &Value::Null, &model),
    );
}

#[test]
fn an_upstream_index_points_at_the_publisher_and_leaves_deep_documents_referenced() {
    let offline = Offline::new("index");
    seed_photomesh(&offline, 200.0);
    let out = offline.out_dir();
    let indexed = index_upstream_layer(
        &offline.cache,
        &source(HeightReference::Ellipsoidal),
        &layer(CityModelRole::Mesh, CityModelDelivery::Upstream),
        area(),
        &out,
    )
    .expect("index")
    .expect("tiles over the area");

    assert_eq!(indexed.tile_count, 1, "references are not counted as tiles");
    let ground = indexed.ground_height_m.expect("ground height");
    assert!((ground - 200.0).abs() < 12.0, "{ground}");
    let [low, high] = indexed.height_range_m.expect("height range");
    assert!(low < 200.0 && high > 200.0, "{low}..{high}");
    assert!(high - low < 2.0 * 32.0 + 25.0, "{low}..{high}");

    let tileset = read_json(&out.join("tileset.json"));
    assert_eq!(tileset["asset"]["version"], "1.0");
    let model = &tileset["root"]["children"][0];
    assert_eq!(model["content"]["uri"], format!("{BASE}/a.b3dm"));
    assert_eq!(
        model["children"][0]["content"]["uri"],
        format!("{BASE}/deep/deeper.json")
    );
    let heights = &model["boundingVolume"]["region"];
    assert_eq!(
        heights[4].as_f64(),
        Some(low),
        "garbage heights are clamped"
    );
    assert_eq!(heights[5].as_f64(), Some(high));
    assert!(!out.join("tiles").exists(), "nothing is copied");
}

#[test]
fn legacy_binary_gltf_yields_its_vertices_and_origin() {
    let center = ecef(4.83, 45.76, 170.0);
    let glb = legacy_glb(center);
    assert!(LegacyGltf::is_legacy(&glb));
    assert!(!LegacyGltf::is_legacy(&technique_glb()));
    let gltf = LegacyGltf::parse(&glb, "t").expect("parse");
    assert_eq!(gltf.rtc_center(), Some(center));
    assert_eq!(
        gltf.positions(),
        [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 0.0, -10.0]]
    );
    assert!(LegacyGltf::parse(&glb[..18], "t").is_err());
}

fn instanced(feature_table: Value, binary: &[u8]) -> InstancedModel<'_> {
    InstancedModel {
        feature_table,
        feature_binary: binary,
        model: InstancedGltf::Uri("tree.glb".to_string()),
    }
}

#[test]
fn instance_positions_are_offset_by_the_tile_centre() {
    let binary: Vec<u8> = [1.0_f32, 2.0, 3.0, 4.0, 5.0, 6.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let table = json!({
        "INSTANCES_LENGTH": 2,
        "RTC_CENTER": [100.0, 200.0, 300.0],
        "POSITION": { "byteOffset": 0 }
    });
    let instances = read_instances(&instanced(table, &binary), "t").expect("instances");
    assert_eq!(
        instances.positions,
        [[101.0, 202.0, 303.0], [104.0, 205.0, 306.0]]
    );
    assert_eq!(instances.scales, [[1.0; 3]; 2]);

    let east_north_up = json!({
        "INSTANCES_LENGTH": 2, "POSITION": { "byteOffset": 0 }, "EAST_NORTH_UP": true
    });
    assert!(matches!(
        read_instances(&instanced(east_north_up, &binary), "t"),
        Err(CityModelError::Unsupported { .. })
    ));
    let short = json!({ "INSTANCES_LENGTH": 3, "POSITION": { "byteOffset": 0 } });
    assert!(read_instances(&instanced(short, &binary), "t").is_err());
}

fn block(lon: f64, lat: f64) -> BuildingRecord {
    let d = 0.0004;
    let ring = [
        (lon, lat),
        (lon + d, lat),
        (lon + d, lat + d),
        (lon, lat + d),
    ]
    .map(|(lon, lat)| json!({ "lon": lon, "lat": lat }));
    serde_json::from_value(json!({
        "id": format!("{lon},{lat}"),
        "tier": SourceTier::Tier0Landmark,
        "source": "test",
        "footprint": { "exterior": ring, "interiors": [] },
        "height_m": 20.0,
        "floor_height_m": 3.5,
        "roof_shape": RoofShape::default(),
        "roof_rgb": [120, 120, 120],
        "facade_style_id": 0,
        "class": BuildingClass::default()
    }))
    .expect("building")
}

#[test]
fn generated_features_under_mirrored_geometry_are_dropped_and_the_rest_kept() {
    let mut raster = FootprintRaster::new(area());
    let (w, s, e, n) = (4.4800, 51.9100, 4.4804, 51.9104);
    raster.mark_triangle([(w, s), (e, s), (e, n)]);
    raster.mark_triangle([(w, s), (e, n), (w, n)]);
    assert!(raster.covered_m2() > 500.0);

    let mut buildings = vec![block(4.4800, 51.9100), block(4.4850, 51.9150)];
    assert_eq!(drop_replaced_buildings(&mut buildings, &raster), 1);
    assert_eq!(buildings.len(), 1);
    assert_eq!(buildings[0].id, "4.485,51.915");

    let tile = GeoBbox::new(4.47, 51.90, 4.48, 51.91).expect("bbox");
    let mut trees = vec![
        [4.475, 51.905, 8.0, 3.0, 0.0],
        [4.485, 51.915, 8.0, 3.0, 0.0],
    ];
    assert_eq!(drop_replaced_trees(&mut trees, &[tile]), 1);
    assert_eq!(trees.len(), 1);
}

#[test]
fn tile_paths_follow_the_publisher_inside_its_directory_and_hash_elsewhere() {
    let tileset = "https://h.example.test/a/tileset.json";
    assert_eq!(
        tile_rel_path(tileset, "https://h.example.test/a/data/7/3.b3dm?v=2"),
        "tiles/data/7/3.glb"
    );
    let outside = tile_rel_path(tileset, "https://other.example.test/x/3.b3dm");
    assert!(outside.starts_with("tiles/") && outside.ends_with(".glb"));
    assert!(!outside.contains("other"));
    let odd = tile_rel_path(tileset, "https://h.example.test/a/data/a%20b.b3dm");
    assert!(!odd.contains('%'));

    assert_eq!(
        resolve_url("https://h.example.test/a/b/t.json?k=1", "../c/d.b3dm"),
        "https://h.example.test/a/c/d.b3dm"
    );
    assert_eq!(
        resolve_url("https://h.example.test/a/t.json", "/root.b3dm"),
        "https://h.example.test/root.b3dm"
    );
    assert_eq!(
        resolve_url(
            "https://h.example.test/a/t.json",
            "https://o.example.test/x.json"
        ),
        "https://o.example.test/x.json"
    );
}
