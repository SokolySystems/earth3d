use super::*;
use earth3d_core::vector_layer::TileLevelStats;
use serde::Deserialize;

#[test]
fn summaries_cover_runs_and_leaf_directories_without_inflating_the_header() {
    let payload = |value: &[u8]| {
        let mut gzip = GzEncoder::new(Vec::new(), GzCompression::fast());
        gzip.write_all(value).unwrap();
        gzip.finish().unwrap()
    };
    let parent = payload(b"parent");
    let children = [payload(b"child"), payload(b"other child")];
    let mut tiles = Vec::new();
    // An aligned square follows a continuous Hilbert run. Checkerboard
    // children force distinct directory entries even with deduplication.
    for (z, side) in [(15, 64), (16, 128)] {
        for x in side..2 * side {
            for y in 3 * side..4 * side {
                let bytes = if z == 15 {
                    &parent
                } else {
                    &children[((x ^ y) & 1) as usize]
                };
                let coord = TileCoord::new(z, x, y).unwrap();
                tiles.push((TileId::from(coord), bytes.clone()));
            }
        }
    }
    tiles.sort_by_key(|(id, _)| *id);
    let document = ArchiveDocument {
        title: "Levels",
        attribution: "Test",
        format: "pbf",
        encoding: None,
        tile_type: TileType::Mvt,
        min_zoom: 15,
        max_zoom: 16,
    };
    let out = std::env::temp_dir().join(format!("earth3d_levels_{}.pmtiles", std::process::id()));
    write_archive(
        &tiles,
        Vec::new(),
        earth3d_core::tile_bounds(9, 1, 3),
        &document,
        &out,
    )
    .unwrap();
    let bytes = fs::read(&out).unwrap();
    fs::remove_file(out).unwrap();
    let field = |i| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap()) as usize;
    assert!(field(48) > 0, "fixture must have leaf directories");
    assert_eq!(field(72), tiles.len());
    assert_eq!(field(80), 1 + 128 * 128);
    let metadata = &bytes[field(24)..field(24) + field(32)];
    let json: serde_json::Value =
        serde_json::from_reader(flate2::read::GzDecoder::new(metadata)).unwrap();
    let levels = Vec::<TileLevelStats>::deserialize(&json["earth3d"]["tile_levels"]).unwrap();
    assert_eq!(
        levels,
        [
            TileLevelStats {
                zoom: 15,
                min_x: 64,
                min_y: 192,
                max_x: 127,
                max_y: 255,
                max_tile_bytes: parent.len() as u64
            },
            TileLevelStats {
                zoom: 16,
                min_x: 128,
                min_y: 384,
                max_x: 255,
                max_y: 511,
                max_tile_bytes: children.iter().map(Vec::len).max().unwrap() as u64
            },
        ]
    );
}
