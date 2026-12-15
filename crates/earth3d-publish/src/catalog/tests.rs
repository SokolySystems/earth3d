use std::path::PathBuf;

use earth3d_core::pack_catalog::RegionState;
use earth3d_core::{
    ArtifactKind, ArtifactRecord, BuildInfo, NetworkStats, RegionStats, SourceProvenance,
    VectorGeometry, VectorLayerInfo,
};

use super::*;

mod published;

fn scratch(name: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("earth3d_{name}_{stamp}"))
}

fn manifest(region_id: &str, bounds: [f64; 4]) -> RegionManifest {
    RegionManifest {
        schema_version: 2,
        region_id: region_id.to_string(),
        created_utc: "2026-12-04T10:20:30Z".to_string(),
        license: "ODbL-1.0".to_string(),
        attribution: "test".to_string(),
        bounds,
        footprint: Vec::new(),
        sources: vec![SourceProvenance {
            source: "overture-maps-buildings".to_string(),
            license: "ODbL-1.0".to_string(),
            reference: "test".to_string(),
            feature_count: 1234,
        }],
        artifacts: vec![
            ArtifactRecord {
                kind: ArtifactKind::Pmtiles,
                path: "buildings.pmtiles".to_string(),
                size_bytes: 7,
                sha256_hex: "deadbeef".to_string(),
                ipfs_cid: None,
            },
            ArtifactRecord {
                kind: ArtifactKind::MeshPmtiles,
                path: "landmarks.pmtiles".to_string(),
                size_bytes: 5,
                sha256_hex: "cafe".to_string(),
                ipfs_cid: None,
            },
            ArtifactRecord {
                kind: ArtifactKind::Tileset3tz,
                path: "buildings.3tz".to_string(),
                size_bytes: 999,
                sha256_hex: "feedface".to_string(),
                ipfs_cid: None,
            },
        ],
        stats: RegionStats {
            building_count: 42,
            building_part_count: 84,
            airport_clipped_count: 0,
            max_height_m: 541.3,
            pmtiles_tile_count: 1,
            tiles3d_glb_count: 1,
            network: NetworkStats {
                road_segment_count: 10,
                carriageway_km: 8.0,
                lane_tagged_km: 2.0,
                bridge_count: 3,
                tunnel_portal_count: 2,
                ..NetworkStats::default()
            },
        },
        vector_layers: vec![VectorLayerInfo {
            id: "roads".to_string(),
            description: String::new(),
            geometry: VectorGeometry::Line,
            minzoom: 10,
            maxzoom: 15,
            feature_count: 10,
            fields: Vec::new(),
        }],
        build: Some(BuildInfo {
            tool_version: "0.1.0".to_string(),
            commit: Some("0123456789abcdef".to_string()),
        }),
        viewer: None,
    }
}

/// Writes a pack directory holding the manifest, vector tiles and a one-file tileset, but not
/// the `.3tz` its manifest lists.
fn write_pack(dir: &Path, manifest: &RegionManifest) {
    fs::create_dir_all(dir.join("3dtiles").join("tiles")).expect("pack dir");
    fs::write(dir.join("3dtiles/tiles/0.glb"), b"glb-bytes").expect("glb");
    fs::write(dir.join("3dtiles/tileset.json"), b"{}").expect("tileset");
    fs::write(dir.join("buildings.pmtiles"), b"PMTiles").expect("pmtiles");
    fs::write(dir.join("landmarks.pmtiles"), b"PMTiles").expect("mesh tiles");
    fs::write(dir.join("trees.json"), b"[]").expect("trees");
    let json = serde_json::to_vec_pretty(manifest).expect("manifest json");
    fs::write(dir.join("manifest.json"), json).expect("manifest");
}

