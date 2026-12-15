use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use earth3d_core::CityModelLayerHint;
use earth3d_core::coverage::city_model::GRAND_LYON_PHOTOMESH_2023;
use earth3d_ingest::HttpCache;
use earth3d_publish::{CopyOptions, DirectorySink};
use serde_json::{Value, json};

use super::{Rehost, copy_base, rehosted_layer};
use crate::build_cli;

const SLUG: &str = "lyon-test";
const BOUNDS: [f64; 4] = [4.818, 45.748, 4.846, 45.772];

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("earth3d_cli_rehost_{name}_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("scratch dir");
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn publisher_url(rel: &str) -> String {
    let root = GRAND_LYON_PHOTOMESH_2023.layers[0].tileset_url;
    format!("{}/{rel}", root.rsplit_once('/').expect("directory").0)
}

/// Stores `bytes` as the cached response for `url`, so the walk reads it without a request.
fn seed(cache_dir: &Path, url: &str, bytes: &[u8]) {
    let dir = cache_dir.join("http");
    std::fs::create_dir_all(&dir).expect("cache dir");
    let key_file = dir.join("key");
    std::fs::write(&key_file, url).expect("key");
    let (_, key) = earth3d_publish::hash_file_sha256(&key_file).expect("hash");
    std::fs::remove_file(&key_file).expect("key");
    std::fs::write(dir.join(format!("{key}.bin")), bytes).expect("seed");
}

fn volume() -> Value {
    let [w, s, e, n] = BOUNDS.map(f64::to_radians);
    json!({ "region": [w, s, e, n, 150.0, 400.0] })
}

/// The publisher's documents in the cache, a built region whose index names the publisher,
/// and the hint its manifest carries.
fn built_region(scratch: &Scratch) -> (PathBuf, HttpCache, Vec<CityModelLayerHint>) {
    let (cache_dir, dist) = (scratch.0.join("cache"), scratch.0.join("dist"));
    let document = |root: Value| {
        serde_json::to_vec(&json!({
            "asset": { "version": "1.0" }, "geometricError": 64.0, "root": root
        }))
        .expect("json")
    };
    seed(
        &cache_dir,
        &publisher_url("tileset.json"),
        &document(json!({
            "boundingVolume": volume(), "geometricError": 32.0,
            "content": { "uri": "pyramid/p-0.b3dm" },
            "children": [{ "boundingVolume": volume(), "geometricError": 8.0,
                           "content": { "uri": "Tile-1/tileset.json" } }]
        })),
    );
    seed(
        &cache_dir,
        &publisher_url("Tile-1/tileset.json"),
        &document(json!({
            "boundingVolume": volume(), "geometricError": 0.0,
            "content": { "uri": "u-0.b3dm" }
        })),
    );
    let index = json!({
        "asset": { "version": "1.0" },
        "geometricError": 64.0,
        "root": {
            "boundingVolume": volume(), "geometricError": 32.0, "refine": "REPLACE",
            "content": { "uri": publisher_url("pyramid/p-0.b3dm") },
            "children": [{ "boundingVolume": volume(), "geometricError": 8.0,
                           "content": { "uri": publisher_url("Tile-1/tileset.json") } }]
        }
    });
    let layer_dir = dist.join("citymodel/mesh");
    std::fs::create_dir_all(&layer_dir).expect("layer dir");
    std::fs::write(
        layer_dir.join("tileset.json"),
        serde_json::to_vec(&index).expect("json"),
    )
    .expect("index");
    let hint = CityModelLayerHint {
        source: GRAND_LYON_PHOTOMESH_2023.id.to_string(),
        role: "mesh".to_string(),
        delivery: "upstream".to_string(),
        tileset: "citymodel/mesh/tileset.json".to_string(),
        upstream: publisher_url("tileset.json"),
        bounds: BOUNDS,
        error_scale: 1.0,
        attribution: String::new(),
        license: String::new(),
        tile_count: 1,
        size_bytes: 0,
        height_range_m: None,
        generated_fallback: false,
    };
    let cache = HttpCache::new(&cache_dir).expect("cache");
    (dist, cache, vec![hint])
}

/// Serves the publisher's files from a table and records every URL asked for.
struct Publisher {
    files: BTreeMap<String, Vec<u8>>,
    asked: Mutex<Vec<String>>,
}

impl Publisher {
    fn new() -> Self {
        let files = [
            ("pyramid/p-0.b3dm", b"b3dm coarse".to_vec()),
            ("Tile-1/tileset.json", br#"{"root":{}}"#.to_vec()),
            ("Tile-1/u-0.b3dm", b"b3dm fine".to_vec()),
        ];
        Self {
            files: files
                .into_iter()
                .map(|(rel, body)| (publisher_url(rel), body))
                .collect(),
            asked: Mutex::new(Vec::new()),
        }
    }

    fn fetch(&self, url: &str) -> Result<Vec<u8>, String> {
        self.asked.lock().expect("lock").push(url.to_string());
        self.files.get(url).cloned().ok_or("HTTP 404".to_string())
    }

    fn asked(&self) -> usize {
        self.asked.lock().expect("lock").len()
    }
}

fn index_uris(dist: &Path) -> Vec<String> {
    let index: Value = serde_json::from_slice(
        &std::fs::read(dist.join("citymodel/mesh/tileset.json")).expect("index"),
    )
    .expect("json");
    let root = &index["root"];
    [
        &root["content"]["uri"],
        &root["children"][0]["content"]["uri"],
    ]
    .map(|uri| uri.as_str().expect("uri").to_string())
    .to_vec()
}

fn options(deadline: Option<Instant>) -> CopyOptions {
    CopyOptions {
        workers: 2,
        attempts: 1,
        backoff: Duration::ZERO,
        deadline,
    }
}

#[test]
fn a_region_is_turned_to_the_copy_and_a_second_run_downloads_nothing() {
    let scratch = Scratch::new("turn");
    let (dist, cache, mut hints) = built_region(&scratch);
    let (site, publisher) = (scratch.0.join("site"), Publisher::new());
    let sink = DirectorySink::new(&site);
    let rehost = Rehost {
        dist: &dist,
        cache: &cache,
        sink: Some(&sink),
        key_root: "",
        fetch: &|url| publisher.fetch(url),
        options: options(None),
    };
    assert_eq!(rehost.layers(&mut hints).expect("rehost"), 1);
    assert_eq!(hints[0].delivery, "rehost");
    assert_eq!(publisher.asked(), 3);

    let copy = site
        .join("mirrors")
        .join(GRAND_LYON_PHOTOMESH_2023.id)
        .join("mesh");
    for (url, body) in &publisher.files {
        let rel = url.trim_start_matches(&publisher_url(""));
        assert_eq!(
            &std::fs::read(copy.join(rel)).expect("copied"),
            body,
            "{rel}"
        );
    }
    // Where a publish puts the region beside the copy, each URI of its index is a file.
    let published_index_dir = site.join(SLUG).join("citymodel/mesh");
    std::fs::create_dir_all(&published_index_dir).expect("region dir");
    let uris = index_uris(&dist);
    assert_eq!(
        uris[0],
        format!(
            "../../../mirrors/{}/mesh/pyramid/p-0.b3dm",
            GRAND_LYON_PHOTOMESH_2023.id
        )
    );
    for uri in &uris {
        let target = published_index_dir.join(uri).canonicalize();
        assert!(target.is_ok_and(|path| path.is_file()), "{uri}");
    }

    assert_eq!(rehost.layers(&mut hints).expect("again"), 1);
    assert_eq!(
        publisher.asked(),
        3,
        "the second run asked the publisher for nothing"
    );
    assert_eq!(index_uris(&dist), uris);
}

#[test]
fn an_unfinished_or_dry_run_leaves_the_region_naming_the_publisher() {
    let scratch = Scratch::new("unfinished");
    let (dist, cache, mut hints) = built_region(&scratch);
    let publisher = Publisher::new();
    let sink = DirectorySink::new(&scratch.0.join("site"));
    let built = index_uris(&dist);
    let mut rehost = Rehost {
        dist: &dist,
        cache: &cache,
        sink: Some(&sink),
        key_root: "",
        fetch: &|url| publisher.fetch(url),
        options: options(Some(Instant::now())),
    };
    assert_eq!(rehost.layers(&mut hints).expect("out of time"), 0);
    rehost.sink = None;
    rehost.options = options(None);
    assert_eq!(rehost.layers(&mut hints).expect("dry run"), 0);
    assert_eq!(hints[0].delivery, "upstream");
    assert_eq!(index_uris(&dist), built);
    assert_eq!(publisher.asked(), 0);
    assert!(built[0].starts_with("https://"));
}

#[test]
fn only_layers_the_registry_rehosts_are_copied() {
    let scratch = Scratch::new("registry");
    let (_, _, hints) = built_region(&scratch);
    assert!(rehosted_layer(&hints[0]).is_some());
    let mirrored = CityModelLayerHint {
        source: "rotterdam-3d".to_string(),
        role: "buildings".to_string(),
        ..hints[0].clone()
    };
    assert!(rehosted_layer(&mirrored).is_none());
    let unknown = CityModelLayerHint {
        source: "no-such-model".to_string(),
        ..hints[0].clone()
    };
    assert!(rehosted_layer(&unknown).is_none());
    assert_eq!(
        copy_base("citymodel/mesh/tileset.json", "some-model", "mesh"),
        "../../../mirrors/some-model/mesh"
    );
}

#[test]
fn the_command_takes_a_store_or_a_directory_and_a_time_budget() {
    build_cli().debug_assert();
    let parsed = build_cli().try_get_matches_from([
        "earth3d",
        "rehost-city-models",
        "--dist",
        "dist/x",
        "--copy-to",
        "site/data",
        "--budget-minutes",
        "300",
    ]);
    let parsed = parsed.expect("arguments");
    let (name, m) = parsed.subcommand().expect("subcommand");
    assert_eq!(name, "rehost-city-models");
    assert_eq!(
        m.get_one::<String>("workers").map(String::as_str),
        Some("6")
    );
    assert_eq!(
        m.get_one::<String>("r2-prefix").map(String::as_str),
        Some("earth3d")
    );
}
