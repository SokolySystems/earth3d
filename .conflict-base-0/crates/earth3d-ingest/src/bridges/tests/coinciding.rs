//! Decks that would lie in each other, and decks that would lie beside the ways they carry.

use super::*;

/// A track of the line "Line" on `layer` through `pts`.
fn track(id: i64, name: &str, layer: &str, pts: &[(f64, f64)]) -> OsmWay {
    let tags = [
        ("railway", "subway"),
        ("bridge", "yes"),
        ("name", name),
        ("layer", layer),
    ];
    way(id, &tags, pts)
}

/// The point `along_m` from `(0, side_m)` on the heading the viaduct takes past its bend.
fn past_bend(along_m: f64, side_m: f64) -> (f64, f64) {
    let heading = 6.0_f64.to_radians();
    (along_m * heading.cos(), side_m + along_m * heading.sin())
}

/// Two tracks of one viaduct that bends slightly at the origin. The ways of the second track
/// are cut so that the one past the bend is longer than its neighbour, which puts its middle
/// further from the line of the longest way than a straight structure reaches.
fn bent_viaduct(name_past_bend: &str, layer_past_bend: &str) -> Vec<OsmWay> {
    vec![
        track(1, "Line", "2", &[(-2400.0, 0.0), (0.0, 0.0)]),
        track(2, "Line", "2", &[(0.0, 0.0), past_bend(1000.0, 0.0)]),
        track(3, "Line", "2", &[(-2300.0, 4.0), (0.0, 4.0)]),
        track(
            4,
            name_past_bend,
            layer_past_bend,
            &[(0.0, 4.0), past_bend(650.0, 4.0), past_bend(1300.0, 4.0)],
        ),
    ]
}

#[test]
fn tracks_cut_differently_past_a_bend_are_one_viaduct() {
    let b = one(&bent_viaduct("Line", "2"));
    let mut carried = b.carried_way_ids.clone();
    carried.sort_unstable();
    assert_eq!(carried, [1, 2, 3, 4]);
}

#[test]
fn a_track_on_another_level_past_the_bend_is_not_on_that_deck() {
    let bridges = bridges_from_osm(&bent_viaduct("Line", "3"), bbox(), None);
    assert_eq!(bridges.len(), 2, "{bridges:?}");
}

#[test]
fn a_line_named_otherwise_past_the_bend_keeps_its_own_structure() {
    let bridges = bridges_from_osm(&bent_viaduct("Branch", "2"), bbox(), None);
    assert_eq!(bridges.len(), 2, "{bridges:?}");
}

/// Two carriageways 4 m either side of the east axis and a ramp leaving them. The ramp has
/// most of the vertices: their mean lies beside the carriageways, and the line fitted through
/// them leans towards it.
fn carriageways_with_a_ramp() -> Vec<OsmWay> {
    let ramp: Vec<(f64, f64)> = (0..=40)
        .map(|i| f64::from(i) * 7.5)
        .map(|e| (e, -10.0 - e * 0.1))
        .collect();
    let link = [
        ("highway", "primary_link"),
        ("bridge", "yes"),
        ("name", "Span"),
    ];
    vec![
        deck(1, 4.0, 600.0, &[]),
        deck(2, -4.0, 600.0, &[]),
        way(3, &link, &ramp),
    ]
}

/// North offset in metres of the middle of the centre line of `b`.
fn mid_north_m(b: &BridgeSpec) -> f64 {
    let mid = b
        .centerline
        .get(b.centerline.len() / 2)
        .expect("a centre line");
    (mid.lat - LAT0) * 110_574.0
}

#[test]
fn a_straight_deck_lies_on_its_carriageways_not_on_the_mean_of_its_vertices() {
    let b = one(&carriageways_with_a_ramp());
    assert_eq!(b.centerline.len(), 3, "a straight deck");
    for p in &b.centerline {
        let north_m = (p.lat - LAT0) * 110_574.0;
        assert!(
            north_m.abs() < 1.0,
            "deck centre {north_m} m beside the carriageways"
        );
    }
}

#[test]
fn a_straight_deck_stays_over_the_supports_mapped_for_it() {
    let fitted = mid_north_m(&one(&carriageways_with_a_ramp()));
    assert!(fitted.abs() < 1.0, "{fitted}");
    // Piers mapped beside the carriageways say the deck is not theirs alone.
    let mut ways = carriageways_with_a_ramp();
    for (id, east_m) in [(8, 200.0), (9, 400.0)] {
        let c = (east_m, -12.0);
        let ring = [
            (c.0 - 3.0, c.1 - 3.0),
            (c.0 + 3.0, c.1 - 3.0),
            (c.0 + 3.0, c.1 + 3.0),
            (c.0 - 3.0, c.1 + 3.0),
            (c.0 - 3.0, c.1 - 3.0),
        ];
        ways.push(way(id, &[("bridge:support", "pier")], &ring));
    }
    let held = mid_north_m(&one(&ways));
    assert!(held < -1.0, "deck centre {held} m: moved off its piers");
}

#[test]
fn a_deck_for_two_paths_far_apart_is_not_laid_on_one_of_them() {
    // The longer path has most of the vertices, and neither lies along the line fitted
    // through both: a deck moved onto the longer one would leave the other without any.
    let path = [("highway", "footway"), ("bridge", "yes"), ("name", "Span")];
    let long: Vec<(f64, f64)> = (0..=12).map(|i| (f64::from(i) * 10.0, 0.0)).collect();
    let ways = [
        way(1, &path, &long),
        way(2, &path, &[(30.0, 16.0), (60.0, 16.0), (90.0, 16.0)]),
    ];
    let b = one(&ways);
    let north_m = mid_north_m(&b);
    assert!(
        north_m > 1.0 && north_m < 15.0,
        "deck centre {north_m} m: on one path only"
    );
}
