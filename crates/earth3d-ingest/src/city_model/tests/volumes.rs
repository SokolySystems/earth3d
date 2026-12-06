//! Tilesets whose tiles are bounded by spheres and oriented boxes, placed by tile transforms
//! and filled with glTF 2.0 models, planned and indexed from an offline cache.

use draco_core::{
    DataType, EncoderBuffer, EncoderOptions, FaceIndex, GeometryAttributeType, Mesh, MeshEncoder,
    PointAttribute, PointIndex,
};
use earth3d_core::{CityModelDelivery, CityModelRole, HeightReference};
use serde_json::{Value, json};

use super::fixtures::{Offline, b3dm, ecef, glb, read_json};
use super::{BASE, area, layer, source};
use crate::city_model::plan::{Nested, UpAxis, plan_mirror, plan_tileset};
use crate::city_model::vertices::model_vertices;
use crate::city_model::{CityModelError, index_upstream_layer};

/// Centre of [`area`].
const HERE: (f64, f64) = (4.48, 51.91);

fn seed_json(offline: &Offline, name: &str, doc: &Value) {
    offline.seed(
        &format!("{BASE}/{name}"),
        &serde_json::to_vec(doc).expect("json"),
    );
}

/// Column-major matrix taking east-north-up metres at a geodetic point to earth-centred ones.
fn east_north_up(lon_deg: f64, lat_deg: f64, height: f64) -> Vec<f64> {
    let (lon, lat) = (lon_deg.to_radians(), lat_deg.to_radians());
    let east = [-lon.sin(), lon.cos(), 0.0];
    let north = [-lat.sin() * lon.cos(), -lat.sin() * lon.sin(), lat.cos()];
    let up = [lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()];
    let origin = ecef(lon_deg, lat_deg, height);
    [east, north, up, origin]
        .iter()
        .zip([0.0, 0.0, 0.0, 1.0])
        .flat_map(|(column, w)| [column[0], column[1], column[2], w])
        .collect()
}

fn floats(positions: &[[f32; 3]]) -> Vec<u8> {
    positions
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

/// A glTF 2.0 model of one primitive whose positions are a plain accessor.
fn plain_model(positions: &[[f32; 3]]) -> Vec<u8> {
    let bin = floats(positions);
    let json = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
        "buffers": [{ "byteLength": bin.len() }],
        "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": bin.len() }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": positions.len(),
                        "type": "VEC3" }]
    });
    glb(&json, &bin)
}

/// The Draco stream of one triangle fan over `positions`.
fn draco_stream(positions: &[[f32; 3]]) -> Vec<u8> {
    let mut mesh = Mesh::new();
    let mut attribute = PointAttribute::new();
    attribute.init(
        GeometryAttributeType::Position,
        3,
        DataType::Float32,
        false,
        positions.len(),
    );
    attribute.buffer_mut().write(0, &floats(positions));
    mesh.add_attribute(attribute);
    mesh.set_num_points(positions.len());
    mesh.set_num_faces(positions.len() - 2);
    for i in 0..positions.len() - 2 {
        let corner = |n: usize| PointIndex(u32::try_from(n).expect("index"));
        mesh.set_face(
            FaceIndex(u32::try_from(i).expect("index")),
            [corner(0), corner(i + 1), corner(i + 2)],
        );
    }
    let mut encoder = MeshEncoder::new();
    encoder.set_mesh(mesh);
    let mut out = EncoderBuffer::new();
    encoder
        .encode(&EncoderOptions::new(), &mut out)
        .expect("encode");
    out.data().to_vec()
}

/// A glTF 2.0 model whose one primitive is the Draco `stream`, the way exporters write it:
/// accessors without buffer views and the stream named by the extension.
fn draco_model(stream: &[u8], count: usize) -> Vec<u8> {
    let json = json!({
        "asset": { "version": "2.0" },
        "extensionsUsed": ["KHR_draco_mesh_compression"],
        "extensionsRequired": ["KHR_draco_mesh_compression"],
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{
            "attributes": { "POSITION": 1 }, "indices": 0, "mode": 4,
            "extensions": { "KHR_draco_mesh_compression": {
                "bufferView": 0, "attributes": { "POSITION": 0 }
            } }
        }] }],
        "buffers": [{ "byteLength": stream.len() }],
        "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": stream.len() }],
        "accessors": [
            { "componentType": 5123, "count": (count - 2) * 3, "type": "SCALAR" },
            { "componentType": 5126, "count": count, "type": "VEC3" }
        ]
    });
    glb(&json, stream)
}

/// Four corners of a 1 m square `up` metres along the model's Y axis.
fn square(up: f32) -> [[f32; 3]; 4] {
    [
        [-0.5, up, -0.5],
        [0.5, up, -0.5],
        [0.5, up, 0.5],
        [-0.5, up, 0.5],
    ]
}

fn sphere_at(lon: f64, lat: f64, height: f64, radius: f64) -> Value {
    let [x, y, z] = ecef(lon, lat, height);
    json!({ "sphere": [x, y, z, radius] })
}

