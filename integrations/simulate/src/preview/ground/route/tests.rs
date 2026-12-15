use super::*;

fn pack(w: f64, e: f64) -> Pack {
    let layers = [ArchiveProfile {
        min_zoom: 7,
        max_zoom: 10,
        max_tile_bytes: None,
        mlt_layer_tag: None,
    }; 2];
    Pack {
        bounds: GeoBbox::new(w, 40.7, e, 41.3).unwrap(),
        layers,
    }
}

#[test]
fn base_precedes_detail_and_overlapping_xyz_is_charged_only_once() {
    let packs = [pack(-74.1, -72.6), pack(-73.2, -71.7)];
    let base = Window::new(pack(-74.1, -71.7).bounds, 7).unwrap().count() * TILE_BYTES * 2;
    assert!(matches!(
        allocate(&packs, base - 1, &[]),
        Err(GroundError::Capacity { .. })
    ));
    let (plan, bytes) = allocate(&packs, base, &[]).unwrap();
    assert_eq!(bytes, base);
    assert_eq!(plan[0], plan[1]);
    assert!(plan[0].keys().all(|t| t.zoom == 7));
    let (plan, bytes) = allocate(&packs, 128 << 20, &[]).unwrap();
    let expected = (7..=10)
        .map(|z| Window::new(pack(-74.1, -71.7).bounds, z).unwrap().count())
        .sum::<u64>();
    assert_eq!(bytes, expected * TILE_BYTES * 2);
    assert_eq!(plan[0].len(), expected as usize);
    assert_eq!(plan[0], plan[1]);
}

#[test]
fn constrained_imagery_prioritizes_both_terminals_and_the_cruise_track() {
    let p = pack(-75., -70.);
    let focus = [[-74.5, 41.], [-72.5, 41.], [-70.5, 41.]];
    let cap = Window::new(p.bounds, 7).unwrap().count() * 2 + 21;
    let (levels, used) = allocate(&[p], cap * TILE_BYTES, &focus).unwrap();
    for [lon, lat] in focus {
        let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, 10);
        assert!(levels[1].contains_key(&TileId { zoom: 10, x, y }));
    }
    assert!(used <= cap * TILE_BYTES);
}

#[test]
fn approach_tiles_follow_the_track_outside_the_terminal_ring() {
    let mut approach = pack(-71.077, -70.968);
    approach.bounds = GeoBbox::new(-71.077, 42.323, -70.968, 42.406).unwrap();
    approach.layers[DEM].min_zoom = 11;
    approach.layers[DEM].max_zoom = 13;
    approach.layers[PHOTO].min_zoom = 11;
    approach.layers[PHOTO].max_zoom = 15;
    let mut cruise = pack(-72.41, -70.70);
    cruise.bounds = GeoBbox::new(-72.41, 41.26, -70.70, 42.83).unwrap();
    let focus = [[-72., 41.8], [-71.066, 42.331], [-71.01, 42.36]];
    let (layers, used) = allocate(&[cruise, approach], 16 << 20, &focus).unwrap();
    let (x, y) = earth3d_core::lon_lat_to_tile_xy(-71.066, 42.331, 15);
    assert_eq!(layers[PHOTO].get(&TileId { zoom: 15, x, y }), Some(&1));
    assert!(used <= 16 << 20);
}

#[test]
fn intermediate_city_gets_fine_dem_before_unrelated_rectangle_upgrades() {
    let mut city = pack(-73.9, -73.85);
    city.layers[DEM].max_zoom = 13;
    city.layers[PHOTO].max_zoom = 15;
    let route = [[-74.5, 41.], [-73.88, 41.], [-70.5, 41.]];
    let cap = 32 << 20;
    let (plan, used) = allocate(&[pack(-75., -70.), city], cap, &route).unwrap();
    let (x, y) = earth3d_core::lon_lat_to_tile_xy(-73.88, 41., 13);
    assert_eq!(plan[DEM].get(&TileId { zoom: 13, x, y }), Some(&1));
    assert!(used <= cap);
}

#[test]
fn route_checks_both_host_queries_and_accepts_coarser_imagery() {
    let mut catalog = CatalogScenery::new();
    let west = TileId {
        zoom: 1,
        x: 0,
        y: 0,
    };
    let east = TileId { x: 1, ..west };
    let points = [[-0.01, 40.], [0.01, 40.]];
    let mut data = io::Cursor::new(Vec::new());
    let rgb = image::RgbImage::from_pixel(256, 256, image::Rgb([128, 42, 0]));
    rgb.write_to(&mut data, image::ImageFormat::Png).unwrap();
    insert(&mut catalog, TERRAIN, west, data.get_ref()).unwrap();
    let mut photo = io::Cursor::new(Vec::new());
    rgb.write_to(&mut photo, image::ImageFormat::Jpeg).unwrap();
    insert(&mut catalog, IMAGERY, west, photo.get_ref()).unwrap();
    assert!(matches!(
        validate_samples(&catalog, &points),
        Err(GroundError::MissingSample {
            index: 1,
            kind: TERRAIN
        })
    ));
    insert(&mut catalog, TERRAIN, east, data.get_ref()).unwrap();
    assert!(matches!(
        validate_samples(&catalog, &points),
        Err(GroundError::MissingSample {
            index: 1,
            kind: IMAGERY
        })
    ));
    let root = TileId {
        zoom: 0,
        x: 0,
        y: 0,
    };
    insert(&mut catalog, IMAGERY, root, photo.get_ref()).unwrap();
    validate_samples(&catalog, &points).unwrap();
}
