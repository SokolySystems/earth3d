//! A mirrored building without photo texture gives way to the generated building on its
//! ground, in every level of detail, and stays where nothing is generated.

use std::collections::HashMap;

use earth3d_core::{CityModelDelivery, CityModelRole, HeightReference};
use serde_json::{Value, json};

use super::fixtures::{Offline, b3dm, ecef, glb, region};
use super::{BASE, area, block, layer, source};
use crate::city_model::frame::primitive_triangles;
use crate::city_model::glb::Gltf;
use crate::city_model::{UntexturedFeatures, drop_replaced_buildings, mirror_city_model_layer};

/// South-west corners of the three buildings; each is the square [`block`] lays out.
const PLAIN_COVERED: (f64, f64) = (4.4800, 51.9100);
const PLAIN_OPEN: (f64, f64) = (4.4850, 51.9150);
const PHOTO: (f64, f64) = (4.4760, 51.9060);
const SIDE_DEG: f64 = 0.0004;

/// The roof of a building as two unindexed triangles, in glTF coordinates around `origin`.
fn roof((lon, lat): (f64, f64), origin: [f64; 3]) -> Vec<f32> {
    let (e, n) = (lon + SIDE_DEG, lat + SIDE_DEG);
    [(lon, lat), (e, lat), (e, n), (lon, lat), (e, n), (lon, n)]
        .iter()
        .flat_map(|&(lon, lat)| {
            let p = ecef(lon, lat, 20.0);
            let [x, y, z] = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
            // A tile's Z-up `(x, y, z)` is glTF's Y-up `(x, z, -y)`.
            [x as f32, z as f32, -y as f32]
        })
        .collect()
}

/// A batched tile with one plain-colour primitive and one textured primitive, each a list of
/// roofs with the object id they belong to. `ids` is the batch table.
fn batched(plain: &[((f64, f64), &str)], photo: &[((f64, f64), &str)], ids: &[&str]) -> Vec<u8> {
    let origin = ecef(4.48, 51.91, 0.0);
    let floats = |roofs: &[((f64, f64), &str)]| {
        let positions: Vec<f32> = roofs.iter().flat_map(|(at, _)| roof(*at, origin)).collect();
        let batches: Vec<f32> = roofs
            .iter()
            .flat_map(|(_, id)| [ids.iter().position(|i| i == id).expect("id") as f32; 6])
            .collect();
        (positions, batches)
    };
    let (plain_positions, plain_ids) = floats(plain);
    let (photo_positions, photo_ids) = floats(photo);
    let parts = [&plain_positions, &plain_ids, &photo_positions, &photo_ids];
    let bin: Vec<u8> = parts
        .iter()
        .flat_map(|part| part.iter().flat_map(|v| v.to_le_bytes()))
        .collect();
    let mut offset = 0;
    let views: Vec<Value> = parts
        .iter()
        .map(|part| {
            let view = json!({ "buffer": 0, "byteOffset": offset, "byteLength": part.len() * 4 });
            offset += part.len() * 4;
            view
        })
        .collect();
    let (plain_count, photo_count) = (plain.len() * 6, photo.len() * 6);
    let json = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [
            { "attributes": { "POSITION": 0, "_BATCHID": 1 }, "material": 0 },
            { "attributes": { "POSITION": 2, "_BATCHID": 3 }, "material": 1 }
        ] }],
        "materials": [
            { "pbrMetallicRoughness": { "baseColorFactor": [0.8, 0.8, 0.8, 1.0] } },
            { "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } }
        ],
        "textures": [{ "source": 0 }],
        "images": [{ "uri": "facade.jpg" }],
        "buffers": [{ "byteLength": bin.len() }],
        "bufferViews": views,
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": plain_count, "type": "VEC3" },
            { "bufferView": 1, "componentType": 5126, "count": plain_count, "type": "SCALAR" },
            { "bufferView": 2, "componentType": 5126, "count": photo_count, "type": "VEC3" },
            { "bufferView": 3, "componentType": 5126, "count": photo_count, "type": "SCALAR" }
        ]
    });
    b3dm(
        &json!({ "BATCH_LENGTH": ids.len(), "RTC_CENTER": origin }),
        &json!({ "id": ids }),
        &glb(&json, &bin),
    )
}

/// The three buildings: two untextured ones and a photographed one. `ids` gives the batch
/// table order, which differs between levels of detail as tile-local batch ids do.
fn tile(ids: [&str; 3]) -> Vec<u8> {
    batched(
        &[(PLAIN_COVERED, "plain-covered"), (PLAIN_OPEN, "plain-open")],
        &[(PHOTO, "photo")],
        &ids,
    )
}

