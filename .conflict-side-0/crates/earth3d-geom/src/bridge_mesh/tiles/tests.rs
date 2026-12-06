use super::*;
use crate::bridge_mesh::tests::stone_suspension;
use earth3d_core::{LonLat, geodetic_to_enu};

fn shifted(base: &BridgeSpec, dlon: f64, id: &str) -> BridgeSpec {
    let mut b = base.clone();
    b.id = id.to_string();
    let shift = |p: &mut LonLat| p.lon += dlon;
    b.centerline.iter_mut().for_each(shift);
    b.tower_coords.iter_mut().for_each(shift);
    b.anchorage_coords.iter_mut().for_each(shift);
    b
}

fn region() -> GeoBbox {
    GeoBbox {
        min_lon: 9.99,
        min_lat: -0.03,
        max_lon: 10.12,
        max_lat: 0.01,
    }
}

#[test]
fn distant_bridges_land_in_separate_tiles_and_none_is_cut() {
    let base = stone_suspension();
    let bridges = [base.clone(), shifted(&base, 0.1, "far")];
    let tiles = generate_bridge_tile_meshes(&bridges, region(), 1_500.0);
    assert_eq!(tiles.len(), 2);
    let whole = generate_bridges_mesh(&bridges[..1], (10.0, 0.0, 0.0))
        .positions
        .len();
    assert!(tiles.iter().all(|t| t.mesh.positions.len() == whole));
}

#[test]
fn tile_volume_covers_every_emitted_vertex() {
    let base = stone_suspension();
    let bridges = [base.clone(), shifted(&base, 0.1, "far")];
    for t in generate_bridge_tile_meshes(&bridges, region(), 1_500.0) {
        let lat = (t.bounds.min_lat + t.bounds.max_lat) * 0.5;
        let lon = (t.bounds.min_lon + t.bounds.max_lon) * 0.5;
        let east = |lon: f64| geodetic_to_enu(lon, lat, 0.0, t.origin)[0];
        let north = |lat: f64| geodetic_to_enu(lon, lat, 0.0, t.origin)[1];
        let (e0, e1) = (east(t.bounds.min_lon), east(t.bounds.max_lon));
        let (n0, n1) = (north(t.bounds.min_lat), north(t.bounds.max_lat));
        for p in &t.mesh.positions {
            let (e, n, up) = (f64::from(p[0]), -f64::from(p[2]), f64::from(p[1]));
            assert!(e >= e0 && e <= e1, "east {e} outside {e0}..{e1}");
            assert!(n >= n0 && n <= n1, "north {n} outside {n0}..{n1}");
            assert!(up >= t.height_range.0 && up <= t.height_range.1);
        }
        assert!(
            t.height_range.1 >= 80.0,
            "tower height is inside the volume"
        );
    }
}

#[test]
fn bridge_goes_whole_into_the_bin_of_its_midpoint() {
    let base = stone_suspension();
    // A grid of 3 km cells puts the bridge's start and end in different cells.
    let tiles = generate_bridge_tile_meshes(std::slice::from_ref(&base), region(), 3_000.0);
    assert_eq!(tiles.len(), 1);
    let whole = generate_bridges_mesh(std::slice::from_ref(&base), (10.0, 0.0, 0.0))
        .positions
        .len();
    assert_eq!(tiles[0].mesh.positions.len(), whole);
}
