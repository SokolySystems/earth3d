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