fn seed_tileset(offline: &Offline, coarse: &[u8], fine: &[u8]) {
    let volume = json!({ "region": region(4.47, 51.90, 4.49, 51.92, [0.0, 100.0]) });
    let tileset = json!({
        "asset": { "version": "1.0" },
        "geometricError": 50.0,
        "root": {
            "boundingVolume": volume, "geometricError": 10.0, "refine": "REPLACE",
            "content": { "uri": "coarse.b3dm" },
            "children": [{
                "boundingVolume": volume, "geometricError": 0.0,
                "content": { "uri": "fine.b3dm" }
            }]
        }
    });
    offline.seed(
        &format!("{BASE}/tileset.json"),
        &serde_json::to_vec(&tileset).expect("json"),
    );
    offline.seed(&format!("{BASE}/coarse.b3dm"), coarse);
    offline.seed(&format!("{BASE}/fine.b3dm"), fine);
}

/// A coarse tile refined by a fine one, both showing the same three buildings.
fn seed_two_levels(offline: &Offline) {
    seed_tileset(
        offline,
        &tile(["photo", "plain-open", "plain-covered"]),
        &tile(["plain-covered", "photo", "plain-open"]),
    );
}

/// Triangles each object id has in a mirrored tile.
fn triangles_by_id(path: &std::path::Path) -> HashMap<String, usize> {
    let gltf = Gltf::parse(&std::fs::read(path).expect("tile"), "tile").expect("glTF");
    let ids: Vec<String> = gltf.json["extras"]["featureIds"]
        .as_array()
        .expect("ids")
        .iter()
        .filter_map(|id| id.as_str().map(str::to_string))
        .collect();
    let mut out = HashMap::new();
    for prim in gltf.json["meshes"][0]["primitives"]
        .as_array()
        .expect("primitives")
    {
        let features = prim["attributes"]["_FEATURE_ID_0"]
            .as_u64()
            .and_then(|i| gltf.read_accessor(i as usize))
            .expect("feature ids");
        for tri in primitive_triangles(&gltf, prim, features.len()) {
            let feature = features[tri[0]][0] as usize;
            *out.entry(ids[feature].clone()).or_insert(0) += 1;
        }
    }
    out
}

fn centre((lon, lat): (f64, f64)) -> (f64, f64) {
    (lon + SIDE_DEG / 2.0, lat + SIDE_DEG / 2.0)
}

#[test]
fn an_untextured_feature_gives_way_to_the_generated_building_on_its_ground() {
    let offline = Offline::new("untextured");
    seed_two_levels(&offline);
    let out = offline.out_dir();
    let mut generated = vec![
        block(PLAIN_COVERED.0, PLAIN_COVERED.1),
        block(PHOTO.0, PHOTO.1),
    ];
    let mirrored = mirror_city_model_layer(
        &offline.cache,
        &source(HeightReference::SeaLevelOnEllipsoid),
        &layer(CityModelRole::Buildings, CityModelDelivery::Mirror),
        area(),
        &out,
        &generated,
    )
    .expect("mirror")
    .expect("tiles over the area");

    assert_eq!(
        mirrored.untextured,
        UntexturedFeatures {
            total: 2,
            replaced: 1,
            cut: 0
        }
    );
    assert_eq!(mirrored.untextured.kept(), 1);
    assert_eq!(
        mirrored.feature_count, 2,
        "the fine tile draws two features"
    );
    let covers = |point: (f64, f64)| mirrored.footprint.covers(point.0, point.1);
    assert!(covers(centre(PHOTO)));
    assert!(
        covers(centre(PLAIN_OPEN)),
        "kept where nothing is generated"
    );
    assert!(!covers(centre(PLAIN_COVERED)), "left out of the footprint");

    // Exactly one building per plot: the generated one only where the mirrored one left.
    assert_eq!(
        drop_replaced_buildings(&mut generated, &mirrored.footprint),
        1
    );
    assert_eq!(generated.len(), 1);
    assert_eq!(generated[0].id, block(PLAIN_COVERED.0, PLAIN_COVERED.1).id);

    // The same choice in both levels of detail, though their batch ids differ.
    for name in ["coarse", "fine"] {
        let shown = triangles_by_id(&out.join(format!("tiles/{name}.glb")));
        assert_eq!(shown.get("photo"), Some(&2), "{name}");
        assert_eq!(shown.get("plain-open"), Some(&2), "{name}");
        assert_eq!(shown.get("plain-covered"), None, "{name}");
    }
}

