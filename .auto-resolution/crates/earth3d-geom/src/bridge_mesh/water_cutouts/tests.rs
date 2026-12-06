use super::*;
use crate::bridge_mesh::tests::stone_suspension;
use earth3d_core::{FootprintPolygon, WaterClass};

fn square(lon: f64, lat: f64, half_m: f64) -> Vec<LonLat> {
    let (dx, dy) = (half_m / 111_320.0, half_m / 110_574.0);
    vec![
        LonLat {
            lon: lon - dx,
            lat: lat - dy,
        },
        LonLat {
            lon: lon + dx,
            lat: lat - dy,
        },
        LonLat {
            lon: lon + dx,
            lat: lat + dy,
        },
        LonLat {
            lon: lon - dx,
            lat: lat + dy,
        },
    ]
}

fn river(holes: Vec<Vec<LonLat>>) -> WaterPolygon {
    WaterPolygon {
        id: "river".to_string(),
        class: WaterClass::River,
        is_salt: false,
        elev_m: 0.0,
        polygon: FootprintPolygon {
            exterior: square(10.006, -0.0079, 5_000.0),
            interiors: holes,
        },
    }
}

#[test]
fn small_pier_cutouts_under_the_deck_are_flooded_but_islands_and_distant_piers_stay() {
    let bridge = stone_suspension();
    let mid = bridge.centerline[1];
    let pier = square(mid.lon, mid.lat, 20.0);
    let island = square(mid.lon, mid.lat, 300.0);
    let far = square(mid.lon + 0.01, mid.lat + 0.01, 20.0);
    let mut waters = [river(vec![pier, island.clone(), far.clone()])];
    let dropped = drop_water_cutouts_under_bridges(&mut waters, &[bridge]);
    assert_eq!(dropped, 1);
    assert_eq!(waters[0].polygon.interiors, vec![island, far]);
}

#[test]
fn nothing_changes_without_bridges() {
    let hole = square(10.006, -0.0079, 20.0);
    let mut waters = [river(vec![hole])];
    assert_eq!(drop_water_cutouts_under_bridges(&mut waters, &[]), 0);
    assert_eq!(waters[0].polygon.interiors.len(), 1);
}
