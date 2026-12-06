//! A structure is the ways that reach each other, not every way lying on one line.

use super::*;

fn road(id: i64, highway: &str, name: &str, pts: &[(f64, f64)]) -> OsmWay {
    way(
        id,
        &[("highway", highway), ("bridge", "yes"), ("name", name)],
        pts,
    )
}

fn ring(id: i64, (east, north): ((f64, f64), (f64, f64))) -> OsmWay {
    way(
        id,
        &[("man_made", "bridge")],
        &[
            (east.0, north.0),
            (east.1, north.0),
            (east.1, north.1),
            (east.0, north.1),
            (east.0, north.0),
        ],
    )
}

fn carrying(bridges: &[BridgeSpec], id: i64) -> &BridgeSpec {
    bridges
        .iter()
        .find(|b| b.carried_way_ids.contains(&id))
        .expect("a bridge carries the way")
}

/// East metres of the fixture origin at which the centre line of `bridge` starts.
fn first_east_m(bridge: &BridgeSpec) -> f64 {
    let lons = bridge.centerline.iter().map(|p| p.lon);
    (lons.fold(f64::INFINITY, f64::min) - LON0) * 111_320.0 * LAT0.to_radians().cos()
}

#[test]
fn a_bridge_on_the_prolongation_of_a_viaduct_chained_in_by_a_crossing_road_stays_apart() {
    let ways = [
        road(1, "motorway", "Viaduct", &[(300.0, 6.0), (2300.0, 6.0)]),
        road(2, "motorway", "Viaduct", &[(300.0, -6.0), (2300.0, -6.0)]),
        // A street bridge 240 m short of the viaduct, on its line, under a ring road that
        // turns away and ends on the structure the viaduct starts from.
        road(3, "trunk", "Street", &[(0.0, 4.0), (60.0, 4.0)]),
        road(4, "trunk", "Street", &[(0.0, -4.0), (60.0, -4.0)]),
        ring(5, ((-5.0, 65.0), (-14.0, 14.0))),
        road(6, "motorway", "Ring", &[(20.0, -10.0), (60.0, 220.0)]),
        road(7, "motorway", "Ring", &[(60.0, 220.0), (290.0, 30.0)]),
        ring(8, ((270.0, 350.0), (-15.0, 35.0))),
    ];
    let bridges = bridges_from_osm(&ways, bbox(), None);
    let viaduct = carrying(&bridges, 1);
    assert!(viaduct.carried_way_ids.contains(&2), "{viaduct:?}");
    assert!(
        !viaduct.carried_way_ids.contains(&3) && !viaduct.carried_way_ids.contains(&4),
        "the viaduct took in the street bridge: {:?}",
        viaduct.carried_way_ids
    );
    let start = first_east_m(viaduct);
    assert!(start > 250.0, "viaduct deck starts {start} m east");
    let street = carrying(&bridges, 3);
    assert_eq!(street.carried_way_ids, vec![3, 4]);
}

#[test]
fn stubs_far_apart_on_one_line_are_not_one_structure() {
    let ways = [
        road(1, "motorway", "Loop", &[(0.0, 0.0), (120.0, 0.0)]),
        road(2, "motorway", "Loop", &[(120.0, 0.0), (660.0, 400.0)]),
        road(3, "motorway", "Loop", &[(660.0, 400.0), (1200.0, 0.0)]),
        road(4, "motorway", "Loop", &[(1200.0, 0.0), (1320.0, 0.0)]),
    ];
    let bridges = bridges_from_osm(&ways, bbox(), None);
    let first = carrying(&bridges, 1);
    assert!(
        !first.carried_way_ids.contains(&4),
        "one girder spans the stubs: {:?}",
        first.carried_way_ids
    );
    for bridge in &bridges {
        for id in &bridge.carried_way_ids {
            let way = ways.iter().find(|w| w.id == *id).expect("input way");
            let near = way.geom.iter().all(|p| {
                bridge
                    .bbox()
                    .is_some_and(|b| b.min_lon - 1e-4 <= p.lon && p.lon <= b.max_lon + 1e-4)
            });
            assert!(near, "{} lies off the deck of {}", id, bridge.id);
        }
    }
}

#[test]
fn decks_apart_on_an_outline_that_heads_across_them_stay_one_bridge() {
    let ways = [
        road(1, "primary", "West", &[(0.0, 0.0), (200.0, 0.0)]),
        road(2, "primary", "East", &[(300.0, 0.0), (500.0, 0.0)]),
        ring(3, ((-5.0, 505.0), (-300.0, 300.0))),
    ];
    let bridges = bridges_from_osm(&ways, bbox(), None);
    assert_eq!(carrying(&bridges, 1).carried_way_ids, vec![1, 2]);
}
