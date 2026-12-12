//! Catalogs compiled from where regions are published instead of from a build directory.

use std::collections::BTreeSet;

use serde_json::Value;

use super::super::mirror::absolutize;
use super::super::remote::tileset_content_uris;
use super::super::store::{directory_prefix, pack_files};
use super::*;
use crate::r2::StoredObject;
use crate::r2::tests::stub_store::{SECRET, StubStore};

fn read_json(path: PathBuf) -> Value {
    serde_json::from_slice(&fs::read(path).expect("read")).expect("json")
}

fn publish(store: &StubStore, slug: &str, bounds: [f64; 4], with_tiles: bool) {
    let json = serde_json::to_vec(&manifest(slug, bounds)).expect("manifest");
    store.put(&format!("earth3d/{slug}/manifest.json"), &json);
    store.put(&format!("earth3d/{slug}/buildings.pmtiles"), b"PMTiles");
    if with_tiles {
        store.put(&format!("earth3d/{slug}/3dtiles/tileset.json"), b"{}");
        store.put(&format!("earth3d/{slug}/3dtiles/tiles/0.glb"), b"glb-bytes");
        store.put(&format!("earth3d/{slug}/trees.json"), b"[]");
    }
}

#[test]
fn store_catalog_lists_every_published_region_from_its_manifest() {
    let store = StubStore::start();
    publish(
        &store,
        "rotterdam-centre",
        [4.465, 51.903, 4.5, 51.925],
        true,
    );
    publish(
        &store,
        "nyc-harbor",
        [-74.048, 40.696, -73.952, 40.772],
        false,
    );
    // Not regions: the catalog's own directories and a prefix whose manifest never arrived.
    store.put("earth3d/data/catalog.json", b"{\"stale\": true}");
    store.put("earth3d/styles/gone.json", b"{}");
    store.put("earth3d/half-published/buildings.pmtiles", b"x");
    store.put("elsewhere/other/manifest.json", b"{}");
    let out = scratch("store_catalog");

    let cat =
        write_store_catalog_bundle(&store.client(SECRET), "/earth3d/", &out, ".").expect("catalog");

    let built: Vec<&str> = cat.built().map(|(e, _)| e.id.as_str()).collect();
    assert_eq!(built, ["nyc-harbor", "rotterdam-centre"]);
    let (harbor, harbor_facts) = cat.built().next().expect("harbor");
    let urls = harbor.urls.as_ref().expect("urls");
    assert_eq!(urls.manifest, "./nyc-harbor/manifest.json");
    assert_eq!(
        urls.tileset_3d, None,
        "a vector-only region advertises no tileset"
    );
    assert_eq!(harbor_facts.tileset_size_bytes, 0);
    let (rotterdam, facts) = cat.built().nth(1).expect("rotterdam");
    let urls = rotterdam.urls.as_ref().expect("urls");
    assert_eq!(
        urls.tileset_3d.as_deref(),
        Some("./rotterdam-centre/3dtiles/tileset.json")
    );
    assert_eq!(
        urls.style.as_deref(),
        Some("./styles/rotterdam-centre.json")
    );
    assert_eq!(
        urls.tilejson.as_deref(),
        Some("./tilejson/rotterdam-centre.json")
    );
    assert_eq!(
        facts.tileset_size_bytes, 11,
        "tileset.json plus its one tile, from the listing"
    );
    assert_eq!(facts.building_count, 42);

    drop(fs::remove_dir_all(&out));
}

