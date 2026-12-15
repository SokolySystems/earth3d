use super::*;

fn compress(raw: &[u8], level: GzCompression) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), level);
    encoder.write_all(raw).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn ties_preserve_fast_bytes_and_small_payloads_never_grow() {
    for raw in [b"".as_slice(), b"block", b"block block block block"] {
        let fast = compress(raw, GzCompression::fast());
        let dense = compress(raw, GzCompression::new(5));
        let stored = gzip_tile((15, 9648, 12314), raw).unwrap();
        assert_eq!(
            stored,
            if fast.len() <= dense.len() {
                fast
            } else {
                dense
            }
        );
    }
}

#[test]
fn dense_vector_block_shrinks_without_changing_the_protobuf() {
    let buildings = (0..96)
        .map(|i| {
            let mut record = building();
            for point in &mut record.footprint.exterior {
                point.lon += f64::from(i % 12) * 0.0012;
                point.lat += f64::from(i / 12) * 0.0012;
            }
            record
        })
        .collect::<Vec<_>>();
    let (tiles, _) = encode_region_tiles(
        &buildings,
        &VectorOverlays::default(),
        &[],
        bounds(),
        &cfg(15, 15),
    )
    .unwrap();
    let mut fast_bytes = 0;
    let mut packed_bytes = 0;
    let projected: Vec<_> = buildings
        .iter()
        .enumerate()
        .map(|(i, b)| project_building(b, (i as u64).wrapping_add(1)).unwrap())
        .collect();
    let bin = TileBin {
        buildings: (0..buildings.len()).collect(),
        overlays: vec![],
    };
    for (id, bytes) in tiles {
        let coord = TileCoord::from(id);
        let key = (coord.z(), coord.x(), coord.y());
        let raw = encode_single_tile(key, &bin, &projected, &[]).unwrap();
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_slice())
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded, raw);
        let fast = compress(&raw, GzCompression::fast());
        assert!(bytes.len() <= fast.len());
        fast_bytes += fast.len();
        packed_bytes += bytes.len();
    }
    assert!(packed_bytes < fast_bytes);
}
