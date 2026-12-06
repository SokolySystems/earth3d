use std::collections::BTreeMap;

use earth3d_core::{BridgeStyle, GeoBbox};

use super::*;
use crate::bridges::{bridges_from_osm, ingest_osm};

mod ramps;

const LAT0: f64 = 10.0;
const LON0: f64 = 5.0;
const SPAN_M: f64 = 700.0;
const RISE_M: f64 = 80.0;

fn frame() -> LocalFrame {
    LocalFrame::new(LonLat {
        lon: LON0,
        lat: LAT0,
    })
}

fn bbox() -> GeoBbox {
    GeoBbox {
        min_lon: LON0 - 0.05,
        min_lat: LAT0 - 0.05,
        max_lon: LON0 + 0.05,
        max_lat: LAT0 + 0.05,
    }
}

fn way(id: i64, tags: &[(&str, &str)], pts: &[(f64, f64)]) -> OsmWay {
    OsmWay {
        id,
        tags: tags
            .iter()
            .map(|&(k, v)| (k.to_string(), v.to_string()))
            .collect::<BTreeMap<_, _>>(),
        nodes: (0..pts.len() as i64).map(|i| id * 1000 + i).collect(),
        geom: pts.iter().map(|&(e, n)| frame().to_lonlat(e, n)).collect(),
    }
}

/// North offset of a viaduct that swings `RISE_M` off the line between its ends.
fn swing(east_m: f64) -> f64 {
    let t = east_m / SPAN_M;
    4.0 * RISE_M * t * (1.0 - t)
}

/// A way along the swing, `side_m` north of it, from `from_m` to `to_m` east.
fn along_swing(id: i64, highway: &str, side_m: f64, (from_m, to_m): (f64, f64)) -> OsmWay {
    let pts: Vec<(f64, f64)> = (0..=35)
        .map(|i| from_m + (to_m - from_m) * f64::from(i) / 35.0)
        .map(|e| (e, swing(e) + side_m))
        .collect();
    way(
        id,
        &[("highway", highway), ("bridge", "yes"), ("name", "Viaduct")],
        &pts,
    )
}

fn straight(id: i64, north_m: f64) -> OsmWay {
    way(
        id,
        &[("highway", "primary"), ("bridge", "yes"), ("name", "Span")],
        &[(0.0, north_m), (350.0, north_m), (SPAN_M, north_m)],
    )
}

fn laid(ways: &[OsmWay]) -> Lay {
    let xy: Vec<(f64, f64)> = ways
        .iter()
        .flat_map(|w| w.geom.iter().map(|p| frame().to_xy(*p)))
        .collect();
    let axis = Axis::fit(&xy).expect("axis");
    let refs: Vec<&OsmWay> = ways.iter().collect();
    lay(&refs, &axis, &frame())
}

fn fitted(ways: &[OsmWay]) -> Option<Alignment> {
    match laid(ways) {
        Lay::Along(found) => Some(found),
        Lay::Straight | Lay::Apart => None,
    }
}

