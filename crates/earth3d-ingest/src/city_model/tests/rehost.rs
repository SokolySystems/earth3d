//! A rehosted layer: what the walk lists for a region across nested documents, and the
//! region's index turned to the copy.

use serde_json::{Value, json};

use super::fixtures::{Offline, b3dm, ecef, legacy_glb, read_json, region};
use super::{BASE, area, layer, source};
use crate::city_model::error::CityModelError;
use crate::city_model::rehost::{plan_rehost, point_index_at_copy, rehost_index};
use crate::city_model::upstream::index_upstream_layer;
use earth3d_core::{CityModelDelivery, CityModelRole, HeightReference, TilesetJson};

const COPY: &str = "../../../mirrors/test-model/mesh";

fn inside() -> Value {
    json!({ "region": region(4.47, 51.90, 4.49, 51.92, [0.0, 300.0]) })
}

fn outside() -> Value {
    json!({ "region": region(4.90, 51.00, 5.00, 51.10, [0.0, 300.0]) })
}

fn document(root: &Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "asset": { "version": "1.0" }, "geometricError": 64.0, "root": root
    }))
    .expect("json")
}

/// The shape photomesh publishers use. The root document refers to `top.json`, which no
/// model precedes; its root has a model and three references below it: `cells/c1`, over the
/// area, `cells/far`, away from it and never seeded, and `cells/c2`, whose referring tile
/// lies over the area while the document's own root does not. `c1` holds a tile over the
/// area and one away from it.
fn seed_nested_mesh(offline: &Offline) {
    let seed = |path: &str, bytes: &[u8]| offline.seed(&format!("{BASE}/{path}"), bytes);
    let model = b3dm(
        &json!({ "BATCH_LENGTH": 0 }),
        &Value::Null,
        &legacy_glb(ecef(4.48, 51.91, 200.0)),
    );
    seed(
        "tileset.json",
        &document(&json!({
            "boundingVolume": inside(), "geometricError": 400.0,
            "content": { "uri": "top.json" }
        })),
    );
    seed(
        "top.json",
        &document(&json!({
            "boundingVolume": inside(), "geometricError": 32.0,
            // Some exporters write both spellings of the address side by side.
            "content": { "uri": "a.b3dm", "url": "a.b3dm" },
            "children": [
                { "boundingVolume": inside(), "geometricError": 16.0,
                  "content": { "uri": "cells/c1/tileset.json" } },
                { "boundingVolume": outside(), "geometricError": 16.0,
                  "content": { "uri": "cells/far/tileset.json" } },
                { "boundingVolume": inside(), "geometricError": 16.0,
                  "content": { "uri": "cells/c2/tileset.json" } }
            ]
        })),
    );
    seed(
        "cells/c1/tileset.json",
        &document(&json!({
            "boundingVolume": inside(), "geometricError": 8.0,
            "content": { "uri": "u0.b3dm" },
            "children": [
                { "boundingVolume": inside(), "geometricError": 0.0,
                  "content": { "uri": "u1.b3dm" } },
                { "boundingVolume": outside(), "geometricError": 0.0,
                  "content": { "uri": "u2.b3dm" } }
            ]
        })),
    );
    seed(
        "cells/c2/tileset.json",
        &document(&json!({
            "boundingVolume": outside(), "geometricError": 8.0,
            "content": { "uri": "v0.b3dm" }
        })),
    );
    for path in ["a.b3dm", "cells/c1/u0.b3dm", "cells/c1/u1.b3dm"] {
        seed(path, &model);
    }
}

fn mesh_layer() -> earth3d_core::CityModelLayer {
    layer(CityModelRole::Mesh, CityModelDelivery::Rehost)
}

fn rels(offline: &Offline) -> Vec<String> {
    plan_rehost(&offline.cache, &mesh_layer(), area())
        .expect("plan")
        .expect("tiles over the area")
        .objects
        .into_iter()
        .map(|object| object.rel)
        .collect()
}