/// A sphere-bounded tree: a root over the whole city, a tile over the area with a Draco
/// model centred 120 m up, and a tile 40 km away whose content is never seeded.
fn seed_sphere_tileset(offline: &Offline) {
    let doc = json!({
        "asset": { "version": "1.0", "gltfUpAxis": "Y" },
        "geometricError": 2000.0,
        "root": {
            "boundingVolume": sphere_at(4.7, 51.9, 0.0, 40_000.0),
            "geometricError": 64.0,
            "refine": "REPLACE",
            "children": [
                { "boundingVolume": sphere_at(HERE.0, HERE.1, 120.0, 400.0),
                  "geometricError": 8.0, "content": { "uri": "Data/here.b3dm" } },
                { "boundingVolume": sphere_at(5.06, 51.9, 0.0, 400.0),
                  "geometricError": 8.0, "content": { "uri": "Data/far.b3dm" } }
            ]
        }
    });
    seed_json(offline, "tileset.json", &doc);
    let corners = square(0.0);
    let model = draco_model(&draco_stream(&corners), corners.len());
    let centre = ecef(HERE.0, HERE.1, 120.0);
    offline.seed(
        &format!("{BASE}/Data/here.b3dm"),
        &b3dm(
            &json!({ "BATCH_LENGTH": 0, "RTC_CENTER": centre }),
            &Value::Null,
            &model,
        ),
    );
}

#[test]
fn sphere_volumes_are_planned_as_the_regions_that_contain_them() {
    let offline = Offline::new("sphere_plan");
    seed_sphere_tileset(&offline);
    let url = format!("{BASE}/tileset.json");
    let plan = plan_tileset(&offline.cache, &url, area(), Nested::Inline)
        .expect("plan")
        .expect("root");
    assert_eq!(plan.up_axis, UpAxis::Y);
    assert!(!plan.is_transformed());
    assert_eq!(plan.root.children.len(), 1, "the far tile is dropped");

    let tile = &plan.root.children[0];
    assert_eq!(
        tile.content_url.as_deref(),
        Some(format!("{BASE}/Data/here.b3dm").as_str())
    );
    let extent = tile.extent();
    assert!(extent.contains_point(HERE.0, HERE.1));
    // 400 m is 0.0036° of latitude and 0.0058° of longitude here.
    let (half_lat, half_lon) = (
        0.5 * (extent.max_lat - extent.min_lat),
        0.5 * (extent.max_lon - extent.min_lon),
    );
    assert!((0.0035..0.0038).contains(&half_lat), "{half_lat}");
    assert!((0.0057..0.0060).contains(&half_lon), "{half_lon}");
    assert!((tile.region[4] + 280.0).abs() < 0.01 && (tile.region[5] - 520.0).abs() < 0.01);
}

#[test]
fn a_sphere_bounded_draco_mesh_is_indexed_and_its_ground_measured() {
    let offline = Offline::new("sphere_index");
    seed_sphere_tileset(&offline);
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

    assert_eq!(indexed.tile_count, 1);
    let ground = indexed.ground_height_m.expect("ground height");
    // The model is offset from its centre along earth-centred axes, so its corners straddle
    // the centre's 120 m.
    assert!((ground - 120.0).abs() < 1.0, "{ground}");
    let [low, high] = indexed.height_range_m.expect("height range");
    assert!((low - 112.0).abs() < 1.0 && (high - 128.0).abs() < 1.0);

    let tileset = read_json(&out.join("tileset.json"));
    assert!(
        tileset["asset"].get("gltfUpAxis").is_none(),
        "Y is the default"
    );
    let tile = &tileset["root"]["children"][0];
    assert_eq!(tile["content"]["uri"], format!("{BASE}/Data/here.b3dm"));
    let region = tile["boundingVolume"]["region"].as_array().expect("region");
    assert_eq!(region.len(), 6, "the index bounds every tile by a region");
    assert_eq!(region[4].as_f64(), Some(low), "sphere heights are clamped");
    assert!(tile["boundingVolume"].get("sphere").is_none());
}

