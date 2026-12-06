//! Structures whose carriageways are link ramps.

use super::*;

fn ramp(id: i64, pts: &[(f64, f64)]) -> OsmWay {
    way(id, &[("highway", "motorway_link"), ("bridge", "yes")], pts)
}

#[test]
fn a_bending_ramp_structure_is_followed_along_its_ramp() {
    let ramp = along_swing(1, "motorway_link", 0.0, (0.0, SPAN_M));
    let found = fitted(core::slice::from_ref(&ramp)).expect("alignment");
    for p in &ramp.geom {
        let off = off_line(&found.line, *p);
        assert!(off < 1.0, "ramp vertex {off} m off the deck line");
    }
    assert!((found.width_m - 9.0).abs() < 0.5, "{}", found.width_m);
}

#[test]
fn ramps_side_by_side_share_a_deck_whatever_stub_of_another_road_lies_among_them() {
    let ways = [
        along_swing(1, "motorway_link", 5.0, (0.0, SPAN_M)),
        along_swing(2, "motorway_link", -5.0, (0.0, SPAN_M)),
        along_swing(3, "service", 12.0, (300.0, 360.0)),
    ];
    let found = fitted(&ways).expect("alignment");
    for p in ways.iter().take(2).flat_map(|w| &w.geom) {
        let off = off_line(&found.line, *p);
        assert!(off < 0.5 * f64::from(found.width_m), "ramp {off} m off");
    }
    assert!(found.width_m >= 19.0, "{}", found.width_m);
}

#[test]
fn ramps_peeling_off_a_mainline_deck_do_not_bend_or_widen_it() {
    // More ramps than carriageways: were they counted, the course would be theirs.
    let peel = |id: i64, side_m: f64| {
        let mut ramp = beside(id, "motorway_link", (30.0, side_m), (0.0, SPAN_M));
        ramp.tags.insert("name".to_string(), "Span".to_string());
        ramp
    };
    let ways = [
        straight(1, 6.0),
        straight(2, -6.0),
        peel(3, 14.0),
        peel(4, 22.0),
        peel(5, 30.0),
    ];
    assert_eq!(laid(&ways), Lay::Straight);
    assert!(matches!(laid(&ways[2..]), Lay::Along(_)));
    let with_ramps = bridges_from_osm(&ways, bbox(), None);
    let alone = bridges_from_osm(&ways[..2], bbox(), None);
    let ([with_ramps], [alone]) = (with_ramps.as_slice(), alone.as_slice()) else {
        panic!("{with_ramps:?} {alone:?}");
    };
    assert_eq!(with_ramps.carried_way_ids.len(), 5);
    assert_eq!(with_ramps.centerline.len(), 3);
    assert_eq!(with_ramps.deck_width_m, alone.deck_width_m);
}

#[test]
fn ramps_curving_apart_keep_a_straight_girder_marked_as_their_stand_in() {
    let ways = [
        beside(1, "motorway_link", (25.0, 0.0), (0.0, SPAN_M)),
        beside(2, "motorway_link", (-25.0, 0.0), (0.0, SPAN_M)),
        // A short stub along one of them keeps the pair from being symmetric about the axis.
        beside(3, "motorway_link", (25.0, 0.0), (0.0, 150.0)),
    ];
    assert_eq!(laid(&ways), Lay::Apart);
    let (specs, stand_ins) = ingest_osm(&ways, bbox(), None);
    let [girder] = specs.as_slice() else {
        panic!("{specs:?}");
    };
    assert_eq!(girder.centerline.len(), 3);
    assert_eq!(stand_ins, vec![girder.id.clone()]);
    let through: Vec<OsmWay> = ways
        .iter()
        .cloned()
        .map(|mut w| {
            w.tags.insert("highway".to_string(), "service".to_string());
            w
        })
        .collect();
    assert_eq!(laid(&through), Lay::Straight);
    // Carriageways curving apart are a girder each, along their own lines.
    let (specs, stand_ins) = ingest_osm(&through, bbox(), None);
    assert_eq!((specs.len(), stand_ins.len()), (2, 0));
    assert!(specs.iter().all(|s| s.centerline.len() > 3));
}

#[test]
fn a_main_span_ramp_the_course_does_not_carry_leaves_the_ramps_apart() {
    let first = beside(1, "motorway_link", (RISE_M, 0.0), (0.0, 500.0));
    // Takes the axis on past the first ramp and swings away from its course there.
    let onward: Vec<(f64, f64)> = (0..=20)
        .map(|i| 380.0 + 320.0 * f64::from(i) / 20.0)
        .map(|e| (e, swing(380.0) + 40.0 + 0.4 * (e - 380.0)))
        .collect();
    assert_eq!(laid(&[first.clone(), ramp(2, &onward)]), Lay::Apart);
    assert!(matches!(laid(&[first]), Lay::Along(_)));
}

#[test]
fn ramps_apart_keep_the_course_the_other_ways_share() {
    let ramps = [
        beside(1, "motorway_link", (25.0, 0.0), (0.0, SPAN_M)),
        beside(2, "motorway_link", (-25.0, 0.0), (0.0, SPAN_M)),
        beside(3, "motorway_link", (25.0, 0.0), (0.0, 150.0)),
    ];
    // A path is taken along, whatever its length: the structure stays its ramps'.
    let walk = along_swing(4, "footway", 0.0, (0.0, SPAN_M));
    assert_eq!(laid(&ramps), Lay::Apart);
    let mut all = ramps.to_vec();
    all.push(walk.clone());
    let found = fitted(&all).expect("alignment");
    for p in &walk.geom {
        let off = off_line(&found.line, *p);
        assert!(off < 1.0, "walk vertex {off} m off the deck line");
    }
    assert!(found.width_m < 10.0, "{}", found.width_m);
}

/// A ramp turning through `sweep_deg` on a circle of 80 m radius.
fn arc(sweep_deg: i32) -> OsmWay {
    let pts: Vec<(f64, f64)> = (0..=sweep_deg / 5)
        .map(|i| f64::from(180 + 5 * i).to_radians())
        .map(|a| (400.0 + 80.0 * a.cos(), 80.0 * a.sin()))
        .collect();
    ramp(1, &pts)
}

#[test]
fn a_ramp_doubling_back_along_the_axis_is_not_laid_on_one_line() {
    assert!(matches!(laid(&[arc(150)]), Lay::Along(_)));
    assert_eq!(laid(&[arc(240)]), Lay::Apart);
}

#[test]
fn a_short_ramp_stretching_the_axis_does_not_draw_the_deck_out_bare() {
    let first = beside(1, "motorway_link", (RISE_M, 0.0), (0.0, 500.0));
    let stray = ramp(2, &[(660.0, 40.0), (SPAN_M, 40.0)]);
    assert_eq!(laid(&[first, stray]), Lay::Apart);
}

#[test]
fn a_straight_ramp_keeps_the_straight_axis() {
    let ways = [ramp(1, &[(0.0, 0.0), (350.0, 0.0), (SPAN_M, 0.0)])];
    assert_eq!(laid(&ways), Lay::Straight);
    assert_eq!(bridges_from_osm(&ways, bbox(), None).len(), 1);
}