#[test]
fn the_walk_lists_the_tiles_over_the_region_and_the_documents_its_index_leads_to() {
    let offline = Offline::new("rehost_walk");
    seed_nested_mesh(&offline);
    let plan = plan_rehost(&offline.cache, &mesh_layer(), area())
        .expect("plan")
        .expect("tiles over the area");
    assert_eq!((plan.tile_count, plan.document_count), (3, 2));
    let listed: Vec<(&str, &str)> = plan
        .objects
        .iter()
        .map(|object| (object.rel.as_str(), object.url.as_str()))
        .collect();
    assert_eq!(
        listed,
        [
            ("a.b3dm", "https://tiles.example.test/model/a.b3dm"),
            (
                "cells/c1/tileset.json",
                "https://tiles.example.test/model/cells/c1/tileset.json"
            ),
            (
                "cells/c1/u0.b3dm",
                "https://tiles.example.test/model/cells/c1/u0.b3dm"
            ),
            (
                "cells/c1/u1.b3dm",
                "https://tiles.example.test/model/cells/c1/u1.b3dm"
            ),
            // Fetched by a viewer through the index although none of its tiles is kept.
            (
                "cells/c2/tileset.json",
                "https://tiles.example.test/model/cells/c2/tileset.json"
            ),
        ],
        "top.json is written into the index, and nothing away from the area is listed"
    );

    let elsewhere = earth3d_core::GeoBbox::new(10.0, 10.0, 10.1, 10.1).expect("bbox");
    let none = plan_rehost(&offline.cache, &mesh_layer(), elsewhere).expect("plan");
    assert!(none.is_none());
}

#[test]
fn signed_grid_numbers_in_file_names_keep_their_plus_signs() {
    let offline = Offline::new("rehost_plus");
    let model = b3dm(
        &json!({ "BATCH_LENGTH": 0 }),
        &Value::Null,
        &legacy_glb(ecef(4.48, 51.91, 200.0)),
    );
    offline.seed(
        &format!("{BASE}/Data/Tile_+223_+100/Tile_+223_+100_L17.b3dm"),
        &model,
    );
    offline.seed(
        &format!("{BASE}/tileset.json"),
        &document(&json!({
            "boundingVolume": inside(), "geometricError": 32.0,
            "content": { "uri": "Data/Tile_+223_+100/Tile_+223_+100_L17.b3dm" }
        })),
    );
    let plan = plan_rehost(&offline.cache, &mesh_layer(), area())
        .expect("plan")
        .expect("tiles over the area");
    let kept: Vec<&str> = plan.objects.iter().map(|o| o.rel.as_str()).collect();
    assert_eq!(kept, ["Data/Tile_+223_+100/Tile_+223_+100_L17.b3dm"]);
}

#[test]
fn a_query_stays_out_of_the_copied_path_and_cannot_tell_two_files_apart() {
    let model = b3dm(
        &json!({ "BATCH_LENGTH": 0 }),
        &Value::Null,
        &legacy_glb(ecef(4.48, 51.91, 200.0)),
    );
    let seed = |name: &str, uris: [&str; 2]| {
        let offline = Offline::new(name);
        for uri in uris {
            offline.seed(&format!("{BASE}/{uri}"), &model);
        }
        offline.seed(
            &format!("{BASE}/tileset.json"),
            &document(&json!({
                "boundingVolume": inside(), "geometricError": 32.0,
                "content": { "uri": uris[0] },
                "children": [{
                    "boundingVolume": inside(), "geometricError": 0.0,
                    "content": { "uri": uris[1] }
                }]
            })),
        );
        plan_rehost(&offline.cache, &mesh_layer(), area())
    };

    let plan = seed(
        "rehost_query",
        ["mesh_21.b3dm?id=21&x=4.5", "1505/mesh_7.b3dm?id=7"],
    )
    .expect("plan")
    .expect("tiles over the area");
    let kept: Vec<(&str, &str)> = plan
        .objects
        .iter()
        .map(|o| (o.rel.as_str(), o.url.as_str()))
        .collect();
    assert_eq!(
        kept,
        [
            (
                "1505/mesh_7.b3dm",
                "https://tiles.example.test/model/1505/mesh_7.b3dm?id=7"
            ),
            (
                "mesh_21.b3dm",
                "https://tiles.example.test/model/mesh_21.b3dm?id=21&x=4.5"
            ),
        ]
    );

    let clash = seed("rehost_query_clash", ["a.b3dm?lod=1", "a.b3dm?lod=2"]);
    assert!(
        matches!(clash, Err(CityModelError::Unsupported { .. })),
        "{clash:?}"
    );
}

