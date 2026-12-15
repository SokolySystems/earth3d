use std::path::{Path, PathBuf};

use earth3d_core::{
    CameraPreset, CityModelRole, GeoBbox, ImageryLayer, ViewerHints, city_models_for_bbox,
    geodetic_to_ecef,
};
use serde_json::{Value, json};

use super::fetch_city_model_layers;

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "earth3d_cli_city_model_{name}_{}",
        std::process::id()
    ));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

/// Stores `bytes` as the cached response for `url`, so the build reads it without a request.
fn seed(cache_dir: &Path, url: &str, bytes: &[u8]) {
    let dir = cache_dir.join("http");
    std::fs::create_dir_all(&dir).expect("cache dir");
    let key_file = dir.join("key");
    std::fs::write(&key_file, url).expect("key");
    let (_, key) = earth3d_publish::hash_file_sha256(&key_file).expect("hash");
    std::fs::remove_file(&key_file).expect("key");
    std::fs::write(dir.join(format!("{key}.bin")), bytes).expect("seed");
}

fn le(value: usize) -> [u8; 4] {
    u32::try_from(value).expect("fits u32").to_le_bytes()
}

/// A batched tile holding a version-1 binary glTF of one triangle at `height` over Lyon.
fn photomesh_tile(height: f64) -> Vec<u8> {
    let scene = json!({
        "scene": "s",
        "scenes": { "s": { "nodes": ["n"] } },
        "nodes": { "n": { "meshes": ["m"] } },
        "meshes": { "m": { "primitives": [{ "attributes": { "POSITION": "a" } }] } },
        "accessors": { "a": {
            "bufferView": "v", "byteOffset": 0, "componentType": 5126, "count": 3, "type": "VEC3"
        } },
        "bufferViews": { "v": { "byteOffset": 0, "byteLength": 36 } },
        "extensions": { "CESIUM_RTC": { "center": geodetic_to_ecef(4.832, 45.76, height) } }
    });
    let mut scene = serde_json::to_vec(&scene).expect("json");
    while !scene.len().is_multiple_of(4) {
        scene.push(b' ');
    }
    let body: Vec<u8> = [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let mut glb = b"glTF".to_vec();
    glb.extend(le(1));
    glb.extend(le(20 + scene.len() + body.len()));
    glb.extend(le(scene.len()));
    glb.extend(le(0));
    glb.extend(&scene);
    glb.extend(&body);

    let feature = b"{\"BATCH_LENGTH\":0}  ";
    let mut tile = b"b3dm".to_vec();
    tile.extend(le(1));
    tile.extend(le(28 + feature.len() + glb.len()));
    tile.extend(le(feature.len()));
    tile.extend([0_u8; 12]);
    tile.extend(feature);
    tile.extend(&glb);
    tile
}

fn lyon() -> GeoBbox {
    GeoBbox::new(4.818, 45.748, 4.846, 45.772).expect("bbox")
}

fn hints() -> ViewerHints {
    ViewerHints {
        origin: [4.832, 45.76],
        terrain_bounds: [4.8, 45.7, 4.9, 45.8],
        imagery: vec![ImageryLayer {
            id: "ortho".to_string(),
            url_template: "https://example.invalid/{z}/{x}/{y}.jpeg".to_string(),
            min_zoom: 0,
            max_zoom: 19,
            bounds: None,
            attribution: "Ortho".to_string(),
        }],
        presets: vec![CameraPreset {
            id: "overview".to_string(),
            label: "Overview".to_string(),
            target: [4.832, 45.76, 0.0],
            camera: [4.83, 45.75, 600.0],
        }],
        city_model: Vec::new(),
    }
}

#[test]
fn a_whole_scene_mesh_is_indexed_and_the_presets_stand_on_it() {
    let dir = scratch_dir("mesh");
    let (cache, out) = (dir.join("cache"), dir.join("out"));
    let url = city_models_for_bbox(&lyon())
        .first()
        .and_then(|source| source.layer(CityModelRole::Mesh))
        .map(|l| l.tileset_url)
        .expect("mesh layer");
    let (w, s, e, n) = (4.8_f64, 45.7_f64, 4.9_f64, 45.8_f64);
    let tileset = json!({
        "asset": { "version": "1.0" },
        "geometricError": 64.0,
        "root": {
            "boundingVolume": { "region": [
                w.to_radians(), s.to_radians(), e.to_radians(), n.to_radians(), 0.0, 9000.0
            ] },
            "geometricError": 8.0,
            "content": { "uri": "a.b3dm" }
        }
    });
    seed(&cache, url, &serde_json::to_vec(&tileset).expect("json"));
    let tile_url = format!("{}/a.b3dm", url.rsplit_once('/').expect("directory").0);
    seed(&cache, &tile_url, &photomesh_tile(170.0));

    let layers =
        fetch_city_model_layers("overture,city-model", &cache, lyon(), &out, &[]).expect("fetch");
    assert!(layers.is_whole_scene());
    assert!(layers.buildings_to_draw(&[]).is_empty());
    assert_eq!(layers.hints.len(), 1);
    let hint = &layers.hints[0];
    assert_eq!(
        (hint.role.as_str(), hint.delivery.as_str()),
        ("mesh", "upstream")
    );
    assert_eq!(hint.tileset, "citymodel/mesh/tileset.json");
    assert_eq!(hint.upstream, url);
    assert!(hint.license.contains("Licence Ouverte"));
    assert!(hint.height_range_m.is_some());

    let index: Value =
        serde_json::from_slice(&std::fs::read(out.join(&hint.tileset)).expect("index"))
            .expect("json");
    assert_eq!(index["root"]["content"]["uri"], tile_url);

    let mut viewer = hints();
    layers.apply_to_hints(&mut viewer);
    assert!(viewer.imagery.is_empty(), "the mesh is its own ground");
    assert_eq!(viewer.city_model.len(), 1);
    let preset = &viewer.presets[0];
    assert!(
        (preset.target[2] - 170.0).abs() < 2.0,
        "{:?}",
        preset.target
    );
    assert!(
        (preset.camera[2] - 770.0).abs() < 2.0,
        "{:?}",
        preset.camera
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn regions_without_the_source_or_a_registered_model_take_no_layers() {
    let dir = scratch_dir("none");
    let (cache, out) = (dir.join("cache"), dir.join("out"));
    let stale = out.join("citymodel/mesh");
    std::fs::create_dir_all(&stale).expect("stale output");

    let unrequested =
        fetch_city_model_layers("overture,roads", &cache, lyon(), &out, &[]).expect("fetch");
    assert!(unrequested.hints.is_empty() && !unrequested.is_whole_scene());
    assert!(
        !stale.exists(),
        "layers of an earlier build are not published"
    );

    let manhattan = GeoBbox::new(-74.02, 40.70, -73.97, 40.75).expect("bbox");
    let uncovered =
        fetch_city_model_layers("city-model", &cache, manhattan, &out, &[]).expect("fetch");
    assert!(uncovered.hints.is_empty());
    let mut viewer = hints();
    uncovered.apply_to_hints(&mut viewer);
    assert_eq!(viewer, hints());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn every_listed_region_asking_for_a_city_model_is_covered_by_the_registry() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../regions.json");
    let list: Value =
        serde_json::from_slice(&std::fs::read(path).expect("regions.json")).expect("json");
    let mut asking = 0;
    for region in list["regions"].as_array().expect("regions") {
        let mut sources = region["sources"].as_array().into_iter().flatten();
        if !sources.any(|s| s == super::SOURCE) {
            continue;
        }
        asking += 1;
        let b: Vec<f64> = region["bbox"]
            .as_array()
            .expect("bbox")
            .iter()
            .filter_map(Value::as_f64)
            .collect();
        let bbox = GeoBbox::new(b[0], b[1], b[2], b[3]).expect("bbox");
        assert!(
            !city_models_for_bbox(&bbox).is_empty(),
            "{}: no registered city model covers the region",
            region["slug"]
        );
    }
    assert!(asking > 0, "no region exercises the registry");
}

#[test]
fn compatible_mesh_retains_fallback_and_legacy_hints_require_the_whole_scene() {
    let bbox = GeoBbox::new(24.945, 60.165, 24.960, 60.173).unwrap();
    let source = city_models_for_bbox(&bbox)[0];
    let layer = source.layer(CityModelRole::Mesh).unwrap();
    let dir = scratch_dir("compatible");
    let cache = earth3d_ingest::HttpCache::new(&dir).unwrap();
    let request = super::LayerRequest {
        cache: &cache,
        source,
        layer,
        bbox,
        layer_dir: &dir,
        generated: &[],
    };
    let mut layers = super::CityModelLayers::default();
    request.record(&mut layers, (1, 1234), 1);
    let mut viewer = hints();
    let mut trees = vec![[24.95, 60.17, 0., 7., 2.]];
    layers.apply_to_hints(&mut viewer);
    layers.drop_trees(&mut trees);
    assert_eq!(trees.len(), 1);
    assert!(!layers.is_whole_scene());
    assert_eq!(viewer.imagery, hints().imagery);
    let mut encoded = serde_json::to_value(&viewer.city_model[0]).unwrap();
    assert_eq!(encoded["generated_fallback"], true);
    encoded
        .as_object_mut()
        .unwrap()
        .remove("generated_fallback");
    layers.hints[0] = serde_json::from_value(encoded.clone()).unwrap();
    assert!(layers.is_whole_scene());
    assert_eq!(serde_json::to_value(&layers.hints[0]).unwrap(), encoded);
    std::fs::remove_dir_all(dir).unwrap();
}
