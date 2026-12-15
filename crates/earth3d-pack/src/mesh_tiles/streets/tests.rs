use super::*;
use crate::pmtiles_out::tests::building;
use mlt_core::{Decoder, Parser};

#[test]
fn mixed_tiles_keep_meshes_and_own_each_point_once() {
    let config = MeshTilesConfig::new("Midtown".into(), "test".into());
    let mut tiles = encode_mesh_tiles(&[building()], &config).unwrap();
    let unlit = tiles.clone();
    let lamps = [
        (
            LonLat {
                lon: -73.986,
                lat: 40.748,
            },
            RoadClass::Local,
        ),
        // On the eastern tile's exact z15 boundary, with no building in that tile.
        (
            LonLat {
                lon: -73.98193359375,
                lat: 40.745,
            },
            RoadClass::Arterial,
        ),
    ];
    let metadata = append(&mut tiles, &lamps, &config).unwrap();
    assert_eq!(metadata[0].id, "street_lights");
    assert_eq!(
        (
            metadata[0].minzoom,
            metadata[0].maxzoom,
            metadata[0].feature_count
        ),
        (13, 15, 2)
    );
    let mut counts = BTreeMap::new();
    let mut street_only = false;
    for (key @ (z, x, y), bytes) in tiles {
        let layers = Parser::default().parse_layers(&bytes).unwrap();
        if let Some(mesh) = unlit.get(&key) {
            assert!(bytes.starts_with(mesh));
            assert_eq!(layers.len(), if z == 12 { 1 } else { 2 });
        } else {
            street_only = true;
            assert_eq!(layers.len(), 1);
        }
        for layer in layers {
            let tile = layer.into_tile(&mut Decoder::default()).unwrap().unwrap();
            if tile.is_meshes() {
                assert_eq!(tile.name(), MESH_LAYER);
                continue;
            }
            assert_eq!(tile.name(), "street_lights");
            for feature in tile.features() {
                let id = match &feature.properties()[0] {
                    PropValue::Str(Some(s)) if s == "arterial" => 1,
                    PropValue::Str(Some(s)) if s == "local" => 0,
                    other => panic!("unexpected class {other:?}"),
                };
                let (owner, (u, v)) = owned_point(lamps[id].0, z).unwrap();
                assert_eq!(owner, (x, y));
                assert_eq!(feature.geometry(), &Geometry::Point(Point::new(u, v)));
                counts.entry(z).or_insert(Vec::new()).push(id);
            }
        }
    }
    assert!(street_only);
    assert_eq!(counts.len(), 3);
    for z in 13..=15 {
        let mut ids = counts[&z].clone();
        ids.sort_unstable();
        assert_eq!(ids, [0, 1]);
    }
}
