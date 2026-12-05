use std::collections::BTreeMap;

use earth3d_core::{BridgeStyle, GeoBbox};

use super::*;
use crate::bridges::bridges_from_osm;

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

fn fitted(ways: &[OsmWay]) -> Option<Alignment> {
    let xy: Vec<(f64, f64)> = ways
        .iter()
        .flat_map(|w| w.geom.iter().map(|p| frame().to_xy(*p)))
        .collect();
    let axis = Axis::fit(&xy).expect("axis");
    let refs: Vec<&OsmWay> = ways.iter().collect();
    alignment(&refs, &axis, &frame())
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

#[test]
fn a_cross_section_far_wider_than_the_straight_one_keeps_the_straight_axis() {
    // Only the short way at the crown holds its offset from the straight axis; straightening
    // the course adds the full-length ways either side of it.
    let ways = [
        along_swing(1, "service", 9.0, (0.0, SPAN_M)),
        along_swing(2, "service", 0.0, (0.0, SPAN_M)),
        along_swing(3, "service", -9.0, (0.0, SPAN_M)),
        along_swing(4, "service", 0.0, (300.0, 400.0)),
    ];
    assert_eq!(fitted(&ways), None);
    let outer = fitted(&ways[..3]).expect("no straight cross-section to compare with");
    assert!((outer.width_m - 23.0).abs() < 1.5, "{}", outer.width_m);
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
    assert_eq!(fitted(&[north, south, stub]), None);
}