#[test]
fn store_catalog_bundle_carries_styles_tilejson_and_schema() {
    let store = StubStore::start();
    publish(
        &store,
        "rotterdam-centre",
        [4.465, 51.903, 4.5, 51.925],
        true,
    );
    let out = scratch("store_bundle");
    write_store_catalog_bundle(&store.client(SECRET), "earth3d", &out, ".").expect("catalog");

    let style = read_json(out.join("styles/rotterdam-centre.json"));
    assert_eq!(
        style["sources"]["earth3d"]["url"],
        "pmtiles://../rotterdam-centre/buildings.pmtiles"
    );
    let tilejson = read_json(out.join("tilejson/rotterdam-centre.json"));
    assert_eq!(tilejson["tilejson"], "3.0.0");
    assert_eq!(tilejson["pmtiles"], "../rotterdam-centre/buildings.pmtiles");
    assert_eq!(tilejson["vector_layers"][0]["id"], "roads");
    assert_eq!(tilejson["bounds"][0], 4.465);
    assert!(out.join("data/catalog.schema.json").is_file());
    assert_eq!(
        read_json(out.join("data/catalog.json"))["$schema"],
        "./catalog.schema.json"
    );

    // With a public base every URL is absolute, for clients on another origin.
    let cat = write_store_catalog_bundle(
        &store.client(SECRET),
        "earth3d",
        &out,
        "https://cdn.example.com/earth3d/",
    )
    .expect("absolute catalog");
    let urls = cat
        .built()
        .next()
        .and_then(|(e, _)| e.urls.clone())
        .expect("urls");
    assert_eq!(
        urls.pmtiles.as_deref(),
        Some("https://cdn.example.com/earth3d/rotterdam-centre/buildings.pmtiles")
    );
    drop(fs::remove_dir_all(&out));
}

#[test]
fn listing_keys_become_files_of_exactly_their_region_directory() {
    let objects = [
        StoredObject {
            key: "earth3d/nyc/manifest.json".into(),
            size_bytes: 3,
            etag: None,
        },
        StoredObject {
            key: "earth3d/nyc/3dtiles/tiles/0.glb".into(),
            size_bytes: 9,
            etag: None,
        },
        StoredObject {
            key: "earth3d/nyc/".into(),
            size_bytes: 0,
            etag: None,
        },
        StoredObject {
            key: "earth3d/nyc-harbor/manifest.json".into(),
            size_bytes: 4,
            etag: None,
        },
    ];
    let files = pack_files(&objects, "earth3d/nyc/");
    assert_eq!(files.len(), 2);
    assert_eq!(files.get("3dtiles/tiles/0.glb"), Some(&9));
    assert_eq!(directory_prefix("/earth3d/"), "earth3d/");
    assert_eq!(directory_prefix("scratch/run-1"), "scratch/run-1/");
    assert_eq!(directory_prefix("/"), "");
}

#[test]
fn a_mirrored_catalog_points_at_the_store_with_absolute_urls() {
    let root = scratch("mirror");
    write_pack(
        &root.join("rotterdam-centre"),
        &manifest("rotterdam-centre", [4.465, 51.903, 4.5, 51.925]),
    );
    let mut cat = build_global_catalog(&root, ".", "").expect("catalog");
    absolutize(
        &mut cat,
        "https://cdn.example.com/earth3d/data/catalog.json",
    );
    assert_eq!(cat.base_url, "https://cdn.example.com/earth3d");
    assert_eq!(
        cat.schema.as_deref(),
        Some("https://cdn.example.com/earth3d/data/catalog.schema.json")
    );
    let urls = cat
        .built()
        .next()
        .and_then(|(e, _)| e.urls.clone())
        .expect("urls");
    assert_eq!(
        urls.manifest,
        "https://cdn.example.com/earth3d/rotterdam-centre/manifest.json"
    );
    assert_eq!(
        urls.style.as_deref(),
        Some("https://cdn.example.com/earth3d/styles/rotterdam-centre.json")
    );
    // URLs that are already absolute are left alone.
    let before = cat.clone();
    absolutize(&mut cat, "https://mirror.example.org/x/data/catalog.json");
    assert_eq!(cat.entries, before.entries);
    drop(fs::remove_dir_all(&root));
}