/// Distance in metres from `p` to the polyline `line`.
fn off_line(line: &[LonLat], p: LonLat) -> f64 {
    let q = frame().to_xy(p);
    line.windows(2)
        .map(|w| {
            let (a, b) = (frame().to_xy(w[0]), frame().to_xy(w[1]));
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = (((q.0 - a.0) * dx + (q.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (q.0 - a.0 - dx * t).hypot(q.1 - a.1 - dy * t)
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn a_bending_viaduct_is_followed_along_its_carriageway() {
    let road = along_swing(1, "primary", 0.0, (0.0, SPAN_M));
    let found = fitted(core::slice::from_ref(&road)).expect("alignment");
    assert!(found.line.len() > 3, "{} vertices", found.line.len());
    for p in &road.geom {
        let off = off_line(&found.line, *p);
        assert!(off < 1.0, "carriageway vertex {off} m off the deck line");
    }
    assert!((found.width_m - 9.0).abs() < 0.5, "{}", found.width_m);
}

#[test]
fn the_deck_line_runs_between_two_carriageways_and_spans_both() {
    let ways = [
        along_swing(1, "primary", 6.0, (0.0, SPAN_M)),
        along_swing(2, "primary", -6.0, (0.0, SPAN_M)),
    ];
    let found = fitted(&ways).expect("alignment");
    for p in ways.iter().flat_map(|w| &w.geom) {
        let off = off_line(&found.line, *p);
        assert!((4.5..7.5).contains(&off), "carriageway {off} m off centre");
    }
    assert!((found.width_m - 21.0).abs() < 1.5, "{}", found.width_m);
}

#[test]
fn straight_carriageways_keep_the_straight_axis() {
    assert_eq!(fitted(&[straight(1, 6.0), straight(2, -6.0)]), None);
}

#[test]
fn a_path_leaving_a_straight_deck_does_not_bend_it() {
    let path = way(
        3,
        &[("highway", "footway"), ("bridge", "yes"), ("name", "Span")],
        &[(300.0, 12.0), (500.0, 40.0), (SPAN_M, 90.0)],
    );
    assert_eq!(fitted(&[straight(1, 6.0), straight(2, -6.0), path]), None);
}

#[test]
fn a_part_way_path_and_a_gap_between_ways_do_not_kink_the_line() {
    let ways = [
        along_swing(1, "primary", 0.0, (0.0, 300.0)),
        along_swing(2, "primary", 0.0, (340.0, SPAN_M)),
        along_swing(3, "footway", 7.0, (200.0, 500.0)),
    ];
    let found = fitted(&ways).expect("alignment");
    for p in ways.iter().take(2).flat_map(|w| &w.geom) {
        let off = off_line(&found.line, *p);
        assert!(off < 6.0, "carriageway vertex {off} m off the deck line");
    }
}

#[test]
fn ingest_lays_a_girder_deck_on_the_bend_and_a_truss_span_on_the_axis() {
    let road = along_swing(1, "primary", 0.0, (0.0, SPAN_M));
    let girder = bridges_from_osm(core::slice::from_ref(&road), bbox(), None);
    let [girder] = girder.as_slice() else {
        panic!("{girder:?}");
    };
    assert_eq!(girder.style, BridgeStyle::Beam);
    let apex = frame().to_lonlat(SPAN_M * 0.5, RISE_M);
    assert!(off_line(&girder.centerline, apex) < 1.0);

    let mut truss = road;
    truss
        .tags
        .insert("bridge:structure".to_string(), "truss".to_string());
    let truss = bridges_from_osm(&[truss], bbox(), None);
    let [truss] = truss.as_slice() else {
        panic!("{truss:?}");
    };
    assert_eq!(truss.style, BridgeStyle::Truss);
    let [a, mid, b] = truss.centerline.as_slice() else {
        panic!("{:?}", truss.centerline);
    };
    assert!(
        off_line(&[*a, *b], *mid) < 1e-6,
        "a truss spans a straight axis"
    );
}

/// A way `side_m` north of a line swinging `rise_m` off the chord, from `from_m` to `to_m` east.
fn beside(
    id: i64,
    highway: &str,
    (rise_m, side_m): (f64, f64),
    (from_m, to_m): (f64, f64),
) -> OsmWay {
    let pts: Vec<(f64, f64)> = (0..=35)
        .map(|i| from_m + (to_m - from_m) * f64::from(i) / 35.0)
        .map(|e| (e, swing(e) * rise_m / RISE_M + side_m))
        .collect();
    way(id, &[("highway", highway), ("bridge", "yes")], &pts)
}

#[test]
fn a_carriageway_alongside_a_path_neither_widens_its_deck_nor_keeps_it_off_the_course() {
    // The straight axis sees the path and the carriageway and finds them apart; along the
    // course the carriageway lies within reach of the path.
    let bend = 40.0;
    let path = beside(1, "footway", (bend, 0.0), (0.0, SPAN_M));
    let road = beside(2, "motorway", (bend, -11.0), (140.0, 250.0));
    let found = fitted(&[path.clone(), road]).expect("the path is followed along its course");
    assert!((found.width_m - 5.0).abs() < 0.1, "{}", found.width_m);
    for p in &path.geom {
        let off = off_line(&found.line, *p);
        assert!(off < 1.0, "path vertex {off} m off the deck line");
    }
}

#[test]
fn a_carriageway_alongside_for_a_stretch_does_not_widen_a_deck_hidden_from_the_straight_axis() {
    let path = beside(1, "footway", (RISE_M, 0.0), (0.0, SPAN_M));
    let road = beside(2, "motorway", (RISE_M, -11.0), (200.0, 330.0));
    let found = fitted(&[path.clone(), road]).expect("alignment");
    assert!((found.width_m - 5.0).abs() < 0.1, "{}", found.width_m);
    for p in &path.geom {
        let off = off_line(&found.line, *p);
        assert!(off < 1.0, "path vertex {off} m off the deck line");
    }
}

#[test]
fn a_course_held_over_a_short_stretch_keeps_the_straight_axis() {
    let ways = [
        beside(1, "primary", (RISE_M, 0.0), (0.0, 130.0)),
        beside(2, "primary", (RISE_M, 0.0), (300.0, 400.0)),
        beside(3, "primary", (RISE_M, 0.0), (570.0, SPAN_M)),
    ];
    assert_eq!(fitted(&ways), None);
}

#[test]
fn ways_curving_apart_share_no_course_and_keep_the_straight_axis() {
    let north = along_swing(1, "service", 0.0, (0.0, SPAN_M));
    let south: Vec<(f64, f64)> = (0..=35)
        .map(|i| SPAN_M * f64::from(i) / 35.0)
        .map(|e| (e, -swing(e)))
        .collect();
    let south = way(2, &[("highway", "service"), ("bridge", "yes")], &south);
    // A short stub along one of them keeps the pair from being symmetric about the axis.
    let stub = along_swing(3, "service", 0.0, (0.0, 150.0));
    assert_eq!(laid(&[north, south, stub]), Lay::Straight);
}
