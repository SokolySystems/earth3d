//! A declared truss, arch or cable form holds for the structure it is declared on, not for
//! the whole line chained through it.

use super::*;

fn track(id: i64, north_m: f64, (from_m, to_m): (f64, f64), extra: &[(&str, &str)]) -> OsmWay {
    let mut tags = vec![("railway", "rail"), ("bridge", "yes"), ("name", "Line")];
    tags.extend_from_slice(extra);
    way(id, &tags, &[(from_m, north_m), (to_m, north_m)])
}

fn ring(id: i64, tags: &[(&str, &str)], span_m: (f64, f64)) -> OsmWay {
    ring_of(id, tags, span_m, 12.0)
}

fn ring_of(id: i64, tags: &[(&str, &str)], (from_m, to_m): (f64, f64), half_m: f64) -> OsmWay {
    let mut all = vec![("man_made", "bridge")];
    all.extend_from_slice(tags);
    way(
        id,
        &all,
        &[
            (from_m, -half_m),
            (to_m, -half_m),
            (to_m, half_m),
            (from_m, half_m),
            (from_m, -half_m),
        ],
    )
}

fn carrying(bridges: &[BridgeSpec], id: i64) -> &BridgeSpec {
    bridges
        .iter()
        .find(|b| b.carried_way_ids.contains(&id))
        .expect("a bridge carries the way")
}

fn length_m(bridge: &BridgeSpec) -> f64 {
    let lons = || bridge.centerline.iter().map(|p| p.lon);
    let span = lons().fold(f64::NEG_INFINITY, f64::max) - lons().fold(f64::INFINITY, f64::min);
    span * 111_320.0 * LAT0.to_radians().cos()
}

const TRUSS: [(&str, &str); 2] = [("bridge:structure", "truss"), ("name", "River Bridge")];

#[test]
fn a_truss_outline_on_a_viaduct_bounds_the_truss_to_the_ways_on_it() {
    let ways = [
        track(1, 2.0, (0.0, 600.0), &[]),
        track(2, -2.0, (0.0, 600.0), &[]),
        track(3, 2.0, (600.0, 770.0), &[("bridge", "movable")]),
        track(4, -2.0, (600.0, 770.0), &[("bridge", "movable")]),
        track(5, 2.0, (770.0, 2000.0), &[]),
        track(6, -2.0, (770.0, 2000.0), &[]),
        ring(7, &TRUSS, (598.0, 772.0)),
    ];
    let bridges = bridges_from_osm(&ways, bbox(), None);
    let truss = carrying(&bridges, 3);
    assert_eq!(truss.style, BridgeStyle::Truss);
    assert_eq!(truss.carried_way_ids, vec![3, 4]);
    assert!(length_m(truss) < 180.0, "truss spans {}", length_m(truss));
    for (id, pair) in [(1, vec![1, 2]), (5, vec![5, 6])] {
        let viaduct = carrying(&bridges, id);
        assert_eq!(viaduct.style, BridgeStyle::Beam, "{}", viaduct.id);
        assert_eq!(viaduct.carried_way_ids, pair);
    }
}

#[test]
fn approaches_named_for_the_bridge_or_on_an_outline_of_their_own_stay_with_it() {
    let road = |id: i64, name: &str, span: (f64, f64)| {
        let tags = [("highway", "trunk"), ("bridge", "yes"), ("name", name)];
        way(id, &tags, &[(span.0, 0.0), (span.1, 0.0)])
    };
    let ways = [
        road(1, "River Bridge", (300.0, 1300.0)),
        road(2, "River Bridge Upper Level", (0.0, 300.0)),
        road(3, "River Bridge Promenade", (-200.0, 0.0)),
        way(
            4,
            &[("highway", "trunk_link"), ("bridge", "yes")],
            &[(1300.0, 0.0), (1500.0, 0.0)],
        ),
        ring(5, &TRUSS, (298.0, 1302.0)),
        ring(6, &[], (1298.0, 1502.0)),
    ];
    let bridge = one(&ways);
    assert_eq!(bridge.style, BridgeStyle::Truss);
    assert_eq!(bridge.carried_way_ids, vec![1, 2, 3, 4]);
}

#[test]
fn a_way_running_on_past_an_arch_outline_is_not_an_arch() {
    let arch = [("bridge:structure", "arch")];
    let ways = [
        way(
            1,
            &[("railway", "rail"), ("bridge", "yes"), ("name", "Line")],
            &[(0.0, 0.0), (715.0, 0.0), (915.0, 0.0), (1500.0, 0.0)],
        ),
        ring_of(2, &arch, (700.0, 730.0), 4.0),
        ring_of(3, &arch, (900.0, 930.0), 4.0),
    ];
    let bridges = bridges_from_osm(&ways, bbox(), None);
    let viaduct = carrying(&bridges, 1);
    assert_eq!(viaduct.style, BridgeStyle::Beam);
    assert!(
        bridges.iter().all(|b| b.style != BridgeStyle::Arch),
        "an arch spans the outlines: {bridges:?}"
    );
}

#[test]
fn a_truss_declared_on_deck_ways_takes_the_track_beside_them_not_the_line_beyond() {
    let truss = [("bridge:structure", "truss")];
    let ways = [
        track(1, 2.0, (0.0, 600.0), &[]),
        track(2, 2.0, (600.0, 800.0), &truss),
        way(
            3,
            &[("railway", "rail"), ("bridge", "yes")],
            &[(600.0, -2.0), (800.0, -2.0)],
        ),
        track(4, 2.0, (800.0, 1700.0), &[]),
    ];
    let bridges = bridges_from_osm(&ways, bbox(), None);
    let span = carrying(&bridges, 2);
    assert_eq!(span.style, BridgeStyle::Truss);
    assert_eq!(span.carried_way_ids, vec![2, 3]);
    assert_eq!(carrying(&bridges, 1).style, BridgeStyle::Beam);
    assert_eq!(carrying(&bridges, 4).style, BridgeStyle::Beam);
}