/// A tree placed by a root transform: local east-north-up metres at the centre of the area,
/// 50 m up. Tiles are bounded by boxes in that frame, and the model is Z-up.
fn seed_transformed_box_tileset(offline: &Offline) {
    let slab = |east: f64| {
        json!({ "box": [east, 0.0, 25.0, 300.0, 0.0, 0.0, 0.0, 300.0, 0.0,
                                           0.0, 0.0, 25.0] })
    };
    let doc = json!({
        "asset": { "version": "1.0", "gltfUpAxis": "Z" },
        "geometricError": 500.0,
        "root": {
            "transform": east_north_up(HERE.0, HERE.1, 50.0),
            "boundingVolume": { "box": [0.0, 0.0, 25.0, 30_000.0, 0.0, 0.0,
                                         0.0, 30_000.0, 0.0, 0.0, 0.0, 25.0] },
            "geometricError": 32.0,
            "children": [
                { "boundingVolume": slab(0.0), "geometricError": 4.0,
                  "content": { "uri": "here.b3dm" } },
                { "boundingVolume": slab(25_000.0), "geometricError": 4.0,
                  "content": { "uri": "far.b3dm" } }
            ]
        }
    });
    seed_json(offline, "tileset.json", &doc);
    // Z-up: the square lies 7 m above the frame's origin.
    let corners = [
        [-10.0_f32, -10.0, 7.0],
        [10.0, -10.0, 7.0],
        [10.0, 10.0, 7.0],
        [-10.0, 10.0, 7.0],
    ];
    offline.seed(
        &format!("{BASE}/here.b3dm"),
        &b3dm(
            &json!({ "BATCH_LENGTH": 0 }),
            &Value::Null,
            &plain_model(&corners),
        ),
    );
}

#[test]
fn box_volumes_follow_the_tile_transform_into_the_index() {
    let offline = Offline::new("box_index");
    seed_transformed_box_tileset(&offline);
    let url = format!("{BASE}/tileset.json");
    let plan = plan_tileset(&offline.cache, &url, area(), Nested::Inline)
        .expect("plan")
        .expect("root");
    assert_eq!(plan.up_axis, UpAxis::Z);
    assert!(plan.is_transformed());
    assert_eq!(
        plan.root.children.len(),
        1,
        "the slab 25 km east is dropped"
    );
    let tile = &plan.root.children[0];
    assert!(tile.transform.is_none(), "only the root is transformed");
    let extent = tile.extent();
    // 300 m is 0.0027° of latitude and 0.0044° of longitude here.
    assert!(
        (extent.max_lat - HERE.1 - 0.0027).abs() < 0.0001,
        "{extent:?}"
    );
    assert!(
        (HERE.0 - extent.min_lon - 0.0044).abs() < 0.0001,
        "{extent:?}"
    );
    // The slab spans 50 m to 100 m at its centre; its corners stand 14 mm higher.
    assert!((tile.region[4] - 50.0).abs() < 0.2, "{}", tile.region[4]);
    assert!((tile.region[5] - 100.0).abs() < 0.2, "{}", tile.region[5]);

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
    let ground = indexed.ground_height_m.expect("ground height");
    assert!((ground - 57.0).abs() < 0.1, "{ground}");

    let tileset = read_json(&out.join("tileset.json"));
    assert_eq!(tileset["asset"]["gltfUpAxis"], "Z");
    let placed: Vec<f64> = tileset["root"]["transform"]
        .as_array()
        .expect("the transform still places the publisher's content")
        .iter()
        .filter_map(Value::as_f64)
        .collect();
    // Trigonometry differs in the last bit between platforms' maths libraries, so the
    // matrix is compared within a micrometre rather than bit for bit.
    let expected = east_north_up(HERE.0, HERE.1, 50.0);
    assert_eq!(placed.len(), expected.len());
    for (got, want) in placed.iter().zip(expected.iter()) {
        assert!((got - want).abs() < 1e-6, "{got} vs {want}");
    }
    assert!(tileset["root"]["children"][0].get("transform").is_none());

    let mirrored = plan_mirror(&offline.cache, &url, area());
    assert!(
        matches!(mirrored, Err(CityModelError::Unsupported { .. })),
        "a mirror does not translate tile transforms"
    );
}

#[test]
fn a_volume_of_no_known_form_is_refused() {
    let offline = Offline::new("no_volume");
    let doc = json!({
        "asset": { "version": "1.1" },
        "geometricError": 10.0,
        "root": { "boundingVolume": { "extensions": { "3DTILES_bounding_volume_S2": {} } },
                  "geometricError": 10.0 }
    });
    seed_json(&offline, "tileset.json", &doc);
    let url = format!("{BASE}/tileset.json");
    let refused = plan_tileset(&offline.cache, &url, area(), Nested::Inline);
    assert!(matches!(refused, Err(CityModelError::Unsupported { .. })));
}

#[test]
fn draco_positions_are_decoded_and_a_damaged_stream_is_an_error() {
    let corners = square(3.5);
    let stream = draco_stream(&corners);
    let model = model_vertices(&draco_model(&stream, corners.len()), "t").expect("decode");
    assert_eq!(model.centre, None);
    let vertices = model.positions;
    assert_eq!(vertices.len(), corners.len());
    for corner in corners {
        let found = vertices.iter().any(|v| {
            v.iter()
                .zip(corner)
                .all(|(a, b)| (a - f64::from(b)).abs() < 0.05)
        });
        assert!(found, "{corner:?} in {vertices:?}");
    }

    for cut in [stream.len() / 2, 12, 3] {
        let damaged = model_vertices(&draco_model(&stream[..cut], corners.len()), "t");
        assert!(
            matches!(damaged, Err(CityModelError::Content { .. })),
            "cut at {cut}"
        );
    }
}
