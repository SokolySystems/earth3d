use super::*;
use earth3d_core::{ArtifactRecord, RegionStats, SourceProvenance};

#[test]
fn write_catalog_bundle_includes_built_and_planned_regions() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let root = std::env::temp_dir().join(format!("earth3d_catalog_test_{stamp}"));
    let region_dir = root.join("nyc-manhattan");
    let tiles_dir = region_dir.join("3dtiles").join("tiles");
    let out_dir = root.join("site_out");

    fs::create_dir_all(&tiles_dir).ok();
    fs::write(tiles_dir.join("0.glb"), b"glb-bytes").ok();
    fs::write(region_dir.join("3dtiles").join("tileset.json"), b"{}").ok();
    fs::write(region_dir.join("buildings.pmtiles"), b"PMTiles").ok();
    fs::write(region_dir.join("trees.json"), b"[]").ok();

    let manifest = RegionManifest {
        schema_version: 2,
        region_id: "nyc-manhattan".to_string(),
        created_utc: "2026-12-04T00:00:00Z".to_string(),
        license: "ODbL-1.0".to_string(),
        attribution: "test".to_string(),
        bounds: [-74.028, 40.692, -73.908, 40.880],
        sources: vec![SourceProvenance {
            source: "nyc".to_string(),
            license: "ODbL-1.0".to_string(),
            reference: "test".to_string(),
            feature_count: 10,
        }],
        artifacts: vec![ArtifactRecord {
            kind: ArtifactKind::Pmtiles,
            path: "buildings.pmtiles".to_string(),
            size_bytes: 7,
            sha256_hex: "deadbeef".to_string(),
            ipfs_cid: None,
        }],
        stats: RegionStats {
            building_count: 42,
            building_part_count: 84,
            airport_clipped_count: 0,
            max_height_m: 541.3,
            pmtiles_tile_count: 1,
            tiles3d_glb_count: 1,
        },
        viewer: None,
    };
    if let Ok(json) = serde_json::to_vec_pretty(&manifest) {
        fs::write(region_dir.join("manifest.json"), json).ok();
    }

    let res = write_catalog_bundle(&root, &out_dir, ".", "");
    assert!(res.is_ok());
    if let Ok(cat) = res {
        assert!(cat.entries.len() >= 10);
        let nyc = cat.entries.iter().find(|e| e.id == "nyc-manhattan");
        assert!(nyc.is_some_and(|e| e.downloadable && e.building_count == 42));
        assert!(nyc.is_some_and(|e| e.urls.trees.as_deref() == Some("./nyc-manhattan/trees.json")));
    }
    assert!(out_dir.join("data/catalog.json").is_file());
    assert!(out_dir.join("data/coverage_regions.geojson").is_file());
    assert!(out_dir.join("styles/coverage_globe.json").is_file());

    drop(fs::remove_dir_all(&root));
}

#[test]
fn manifest_only_pack_urls_follow_directory_name() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let root = std::env::temp_dir().join(format!("earth3d_catalog_slug_{stamp}"));
    let pack_dir = root.join("dev-bbox");
    fs::create_dir_all(pack_dir.join("3dtiles")).ok();
    fs::write(pack_dir.join("3dtiles").join("tileset.json"), b"{}").ok();
    let manifest = RegionManifest {
        schema_version: 2,
        region_id: "paris-centre".to_string(),
        created_utc: "2026-12-04T00:00:00Z".to_string(),
        license: "ODbL-1.0".to_string(),
        attribution: "test".to_string(),
        bounds: [2.33, 48.85, 2.36, 48.87],
        sources: Vec::new(),
        artifacts: Vec::new(),
        stats: RegionStats {
            building_count: 1,
            building_part_count: 0,
            airport_clipped_count: 0,
            max_height_m: 30.0,
            pmtiles_tile_count: 0,
            tiles3d_glb_count: 1,
        },
        viewer: None,
    };
    let json = serde_json::to_vec_pretty(&manifest).expect("manifest json");
    fs::write(pack_dir.join("manifest.json"), json).ok();

    let cat = build_global_catalog(&root, ".", "").expect("catalog");
    let entry = cat
        .entries
        .iter()
        .find(|e| e.id == "paris-centre")
        .expect("slug entry");
    assert_eq!(entry.urls.manifest, "./dev-bbox/manifest.json");
    assert_eq!(
        entry.urls.tileset_3d.as_deref(),
        Some("./dev-bbox/3dtiles/tileset.json")
    );
    drop(fs::remove_dir_all(&root));
}
