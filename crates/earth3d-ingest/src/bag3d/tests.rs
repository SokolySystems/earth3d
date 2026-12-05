use std::io::Write;
use std::path::Path;

use flatbuffers::{FlatBufferBuilder, WIPOffset};

use super::*;
use crate::bag3d::index::rtree_size_for_tests;

const INDEX_URL: &str = "https://example.test/v20250903/tile_index.fgb";

struct FixtureTile {
    id: &'static str,
    url: &'static str,
    sha: String,
    rect: [f64; 4],
}

fn table_with<'a>(
    b: &mut FlatBufferBuilder<'a>,
    fill: impl FnOnce(&mut FlatBufferBuilder<'a>),
) -> WIPOffset<flatbuffers::TableFinishedWIPOffset> {
    let start = b.start_table();
    fill(b);
    b.end_table(start)
}

fn property_blob(tile: &FixtureTile) -> Vec<u8> {
    let mut blob = Vec::new();
    for (column, value) in [(0_u16, tile.id), (1, tile.sha.as_str()), (2, tile.url)] {
        blob.extend_from_slice(&column.to_le_bytes());
        blob.extend_from_slice(&(value.len() as u32).to_le_bytes());
        blob.extend_from_slice(value.as_bytes());
    }
    blob
}

fn feature_bytes(tile: &FixtureTile) -> Vec<u8> {
    let mut b = FlatBufferBuilder::new();
    let [x0, y0, x1, y1] = tile.rect;
    let xy = b.create_vector(&[x0, y0, x1, y0, x1, y1, x0, y1, x0, y0]);
    let geometry = table_with(&mut b, |b| b.push_slot_always(6, xy));
    let props = b.create_vector(&property_blob(tile));
    let feature = table_with(&mut b, |b| {
        b.push_slot_always(4, geometry);
        b.push_slot_always(6, props);
    });
    b.finish(feature, None);
    b.finished_data().to_vec()
}

fn header_bytes(count: u64, node_size: u16) -> Vec<u8> {
    let mut b = FlatBufferBuilder::new();
    let mut columns = Vec::new();
    for name in ["tile_id", "cj_sha256", "cj_download"] {
        let name = b.create_string(name);
        columns.push(table_with(&mut b, |b| {
            b.push_slot_always(4, name);
            b.push_slot::<u8>(6, 11, 0);
        }));
    }
    let columns = b.create_vector(&columns);
    let crs = table_with(&mut b, |b| b.push_slot::<i32>(6, 28992, 0));
    let header = table_with(&mut b, |b| {
        b.push_slot_always(18, columns);
        b.push_slot::<u64>(20, count, 0);
        b.push_slot::<u16>(22, node_size, 16);
        b.push_slot_always(24, crs);
    });
    b.finish(header, None);
    b.finished_data().to_vec()
}

fn fgb(tiles: &[FixtureTile], node_size: u16) -> Vec<u8> {
    let header = header_bytes(tiles.len() as u64, node_size);
    let mut out = vec![0x66, 0x67, 0x62, 0x03, 0x66, 0x67, 0x62, 0x00];
    out.extend_from_slice(&(header.len() as u32).to_le_bytes());
    out.extend_from_slice(&header);
    out.resize(
        out.len() + rtree_size_for_tests(tiles.len() as u64, node_size) as usize,
        0,
    );
    for tile in tiles {
        let body = feature_bytes(tile);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
    }
    out
}

fn gzip(text: &str) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    enc.write_all(text.as_bytes()).expect("gzip");
    enc.finish().expect("finish gzip")
}