#[test]
fn built_packs_and_candidate_presets_are_separate_states() {
    let root = scratch("catalog_states");
    let mut clipped = manifest("nyc-manhattan", [-74.028, 40.692, -73.908, 40.880]);
    clipped.footprint = vec![[-74.0, 40.7], [-73.95, 40.7], [-73.95, 40.8], [-74.0, 40.7]];
    write_pack(&root.join("nyc-manhattan"), &clipped);
    write_pack(
        &root.join("rotterdam-centre"),
        &manifest("rotterdam-centre", [4.465, 51.903, 4.5, 51.925]),
    );
    let out_dir = root.join("site");

    let cat = write_catalog_bundle(&root, &out_dir, ".", "data").expect("catalog");
    assert_eq!(cat.schema_version, 2);
    let built: Vec<&str> = cat.built().map(|(e, _)| e.id.as_str()).collect();
    assert_eq!(built, ["nyc-manhattan", "rotterdam-centre"]);
    assert!(cat.candidates().count() >= 10);
    assert!(cat.candidates().all(|(e, _)| e.id != "nyc-manhattan"));
    for entry in &cat.entries {
        let built = entry.state == RegionState::Built;
        assert_eq!(entry.built.is_some(), built, "{}", entry.id);
        assert_eq!(entry.candidate.is_some(), !built, "{}", entry.id);
        assert_eq!(entry.urls.is_some(), built, "{}", entry.id);
    }

    let (nyc, facts) = cat.built().next().expect("nyc");
    assert_eq!(
        nyc.footprint, clipped.footprint,
        "clip ring is the footprint"
    );
    assert_eq!(facts.building_count, 42);
    assert_eq!(facts.network.bridge_count, 3);
    assert_eq!(facts.commit.as_deref(), Some("0123456789abcdef"));
    assert_eq!(facts.vector_layers, ["roads"]);
    assert_eq!(
        facts.tz_size_bytes, 0,
        "a .3tz the site does not serve is not counted"
    );
    let urls = nyc.urls.as_ref().expect("urls");
    assert_eq!(urls.archive_3tz, None);
    assert_eq!(
        urls.pmtiles.as_deref(),
        Some("./data/nyc-manhattan/buildings.pmtiles")
    );
    assert_eq!(
        urls.mesh_pmtiles.as_deref(),
        Some("./data/nyc-manhattan/landmarks.pmtiles")
    );
    assert_eq!(
        urls.trees.as_deref(),
        Some("./data/nyc-manhattan/trees.json")
    );
    assert_eq!(urls.style.as_deref(), Some("./styles/nyc-manhattan.json"));

    // A region no preset names still appears, with its bounds as footprint.
    let (rotterdam, _) = cat.built().nth(1).expect("rotterdam");
    assert_eq!(rotterdam.name, "rotterdam-centre");
    assert_eq!(rotterdam.footprint.len(), 5);

    drop(fs::remove_dir_all(&root));
}

#[test]
fn bundle_writes_a_style_per_built_region_resolvable_from_styles_dir() {
    let root = scratch("catalog_styles");
    write_pack(
        &root.join("data/rotterdam-centre"),
        &manifest("rotterdam-centre", [4.465, 51.903, 4.5, 51.925]),
    );
    let read = |path: PathBuf| -> serde_json::Value {
        serde_json::from_slice(&fs::read(path).expect("read")).expect("json")
    };

    write_catalog_bundle(&root.join("data"), &root, ".", "data").expect("relative");
    let style = read(root.join("styles/rotterdam-centre.json"));
    assert_eq!(
        style["sources"]["earth3d"]["url"],
        "pmtiles://../data/rotterdam-centre/buildings.pmtiles"
    );
    assert!(
        root.join("styles")
            .join("../data/rotterdam-centre/buildings.pmtiles")
            .is_file()
    );
    let globe = read(root.join("styles/coverage_globe.json"));
    assert_eq!(
        globe["sources"]["coverage"]["data"],
        "../data/coverage_regions.geojson"
    );

    write_catalog_bundle(
        &root.join("data"),
        &root,
        "https://cdn.example/e3d/",
        "data",
    )
    .expect("absolute");
    let style = read(root.join("styles/rotterdam-centre.json"));
    assert_eq!(
        style["sources"]["earth3d"]["url"],
        "pmtiles://https://cdn.example/e3d/data/rotterdam-centre/buildings.pmtiles"
    );
    assert!(
        style["layers"]
            .as_array()
            .expect("layers")
            .iter()
            .any(|l| l["id"] == "roads")
    );

    drop(fs::remove_dir_all(&root));
}

#[test]
fn pack_urls_follow_the_directory_name_not_the_region_id() {
    let root = scratch("catalog_slug");
    write_pack(
        &root.join("dev-bbox"),
        &manifest("paris-centre", [2.33, 48.85, 2.36, 48.87]),
    );
    let cat = build_global_catalog(&root, ".", "").expect("catalog");
    let urls = cat
        .entries
        .iter()
        .find(|e| e.id == "paris-centre")
        .and_then(|e| e.urls.as_ref())
        .expect("slug entry");
    assert_eq!(urls.manifest, "./dev-bbox/manifest.json");
    assert_eq!(
        urls.tileset_3d.as_deref(),
        Some("./dev-bbox/3dtiles/tileset.json")
    );
    assert_eq!(urls.style.as_deref(), Some("./styles/dev-bbox.json"));
    drop(fs::remove_dir_all(&root));
}