#[test]
fn mirroring_refuses_a_catalog_without_built_regions() {
    let root = scratch("mirror_empty");
    let published = root.join("published");
    write_catalog_bundle(&root.join("no-regions"), &published, ".", "").expect("empty catalog");
    let catalog_path = published.join("data/catalog.json");
    let err = mirror_catalog(&catalog_path.to_string_lossy(), &root.join("site"))
        .expect_err("empty catalog");
    assert!(matches!(err, PublishError::Catalog { .. }), "{err}");

    write_pack(
        &root.join("regions/rotterdam-centre"),
        &manifest("rotterdam-centre", [4.465, 51.903, 4.5, 51.925]),
    );
    write_catalog_bundle(&root.join("regions"), &published, ".", "").expect("catalog");
    let site = root.join("site");
    let cat = mirror_catalog(&catalog_path.to_string_lossy(), &site).expect("mirror");
    assert_eq!(cat.built().count(), 1);
    let copy = read_json(site.join("data/catalog.json"));
    assert_eq!(copy["base_url"], cat.base_url.as_str());
    let globe = read_json(site.join("styles/coverage_globe.json"));
    assert!(
        globe
            .to_string()
            .contains("../data/coverage_regions.geojson")
    );
    assert!(site.join("data/coverage_regions.geojson").is_file());
    drop(fs::remove_dir_all(&root));
}

#[test]
fn tileset_content_is_collected_through_the_whole_tree() {
    let tileset: Value = serde_json::from_str(
        r#"{"root": {"children": [
            {"content": {"uri": "tiles/0.glb"}},
            {"content": {"uri": "tiles/1.glb"}, "children": [{"content": {"uri": "tiles/2.glb"}}]}
        ]}}"#,
    )
    .expect("tileset");
    let mut uris = Vec::new();
    tileset_content_uris(&tileset["root"], &mut uris);
    assert_eq!(uris, ["tiles/0.glb", "tiles/1.glb", "tiles/2.glb"]);
}

/// Property names of an object schema.
fn schema_properties(schema: &Value) -> BTreeSet<String> {
    schema["properties"]
        .as_object()
        .map(|props| props.keys().cloned().collect())
        .unwrap_or_default()
}

fn keys(value: &Value) -> BTreeSet<String> {
    value
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default()
}

#[test]
fn the_published_json_schema_names_every_field_the_catalog_emits() {
    let root = scratch("schema");
    write_pack(
        &root.join("nyc-manhattan"),
        &manifest("nyc-manhattan", [-74.028, 40.692, -73.908, 40.880]),
    );
    fs::write(root.join("nyc-manhattan/buildings.3tz"), b"3tz").expect("3tz");
    let cat = serde_json::to_value(build_global_catalog(&root, ".", "").expect("catalog"))
        .expect("value");
    let schema: Value = serde_json::from_str(CATALOG_JSON_SCHEMA).expect("schema is JSON");
    let defs = &schema["$defs"];

    assert!(keys(&cat).is_subset(&schema_properties(&schema)));
    let entries = cat["entries"].as_array().expect("entries");
    let built = entries
        .iter()
        .find(|e| e["state"] == "built")
        .expect("built");
    let candidate = entries
        .iter()
        .find(|e| e["state"] == "candidate")
        .expect("candidate");
    for (value, def) in [
        (built, "entry"),
        (candidate, "entry"),
        (&built["urls"], "urls"),
        (&built["built"], "built"),
        (&built["built"]["network"], "built/properties/network"),
        (&candidate["candidate"], "candidate"),
    ] {
        let def_schema = defs.pointer(&format!("/{def}")).expect(def);
        let missing: Vec<_> = keys(value)
            .difference(&schema_properties(def_schema))
            .cloned()
            .collect();
        assert!(missing.is_empty(), "{def}: schema lacks {missing:?}");
        for required in def_schema["required"].as_array().into_iter().flatten() {
            assert!(
                value.get(required.as_str().expect("name")).is_some(),
                "{def}: {required}"
            );
        }
    }
    assert_eq!(keys(&built["urls"]).len(), 8, "every URL kind is exercised");
    let levels = defs["candidate"]["properties"]["level"]["enum"]
        .as_array()
        .expect("levels");
    assert!(levels.contains(&candidate["candidate"]["level"]));
    drop(fs::remove_dir_all(&root));
}
