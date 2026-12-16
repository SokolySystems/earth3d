use super::*;
use crate::pmtiles_out::tests::building;
use std::io::Read;

fn inflate(bytes: &[u8]) -> Vec<u8> {
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .read_to_end(&mut raw)
        .unwrap();
    raw
}

fn layers(raw: &[u8]) -> Vec<TileLayer> {
    Parser::default()
        .parse_layers(raw)
        .unwrap()
        .into_iter()
        .map(|layer| layer.into_tile(&mut Decoder::default()).unwrap().unwrap())
        .collect()
}

fn block(limit: Option<MeshTileBudget>) -> Result<Vec<u8>, PackError> {
    let mut cfg = MeshTilesConfig::new("Midtown".into(), "Test".into());
    cfg.min_zoom = SKYLINE_ZOOM;
    cfg.zoom = SKYLINE_ZOOM;
    let records = (0_u16..256)
        .map(|i| {
            let mut record = building();
            record.id = format!("building-{i}");
            record.height_m = 24.0 + f32::from(i % 37);
            for point in &mut record.footprint.exterior {
                point.lon += f64::from(i % 16) * 0.0001;
                point.lat += f64::from(i / 16) * 0.0001;
            }
            record
        })
        .collect::<Vec<_>>();
    let lamps = [(
        LonLat {
            lon: -73.9855,
            lat: 40.7485,
        },
        RoadClass::Local,
    )];
    let mut pyramid = Pyramid::default();
    pyramid.append(&records, &lamps, &cfg, MeshDetail::Skyline, limit)?;
    assert_eq!(pyramid.tiles.len(), 1);
    Ok(pyramid.tiles.pop().unwrap().1)
}

#[test]
fn smaller_parent_preserves_every_field_and_charges_lamps_to_both_limits() {
    let packed = block(None).unwrap();
    let stored = block(Some(MeshTileBudget::default())).unwrap();
    let raw = inflate(&stored);
    let original = inflate(&packed);
    assert!(stored.len() < packed.len());
    assert!(raw.len() > original.len());
    let decoded = layers(&raw);
    assert_eq!(decoded.len(), 2);
    assert_eq!(decoded[0].features().len(), 256);
    assert_eq!(decoded[1].name(), "street_lights");
    assert_eq!(decoded, layers(&original));
    let exact = MeshTileBudget {
        max_zoom: SKYLINE_ZOOM,
        raw_bytes: raw.len(),
        gzip_bytes: stored.len(),
        ..MeshTileBudget::default()
    };
    assert_eq!(block(Some(exact)).unwrap(), stored);
    let tight = MeshTileBudget {
        raw_bytes: raw.len() - 1,
        ..exact
    };
    assert!(
        matches!(block(Some(tight)), Err(PackError::MeshBudget { gzip, raw, .. }) if gzip==packed.len() && raw==original.len())
    );
    assert_eq!(
        block(Some(MeshTileBudget {
            gzip_bytes: packed.len(),
            ..tight
        }))
        .unwrap(),
        packed
    );
}

#[test]
fn parent_transfer_limit_charges_the_smallest_gzip_with_the_same_mlt_bytes() {
    let stored = block(Some(MeshTileBudget::default())).unwrap();
    let raw = inflate(&stored);
    let standard = gzip_tile((SKYLINE_ZOOM, 0, 0), &raw).unwrap();
    assert!(stored.len() < standard.len());
    let exact = MeshTileBudget {
        gzip_bytes: stored.len(),
        max_zoom: SKYLINE_ZOOM,
        ..MeshTileBudget::default()
    };
    assert_eq!(block(Some(exact)).unwrap(), stored);
    let tight = MeshTileBudget {
        gzip_bytes: stored.len() - 1,
        ..exact
    };
    assert!(matches!(
        block(Some(tight)),
        Err(PackError::MeshBudget { gzip, .. }) if gzip == stored.len()
    ));
}

#[test]
fn scratch_reuse_keeps_tiny_gzip_streams_and_discards_stale_tails() {
    let key = (SKYLINE_ZOOM, 0, 0);
    let raw = inflate(&block(Some(MeshTileBudget::default())).unwrap());
    let mut codec = Skyline::new(Some(MeshTileBudget::default()));
    for bytes in [raw.as_slice(), b"", b"lamp", raw.as_slice()] {
        let original = gzip_tile(key, bytes).unwrap();
        let mut stored = original.clone();
        codec.shrink(bytes, &mut stored);
        assert_eq!(inflate(&stored), bytes);
        if bytes.len() < 5 {
            assert_eq!(stored, original);
        } else {
            assert!(stored.len() < original.len());
        }
    }
}