#[test]
fn without_generated_buildings_every_feature_is_mirrored() {
    let offline = Offline::new("untextured_none");
    seed_two_levels(&offline);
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

    assert_eq!(mirrored.untextured, UntexturedFeatures::default());
    assert_eq!(mirrored.feature_count, 3);
    let shown = triangles_by_id(&out.join("tiles/fine.glb"));
    assert_eq!(shown.values().sum::<usize>(), 6);
}

#[test]
fn a_primitive_emptied_by_the_removal_is_taken_out() {
    let offline = Offline::new("untextured_all");
    seed_two_levels(&offline);
    let out = offline.out_dir();
    // Generated buildings on every plot: both plain features leave, the photographed stays.
    let generated = vec![
        block(PLAIN_COVERED.0, PLAIN_COVERED.1),
        block(PLAIN_OPEN.0, PLAIN_OPEN.1),
    ];
    let mirrored = mirror_city_model_layer(
        &offline.cache,
        &source(HeightReference::SeaLevelOnEllipsoid),
        &layer(CityModelRole::Buildings, CityModelDelivery::Mirror),
        area(),
        &out,
        &generated,
    )
    .expect("mirror")
    .expect("tiles over the area");

    assert_eq!(mirrored.untextured.replaced, 2);
    let gltf = Gltf::parse(
        &std::fs::read(out.join("tiles/fine.glb")).expect("tile"),
        "t",
    )
    .expect("glTF");
    let primitives: &Value = &gltf.json["meshes"][0]["primitives"];
    assert_eq!(
        primitives.as_array().map(Vec::len),
        Some(1),
        "the emptied plain-colour primitive is taken out"
    );
}

#[test]
fn an_untextured_feature_wider_than_the_generated_building_is_cut_back_to_the_rest() {
    let offline = Offline::new("untextured_cut");
    // One plain feature over three plots in a row; a generated building stands on the first.
    let plots = [0.0, 1.0, 2.0].map(|i| (PLAIN_COVERED.0 + i * SIDE_DEG, PLAIN_COVERED.1));
    let wide = plots.map(|plot| (plot, "wide"));
    let tile = batched(&wide, &[(PHOTO, "photo")], &["wide", "photo"]);
    seed_tileset(&offline, &tile, &tile);
    let out = offline.out_dir();
    let mut generated = vec![block(PLAIN_COVERED.0, PLAIN_COVERED.1)];
    let mirrored = mirror_city_model_layer(
        &offline.cache,
        &source(HeightReference::SeaLevelOnEllipsoid),
        &layer(CityModelRole::Buildings, CityModelDelivery::Mirror),
        area(),
        &out,
        &generated,
    )
    .expect("mirror")
    .expect("tiles over the area");

    assert_eq!(
        mirrored.untextured,
        UntexturedFeatures {
            total: 1,
            replaced: 0,
            cut: 1
        }
    );
    let covers = |point: (f64, f64)| mirrored.footprint.covers(point.0, point.1);
    assert!(
        !covers(centre(plots[0])),
        "cut away under the generated building"
    );
    assert!(covers(centre(plots[1])));
    assert!(covers(centre(plots[2])));
    assert_eq!(
        drop_replaced_buildings(&mut generated, &mirrored.footprint),
        0,
        "the generated building is drawn where the feature was cut"
    );
    for name in ["coarse", "fine"] {
        let shown = triangles_by_id(&out.join(format!("tiles/{name}.glb")));
        assert_eq!(shown.get("wide"), Some(&4), "{name}");
        assert_eq!(shown.get("photo"), Some(&2), "{name}");
    }
}

#[test]
fn ground_is_measured_on_the_finest_tiles_past_the_region_edge() {
    let offline = Offline::new("untextured_edge");
    seed_two_levels(&offline);
    // A region holding only the east third of the photographed building; the tile reaches
    // past it.
    let edge = PHOTO.0 + SIDE_DEG * 0.7;
    let region = earth3d_core::GeoBbox::new(edge, 51.90, 4.49, 51.92).expect("bbox");
    let mirrored = mirror_city_model_layer(
        &offline.cache,
        &source(HeightReference::SeaLevelOnEllipsoid),
        &layer(CityModelRole::Buildings, CityModelDelivery::Mirror),
        region,
        &offline.out_dir(),
        &[],
    )
    .expect("mirror")
    .expect("tiles over the area");

    let mut generated = vec![block(PHOTO.0, PHOTO.1)];
    assert_eq!(
        drop_replaced_buildings(&mut generated, &mirrored.footprint),
        1,
        "a generated building straddling the edge is replaced by the mirrored one under it"
    );
}
