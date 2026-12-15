use super::*;
use earth3d_core::vector_layer::SKYLINE_ENCODING;
use pmtiles::{Compression, PmTilesWriter, TileCoord, TileType};
use serde_json::{Value, json};
use std::io::Write;

fn description(metadata: &Value, top: u8) -> Result<Description, PublishError> {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("landmarks.pmtiles");
    let mut writer = PmTilesWriter::new(TileType::Unknown)
        .min_zoom(15)
        .max_zoom(top)
        .internal_compression(Compression::Gzip)
        .tile_compression(Compression::Gzip)
        .metadata(&metadata.to_string())
        .create(File::create(&path).unwrap())
        .unwrap();
    for z in 15..=top {
        let mut data = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        data.write_all(&[2, z]).unwrap();
        writer
            .add_raw_tile(TileCoord::new(z, 0, 0).unwrap(), &data.finish().unwrap())
            .unwrap();
    }
    writer.finalize().unwrap();
    let (size_bytes, sha256_hex) = crate::hash_file_sha256(&path).unwrap();
    let art = ArtifactRecord {
        kind: ArtifactKind::MeshPmtiles,
        path: "landmarks.pmtiles".into(),
        size_bytes,
        sha256_hex,
        ipfs_cid: None,
    };
    check_pmtiles_blocking(&mut File::open(&path).unwrap(), &path, &art)
}

#[test]
fn skyline_requires_explicit_compatible_metadata_before_mounting() {
    let metadata = json!({"format":"mlt","earth3d":{
        "encoding":SKYLINE_ENCODING,"mlt_layer_tag":2,"max_tile_bytes":256},
        "vector_layers":[{"id":"street_lights","minzoom":15,"maxzoom":16}]});
    assert!(description(&metadata, 16).unwrap().skyline);
    assert!(description(&metadata, 15).is_err());
    let mut legacy = metadata.clone();
    legacy["earth3d"]["encoding"] = json!("mlt-skyline-v1");
    assert!(!description(&legacy, 16).unwrap().skyline);
    assert!(description(&legacy, 15).is_err());
    legacy["earth3d"]["encoding"] = Value::Null;
    assert!(!description(&legacy, 16).unwrap().skyline);
    for (pointer, value) in [
        ("/earth3d/mlt_layer_tag", json!(1)),
        ("/earth3d/max_tile_bytes", json!(262145)),
        ("/vector_layers/0/maxzoom", json!(15)),
        ("/vector_layers/0/minzoom", Value::Null),
    ] {
        let mut invalid = metadata.clone();
        *invalid.pointer_mut(pointer).unwrap() = value;
        assert!(description(&invalid, 16).is_err(), "{pointer}");
    }
}

#[test]
fn level_hints_are_ordered_bounded_and_consistent_with_the_archive_peak() {
    let row = |zoom, peak| json!({"zoom":zoom,"min_x":0,"min_y":0,"max_x":3,"max_y":4,"max_tile_bytes":peak});
    let mut metadata = json!({"format":"mlt","earth3d":{
        "encoding":SKYLINE_ENCODING,"mlt_layer_tag":2,"max_tile_bytes":256}});
    assert!(description(&metadata, 16).unwrap().tile_levels.is_none());
    let valid = json!([row(15, 256), row(16, 123)]);
    metadata["earth3d"]["tile_levels"] = valid.clone();
    let levels = description(&metadata, 16).unwrap().tile_levels.unwrap();
    assert_eq!(levels[1].max_tile_bytes, 123);
    for rows in [
        Value::Null,
        json!([]),
        json!([row(15, 256)]),
        json!([row(16, 256), row(15, 123)]),
        json!([row(15, 256), row(15, 123)]),
        json!([row(14, 256), row(16, 123)]),
        json!([row(15, 255), row(16, 123)]),
        json!([row(15, 256), row(16, 257)]),
        json!([row(15, 256), row(16, 0)]),
    ] {
        metadata["earth3d"]["tile_levels"] = rows;
        assert!(description(&metadata, 16).is_err());
    }
    for (key, value) in [
        ("max_x", 32768),
        ("max_y", 32768),
        ("min_x", 4),
        ("min_y", 5),
        ("min_y", -1),
    ] {
        metadata["earth3d"]["tile_levels"] = valid.clone();
        metadata["earth3d"]["tile_levels"][0][key] = json!(value);
        assert!(description(&metadata, 16).is_err());
    }
}
