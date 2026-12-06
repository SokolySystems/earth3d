use super::*;
use earth3d_core::{BuildingClass, FootprintPolygon, LonLat, RoofShape, SourceTier};
use md5::{Digest, Md5};
use zip::ZipArchive;

fn sample_test_building() -> BuildingRecord {
    BuildingRecord {
        id: "test_bldg".to_string(),
        parent_id: None,
        is_part: false,
        has_parts: false,
        tier: SourceTier::Tier1MunicipalLod2,
        source: "test".to_string(),
        footprint: FootprintPolygon {
            exterior: vec![
                LonLat {
                    lon: -73.986,
                    lat: 40.748,
                },
                LonLat {
                    lon: -73.985,
                    lat: 40.748,
                },
                LonLat {
                    lon: -73.985,
                    lat: 40.749,
                },
                LonLat {
                    lon: -73.986,
                    lat: 40.749,
                },
            ],
            interiors: Vec::new(),
        },
        height_m: 42.0,
        min_height_m: 0.0,
        ground_elev_m: 12.0,
        skirt_depth_m: 3.0,
        num_floors: Some(12),
        floor_height_m: 3.5,
        roof_shape: RoofShape::Gabled,
        roof_height_m: 3.5,
        roof_direction_deg: None,
        roof_rgb: [150, 120, 110],
        facade_rgb: None,
        facade_style_id: 2,
        class: BuildingClass::Commercial,
        explicit_lod2: None,
    }
}

#[test]
fn builds_valid_3tz_with_sorted_md5_index() {
    let rec = sample_test_building();
    let bounds = GeoBbox::new(-73.99, 40.74, -73.98, 40.75).expect("bounds");
    let tmp_dir = std::env::temp_dir().join("earth3d_test_3tz");
    drop(fs::remove_dir_all(&tmp_dir));
    let tz_path = tmp_dir.join("out.3tz");
    let stats = build_3dtiles_bundle(
        &[rec],
        bounds,
        &Tiles3dBuildConfig::default(),
        &tmp_dir.join("3dtiles"),
        &tz_path,
    )
    .expect("build 3dtiles");
    assert_eq!(stats.glb_count, 1);

    let raw = fs::read(&tz_path).expect("read 3tz");
    let mut archive = ZipArchive::new(std::io::Cursor::new(&raw)).expect("zip");
    let mut idx_bytes = Vec::new();
    {
        use std::io::Read;
        archive
            .by_name("@3dtilesIndex1@")
            .expect("index entry")
            .read_to_end(&mut idx_bytes)
            .expect("read index");
    }
    assert_eq!(idx_bytes.len(), 2 * 24);
    let tileset_md5: [u8; 16] = Md5::digest(b"tileset.json").into();
    let entry = idx_bytes
        .as_chunks::<24>()
        .0
        .iter()
        .find(|c| c[..16] == tileset_md5)
        .expect("tileset entry in index");
    let off = u64::from_le_bytes(entry[16..24].try_into().expect("8 bytes")) as usize;
    assert_eq!(&raw[off..off + 4], b"PK\x03\x04");
    drop(fs::remove_dir_all(&tmp_dir));
}

fn beam_at(lon: f64, id: &str) -> earth3d_core::BridgeSpec {
    let pt = |dx: f64| LonLat {
        lon: lon + dx,
        lat: 40.0,
    };
    earth3d_core::BridgeSpec {
        id: id.to_string(),
        name: String::new(),
        style: earth3d_core::BridgeStyle::Beam,
        material: earth3d_core::BridgeMaterial::Concrete,
        centerline: vec![pt(0.0), pt(0.002), pt(0.004)],
        tower_coords: Vec::new(),
        anchorage_coords: Vec::new(),
        deck_width_m: 14.0,
        deck_thickness_m: 1.5,
        deck_clearance_m: 12.0,
        approach_elev_m: 4.0,
        deck_levels: 1,
        deck_layer: 0,
        lower_decks: Vec::new(),
        carried_way_ids: Vec::new(),
        has_central_promenade: false,
        cable_count: 2,
        tower_fractions: Vec::new(),
        tower_height_m: 0.0,
        tower_width_m: 0.0,
        cable_sag_m: 0.0,
        ground_profile_m: vec![4.0, 4.0, 4.0, 4.0],
        slab: None,
    }
}