fn hex_of(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn fixture_tiles(sha: &str) -> Vec<FixtureTile> {
    let rect = |x: f64, y: f64| [x, y, x + 1000.0, y + 1000.0];
    vec![
        FixtureTile {
            id: "9/312/516",
            url: "https://example.test/9-312-516.city.json.gz",
            sha: sha.to_string(),
            rect: rect(91_593.0, 435_890.0),
        },
        FixtureTile {
            id: "9/316/516",
            url: "https://example.test/9-316-516.city.json.gz",
            sha: sha.to_string(),
            rect: rect(92_593.0, 435_890.0),
        },
        FixtureTile {
            id: "10/428/720",
            url: "https://example.test/10-428-720.city.json.gz",
            sha: sha.to_string(),
            rect: rect(120_593.0, 486_890.0),
        },
    ]
}

fn bbox(w: f64, s: f64, e: f64, n: f64) -> GeoBbox {
    GeoBbox::new(w, s, e, n).expect("bbox")
}

#[test]
fn index_roundtrips_with_and_without_a_spatial_index() {
    for node_size in [0_u16, 16] {
        let bytes = fgb(&fixture_tiles("ab"), node_size);
        let entries = parse_tile_index(&bytes, INDEX_URL).expect("parse");
        assert_eq!(entries.len(), 3, "node_size {node_size}");
        assert_eq!(entries[2].tile_id, "10/428/720");
        assert_eq!(
            entries[0].download_url,
            "https://example.test/9-312-516.city.json.gz"
        );
        assert_eq!(entries[1].rect.min_x, 92_593.0);
        assert_eq!(entries[1].rect.max_y, 436_890.0);
    }
    assert_eq!(rtree_size_for_tests(3, 16), 4 * 40);
    assert_eq!(
        rtree_size_for_tests(8941, 16),
        (8941 + 559 + 35 + 3 + 1) * 40
    );
}

#[test]
fn malformed_index_is_a_typed_error() {
    assert!(matches!(
        parse_tile_index(b"not a flatgeobuf", INDEX_URL),
        Err(Bag3dError::Index { .. })
    ));
    let mut truncated = fgb(&fixture_tiles("ab"), 0);
    truncated.truncate(truncated.len() - 20);
    assert!(matches!(
        parse_tile_index(&truncated, INDEX_URL),
        Err(Bag3dError::Index { .. })
    ));
}

#[test]
fn tile_selection_follows_the_wgs84_bbox() {
    let entries = parse_tile_index(&fgb(&fixture_tiles("ab"), 16), INDEX_URL).expect("parse");
    // Rotterdam Erasmusbrug area lies in RD x 91.6-93.6 km, y 435.9-436.9 km.
    let rotterdam = select_tiles(&entries, &bbox_to_rd(bbox(4.47, 51.905, 4.50, 51.915)));
    let ids: Vec<&str> = rotterdam.iter().map(|t| t.tile_id.as_str()).collect();
    assert_eq!(ids, ["9/312/516", "9/316/516"]);
    let amsterdam = select_tiles(&entries, &bbox_to_rd(bbox(4.883, 52.370, 4.886, 52.372)));
    assert_eq!(amsterdam.len(), 1);
    assert_eq!(amsterdam[0].tile_id, "10/428/720");
    let paris = select_tiles(&entries, &bbox_to_rd(bbox(2.30, 48.85, 2.36, 48.87)));
    assert!(paris.is_empty());
}

fn seed(cache_root: &Path, url: &str, bytes: &[u8]) {
    let dir = cache_root.join("http");
    std::fs::create_dir_all(&dir).expect("cache dir");
    std::fs::write(dir.join(format!("{}.bin", hex_of(url.as_bytes()))), bytes).expect("seed cache");
}

const TILE_JSON: &str = r#"{"type":"CityJSON","version":"2.0",
  "metadata":{"referenceSystem":"https://www.opengis.net/def/crs/EPSG/0/7415"},
  "transform":{"scale":[0.001,0.001,0.001],"translate":[92000.0,436000.0,0.0]},
  "vertices":[[0,0,0],[20000,0,0],[20000,20000,0],[0,20000,0],[0,0,9000],[20000,0,9000],[20000,20000,9000],[0,20000,9000]],
  "CityObjects":{"NL.IMBAG.Pand.1":{"type":"Building","geometry":[{"type":"Solid","lod":"2.2",
    "boundaries":[[[[0,3,2,1]],[[4,5,6,7]],[[0,1,5,4]],[[1,2,6,5]],[[2,3,7,6]],[[3,0,4,7]]]],
    "semantics":{"surfaces":[{"type":"GroundSurface"},{"type":"RoofSurface"},{"type":"WallSurface"}],"values":[[0,1,2,2,2,2]]}}]}}}"#;

