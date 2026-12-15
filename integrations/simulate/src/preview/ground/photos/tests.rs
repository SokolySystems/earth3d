use super::*;

fn source(owner: usize, max_zoom: u8) -> Photo {
    Photo {
        owner,
        profile: ArchiveProfile {
            min_zoom: 7,
            max_zoom,
            max_tile_bytes: None,
            mlt_layer_tag: None,
        },
        bounds: GeoBbox::new(-76., 39., -72., 43.).unwrap(),
    }
}

#[test]
fn overlapping_archives_choose_the_detailed_owner_once_within_budget() {
    let field = sim_scenery::builtin_airport_database()
        .by_code("KLGA")
        .unwrap()
        .1;
    let positions = focus(field);
    let mut maps = [source(0, 10), source(1, 15)];
    let small = select(&mut maps, &positions, 20).unwrap();
    assert_eq!(small.len(), 20);
    assert!(small.values().all(|&i| i == 1));
    assert!(small.keys().any(|t| t.zoom == 15));
    assert_eq!(select(&mut maps, &positions, 0).unwrap().len(), 0);
    let large = select(&mut maps, &positions, 128).unwrap();
    assert!(small.iter().all(|(id, owner)| large.get(id) == Some(owner)));
    for [lon, lat] in positions {
        let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, 15);
        assert!(large.contains_key(&TileId { zoom: 15, x, y }));
    }
}

#[test]
fn a_cruise_archive_only_supplies_context_at_the_field() {
    let mut maps = [source(0, 10)];
    let tiles = select(&mut maps, &[[-73.88, 40.78]], 256).unwrap();
    assert_eq!(tiles.len(), 2);
    assert!(tiles.contains_key(&TileId {
        zoom: 10,
        x: 302,
        y: 384
    }));
    let centre = earth3d_core::tile_bounds(10, 301, 384);
    let mid = [
        (centre.min_lon + centre.max_lon) / 2.,
        (centre.min_lat + centre.max_lat) / 2.,
    ];
    assert_eq!(select(&mut maps, &[mid], 256).unwrap().len(), 1);
    assert_eq!(tiles.keys().next().unwrap().zoom, 10);
    assert!(select(&mut maps, &[[0., 0.]], 256).unwrap().is_empty());
}