#[test]
fn a_file_outside_the_tileset_directory_is_refused_instead_of_renamed() {
    for uri in [
        "https://cdn.example.test/elsewhere/a.b3dm",
        "../sibling/a.b3dm",
        "odd%20name.b3dm",
    ] {
        let offline = Offline::new("rehost_outside");
        offline.seed(
            &format!("{BASE}/tileset.json"),
            &document(&json!({
                "boundingVolume": inside(), "geometricError": 32.0,
                "content": { "uri": uri }
            })),
        );
        let refused = plan_rehost(&offline.cache, &mesh_layer(), area());
        assert!(
            matches!(refused, Err(CityModelError::Unsupported { .. })),
            "{uri}: {refused:?}"
        );
    }
}

fn index_uris(tile: &Value, out: &mut Vec<String>) {
    if let Some(uri) = tile["content"]["uri"].as_str() {
        out.push(uri.to_string());
    }
    for child in tile["children"].as_array().into_iter().flatten() {
        index_uris(child, out);
    }
}

#[test]
fn the_index_is_turned_to_the_copy_only_when_the_copy_holds_what_it_names() {
    let offline = Offline::new("rehost_index");
    seed_nested_mesh(&offline);
    let out = offline.out_dir();
    index_upstream_layer(
        &offline.cache,
        &source(HeightReference::Ellipsoidal),
        &mesh_layer(),
        area(),
        &out,
    )
    .expect("index")
    .expect("tiles over the area");
    let url = mesh_layer().tileset_url;
    let before = std::fs::read(out.join("tileset.json")).expect("index");

    let copied = rels(&offline);
    let lacking = |rel: &str| rel != "cells/c2/tileset.json" && copied.iter().any(|c| c == rel);
    let refused = rehost_index(&out, url, COPY, &lacking);
    assert!(
        matches!(&refused, Err(CityModelError::Tileset { reason, .. }) if reason.contains("cells/c2/tileset.json")),
        "{refused:?}"
    );
    assert_eq!(
        std::fs::read(out.join("tileset.json")).expect("index"),
        before,
        "an incomplete copy leaves the index naming the publisher"
    );

    let holds = |rel: &str| copied.iter().any(|c| c == rel);
    assert_eq!(rehost_index(&out, url, COPY, &holds).expect("turned"), 3);
    let mut uris = Vec::new();
    index_uris(&read_json(&out.join("tileset.json"))["root"], &mut uris);
    uris.sort();
    assert_eq!(
        uris,
        [
            format!("{COPY}/a.b3dm"),
            format!("{COPY}/cells/c1/tileset.json"),
            format!("{COPY}/cells/c2/tileset.json"),
        ]
    );
    for uri in &uris {
        let rel = uri.strip_prefix(&format!("{COPY}/")).expect("copy uri");
        assert!(holds(rel), "{rel} is named by the index and not planned");
    }

    let turned = std::fs::read(out.join("tileset.json")).expect("index");
    assert_eq!(rehost_index(&out, url, COPY, &holds).expect("again"), 0);
    assert_eq!(
        std::fs::read(out.join("tileset.json")).expect("index"),
        turned
    );
}

#[test]
fn turning_an_index_keeps_everything_but_the_publishers_uris() {
    let offline = Offline::new("rehost_point");
    seed_nested_mesh(&offline);
    let out = offline.out_dir();
    index_upstream_layer(
        &offline.cache,
        &source(HeightReference::Ellipsoidal),
        &mesh_layer(),
        area(),
        &out,
    )
    .expect("index")
    .expect("tiles over the area");
    let bytes = std::fs::read(out.join("tileset.json")).expect("index");
    let published: TilesetJson = serde_json::from_slice(&bytes).expect("tileset");
    let mut turned = published.clone();
    let named = point_index_at_copy(&mut turned, mesh_layer().tileset_url, "https://s.test/m/")
        .expect("turned");
    assert_eq!(named.len(), 3);
    assert_eq!(
        turned.root.children[0]
            .content
            .as_ref()
            .map(|c| c.uri.as_str()),
        Some("https://s.test/m/a.b3dm")
    );

    fn strip(tile: &mut earth3d_core::TilesetTile) {
        tile.content = None;
        tile.children.iter_mut().for_each(strip);
    }
    let (mut a, mut b) = (published, turned);
    strip(&mut a.root);
    strip(&mut b.root);
    assert_eq!(
        a, b,
        "volumes, errors, refinement and transforms are untouched"
    );
}