fn offline_cache(name: &str, tile_sha: &str, gz: &[u8]) -> HttpCache {
    let root = std::env::temp_dir().join(format!("earth3d_bag3d_{name}"));
    let cache = HttpCache::new(&root).expect("cache");
    seed(&root, INDEX_URL, &fgb(&fixture_tiles(tile_sha), 16));
    seed(&root, "https://example.test/9-312-516.city.json.gz", gz);
    seed(&root, "https://example.test/9-316-516.city.json.gz", gz);
    cache
}

#[test]
fn fetch_decodes_verifies_clips_and_reports_provenance() {
    let gz = gzip(TILE_JSON);
    let cache = offline_cache("ok", &hex_of(&gz), &gz);
    let area = bbox(4.47, 51.905, 4.50, 51.915);
    let (recs, prov) = fetch_3dbag_buildings_from_index(&cache, INDEX_URL, area).expect("fetch");
    // Both tiles serve the same building id; it is returned once.
    assert_eq!(recs.len(), 1);
    let c = recs[0].footprint.centroid().expect("centroid");
    assert!(
        (c.lon - 4.4718).abs() < 1e-3 && (c.lat - 51.9090).abs() < 1e-3,
        "{c:?}"
    );
    assert!((recs[0].height_m - 9.0).abs() < 1e-3);
    assert_eq!(prov.source, "3dbag");
    assert_eq!(prov.license, "CC BY 4.0");
    assert_eq!(prov.feature_count, 1);
    assert!(prov.reference.contains("v20250903") && prov.reference.contains("9/312/516,9/316/516"));

    let elsewhere = bbox(4.40, 51.80, 4.41, 51.81);
    let err = fetch_3dbag_buildings_from_index(&cache, INDEX_URL, elsewhere).expect_err("no tile");
    assert!(matches!(err, Bag3dError::NoTiles { .. }));
    std::fs::remove_dir_all(cache.root()).ok();
}

#[test]
fn transport_inflated_payload_is_accepted() {
    let cache = offline_cache("inflated", &"0".repeat(64), TILE_JSON.as_bytes());
    let area = bbox(4.47, 51.905, 4.50, 51.915);
    let (recs, _) = fetch_3dbag_buildings_from_index(&cache, INDEX_URL, area).expect("fetch");
    assert_eq!(recs.len(), 1);
    std::fs::remove_dir_all(cache.root()).ok();
}

#[test]
fn checksum_mismatch_is_rejected_and_evicted() {
    let gz = gzip(TILE_JSON);
    let cache = offline_cache("badsum", &"0".repeat(64), &gz);
    let area = bbox(4.47, 51.905, 4.50, 51.915);
    let err = fetch_3dbag_buildings_from_index(&cache, INDEX_URL, area).expect_err("checksum");
    assert!(matches!(err, Bag3dError::Checksum { .. }), "{err}");
    assert!(!cache_path(&cache, "https://example.test/9-312-516.city.json.gz").exists());
    std::fs::remove_dir_all(cache.root()).ok();
}

#[test]
fn release_label_comes_from_the_index_url() {
    assert_eq!(release_of(BAG3D_TILE_INDEX_URL), "v20250903");
    assert_eq!(
        release_of("https://x.test/latest/tile_index.fgb"),
        "unversioned"
    );
}

/// Network check against the live release; run with `cargo test -p earth3d-ingest -- --ignored`.
#[test]
#[ignore = "downloads the real 3DBAG tile index and tiles"]
fn live_release_resolves_central_rotterdam() {
    let root = std::env::temp_dir().join("earth3d_bag3d_live");
    let cache = HttpCache::new(&root).expect("cache");
    let area = bbox(4.4850, 51.9080, 4.4900, 51.9120);
    let (recs, prov) = fetch_3dbag_buildings(&cache, area).expect("live fetch");
    assert!(recs.len() > 20, "{} buildings", recs.len());
    assert_eq!(prov.license, "CC BY 4.0");
    let paris = bbox(2.30, 48.85, 2.36, 48.87);
    assert!(matches!(
        fetch_3dbag_buildings(&cache, paris),
        Err(Bag3dError::NoTiles { .. })
    ));
}