#[test]
fn bridges_are_binned_into_leaves_with_tight_volumes() {
    let bounds = GeoBbox::new(-74.05, 39.95, -73.85, 40.05).expect("bounds");
    let bridges = [beam_at(-74.0, "a"), beam_at(-73.9, "b")];
    let layers = OverlayLayers {
        bridges: &bridges,
        ..OverlayLayers::default()
    };
    let mut payloads = Vec::new();
    let mut root = TilesetTile {
        bounding_volume: BoundingVolume { region: [0.0; 6] },
        geometric_error: 0.0,
        refine: None,
        transform: None,
        content: None,
        children: Vec::new(),
    };
    overlays::append_overlay_leaves(&layers, bounds, &mut payloads, &mut root).expect("leaves");
    let names: Vec<&str> = payloads.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["tiles/bridges_0.glb", "tiles/bridges_1.glb"]);
    assert_eq!(root.children.len(), 2);
    for (child, (name, _)) in root.children.iter().zip(&payloads) {
        assert_eq!(
            child.content.as_ref().map(|c| c.uri.as_str()),
            Some(name.as_str())
        );
        let r = child.bounding_volume.region;
        let (w, s, e, n) = (
            r[0].to_degrees(),
            r[1].to_degrees(),
            r[2].to_degrees(),
            r[3].to_degrees(),
        );
        assert!(
            e - w < 0.02 && n - s < 0.01,
            "leaf volume is tight to its bridge"
        );
        let own = if name.ends_with("_0.glb") {
            -74.0
        } else {
            -73.9
        };
        assert!(
            w <= own && e >= own + 0.004 && s <= 40.0 && n >= 40.0,
            "covers the whole bridge"
        );
    }
}

#[test]
fn rebuild_removes_orphan_tiles_but_nothing_else() {
    let tmp_dir = std::env::temp_dir().join(format!("earth3d_test_orphans_{}", std::process::id()));
    drop(fs::remove_dir_all(&tmp_dir));
    let exploded = tmp_dir.join("3dtiles");
    let tiles = exploded.join("tiles");
    fs::create_dir_all(&tiles).expect("mkdir");
    // Left by an older build with more layers / tiles.
    fs::write(tiles.join("bridges.glb"), b"stale").expect("orphan");
    fs::write(tiles.join("roads_7.glb"), b"stale").expect("orphan");
    // Not ours to delete: non-glb in tiles/, and files elsewhere in the out-dir.
    fs::write(tiles.join("notes.txt"), b"keep").expect("txt");
    fs::write(exploded.join("extra.glb"), b"keep").expect("sibling glb");
    fs::write(tmp_dir.join("trees.json"), b"[]").expect("out-dir file");

    let bounds = GeoBbox::new(-73.99, 40.74, -73.98, 40.75).expect("bounds");
    let stats = build_3dtiles_bundle(
        &[sample_test_building()],
        bounds,
        &Tiles3dBuildConfig::default(),
        &exploded,
        &tmp_dir.join("out.3tz"),
    )
    .expect("build");

    let mut glbs: Vec<String> = fs::read_dir(&tiles)
        .expect("ls")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".glb"))
        .collect();
    glbs.sort();
    assert_eq!(
        glbs.len(),
        stats.glb_count,
        "only this run's tiles: {glbs:?}"
    );
    assert!(!tiles.join("bridges.glb").exists());
    assert!(!tiles.join("roads_7.glb").exists());
    assert!(tiles.join("notes.txt").exists());
    assert!(exploded.join("extra.glb").exists());
    assert!(tmp_dir.join("trees.json").exists());
    drop(fs::remove_dir_all(&tmp_dir));
}