#[test]
fn geojson_tags_footprints_and_markers_with_their_state() {
    let root = scratch("catalog_geojson");
    write_pack(
        &root.join("rotterdam-centre"),
        &manifest("rotterdam-centre", [4.465, 51.903, 4.5, 51.925]),
    );
    let cat = build_global_catalog(&root, ".", "").expect("catalog");
    let geojson = coverage_regions_geojson(&cat);
    let features = geojson["features"].as_array().expect("features");
    assert_eq!(features.len(), cat.entries.len() * 2);
    let of = |id: &str, kind: &str| {
        features
            .iter()
            .find(|f| f["properties"]["id"] == id && f["properties"]["feature_kind"] == kind)
            .unwrap_or_else(|| panic!("{id} {kind}"))
    };
    let built = of("rotterdam-centre", "footprint");
    assert_eq!(built["properties"]["state"], "built");
    assert_eq!(built["geometry"]["type"], "Polygon");
    assert_eq!(
        built["geometry"]["coordinates"][0][0],
        serde_json::json!([4.465, 51.903])
    );
    assert_eq!(built["properties"]["building_count"], 42);
    let candidate = of("nl-amsterdam", "marker");
    assert_eq!(candidate["properties"]["state"], "candidate");
    assert_eq!(candidate["properties"]["level_code"], "L3");
    assert!(candidate["properties"]["building_count"].is_null());
    drop(fs::remove_dir_all(&root));
}

#[test]
fn markdown_tables_are_generated_from_catalog_facts() {
    let root = scratch("catalog_markdown");
    write_pack(
        &root.join("rotterdam-centre"),
        &manifest("rotterdam-centre", [4.465, 51.903, 4.5, 51.925]),
    );
    let cat = build_global_catalog(&root, ".", "").expect("catalog");
    let md_path = root.join("book/generated/coverage.md");
    write_coverage_markdown(&cat, &md_path).expect("markdown");
    let md = fs::read_to_string(&md_path).expect("read markdown");

    let section = |name: &str| -> &str {
        let (start, end) = (
            format!("<!-- ANCHOR: {name} -->"),
            format!("<!-- ANCHOR_END: {name} -->"),
        );
        let from = md.find(&start).expect("anchor") + start.len();
        &md[from..md.find(&end).expect("anchor end")]
    };
    let rows: Vec<&str> = section("built")
        .lines()
        .filter(|l| l.starts_with("| `rotterdam-centre`"))
        .collect();
    let [facts_row, sources_row] = rows[..] else {
        panic!("one facts row and one sources row, got {rows:?}");
    };
    for fact in [
        "| 42 |",
        "541.3 m",
        "8.0 km · 25% lanes tagged",
        "| 3 / 2 |",
        "2026-12-04 `0123456`",
        "[3D Tiles viewer](./photoreal-viewer.html?tileset=./rotterdam-centre/3dtiles/tileset.json)",
        "[map](./engine/index.html?example=../region-map.js&region=rotterdam-centre)",
        "[style](./styles/rotterdam-centre.json)",
    ] {
        assert!(facts_row.contains(fact), "missing {fact} in {facts_row}");
    }
    assert!(sources_row.contains("`overture-maps-buildings` (1,234)"));
    assert!(!section("built").contains("nl-amsterdam"));
    assert!(section("candidates").contains("| `nl-amsterdam` |"));
    assert!(!section("candidates").contains("rotterdam-centre"));
    drop(fs::remove_dir_all(&root));
}

#[test]
fn offline_styles_keep_local_vectors_and_coverage_without_external_sources() {
    let dir = tempfile::tempdir().unwrap();
    let site = dir.path();
    let dist = site.join("data");
    write_pack(
        &dist.join("nyc-midtown"),
        &manifest("nyc-midtown", [-74.0, 40.74, -73.98, 40.77]),
    );
    let read = |name: &str| -> serde_json::Value {
        serde_json::from_slice(&fs::read(site.join("styles").join(name)).unwrap()).unwrap()
    };
    write_catalog_bundle(&dist, site, ".", "data").unwrap();
    assert!(read("nyc-midtown.json").get("terrain").is_some());
    assert!(
        read("coverage_globe.json")["sources"]
            .get("basemap")
            .is_some()
    );

    write_offline_catalog_bundle_blocking(&dist, site, "data").unwrap();
    for (name, source, field, url) in [
        (
            "nyc-midtown.json",
            "earth3d",
            "url",
            "pmtiles://../data/nyc-midtown/buildings.pmtiles",
        ),
        (
            "coverage_globe.json",
            "coverage",
            "data",
            "../data/coverage_regions.geojson",
        ),
    ] {
        let style = read(name);
        assert!(style.get("terrain").is_none());
        assert_eq!(style["sources"].as_object().unwrap().len(), 1);
        assert_eq!(style["sources"][source][field], url);
        assert!(
            site.join("styles")
                .join(url.trim_start_matches("pmtiles://"))
                .is_file()
        );
        let layers = style["layers"].as_array().unwrap();
        assert!(layers.iter().any(|l| l["source"] == source));
        assert!(
            layers
                .iter()
                .all(|l| l["type"] == "background" || l["source"] == source)
        );
    }
    assert!(write_offline_catalog_bundle_blocking(&dist, site, "https://example.org").is_err());
}
