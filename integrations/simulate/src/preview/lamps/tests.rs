use super::*;
use sim_scenery::{TerrariumTile, TileId};

#[test]
fn budgets_include_depth_and_both_copies_at_physical_resolution() {
    assert_eq!(
        payload([640, 360], 2904),
        Some(640 * 360 * 4 + 2904 * 32 + 96)
    );
    assert_eq!(payload([u32::MAX, u32::MAX], 1), None);
}

// A one-point MVT layer, extent 4096, with its MoveTo at (2048,2048).
const POINT:&[u8]=b"\x1a\x1f\x0a\x0dstreet_lights\x12\x09\x18\x01\x22\x05\x09\x80\x20\x80\x20\x28\x80\x20\x78\x02";

fn data() -> Tiles {
    let bounds = earth3d_core::tile_bounds(13, 2415, 3077);
    let lat = (bounds.min_lat + bounds.max_lat) / 2.;
    let lon = (bounds.min_lon + bounds.max_lon) / 2.;
    Tiles {
        origin: Geodetic::from_degrees(lat, lon, 0.),
        capacity: 1,
        payload: payload([640, 360], 1).unwrap(),
        remaining: AtomicUsize::new(1),
        cells: [(13, 2415, 3077), (13, 2415, 3078)]
            .map(|key| (key, OnceLock::new()))
            .into(),
    }
}

#[test]
fn one_signed_point_is_grounded_once_even_on_duplicate_delivery() {
    let tiles = data();
    let key = (13, 2415, 3077);
    let mut ground = CatalogScenery::new();
    ground
        .insert_elevation(
            TileId {
                zoom: 0,
                x: 0,
                y: 0,
            },
            TerrariumTile::from_heights(16, 16, vec![20.; 256]).unwrap(),
        )
        .unwrap();
    for _ in 0..2 {
        tiles.collect(key, &ground, POINT);
    }
    let rows = tiles.cells[&key].get().unwrap();
    assert_eq!(rows.len(), 1);
    let [east, north, up, class] = rows[0]
        .as_chunks::<4>()
        .0
        .first_chunk::<4>()
        .unwrap()
        .map(f32::from_le_bytes);
    assert!(east.abs() < 0.1 && north.abs() < 1.0);
    assert!((up - 27.).abs() < 0.01);
    assert_eq!(class, 0.);
    let other = (13, 2415, 3078);
    tiles.collect(other, &ground, POINT);
    assert!(tiles.cells[&other].get().unwrap().is_empty());
}

#[test]
fn missing_elevation_or_invalid_optional_geometry_produces_no_lamp() {
    let key = (13, 2415, 3077);
    for bytes in [POINT, &POINT[..6]] {
        let tiles = data();
        tiles.collect(key, &CatalogScenery::new(), bytes);
        assert!(tiles.cells[&key].get().unwrap().is_empty());
    }
}
