use super::*;

fn way(v: f64, width: f64, len: f64) -> Carried {
    of_kind(Kind::Road, v, width, len)
}

fn of_kind(kind: Kind, v: f64, width: f64, len: f64) -> Carried {
    Carried {
        way_id: 0,
        v,
        width,
        len,
        run: len,
        kind,
    }
}

fn settled_width(carried: &[Carried], central: f64) -> f64 {
    let (lo, hi) = settled(carried, central);
    hi - lo
}

#[test]
fn a_siding_alongside_for_a_stretch_does_not_widen_a_rail_deck() {
    let tracks = |siding_m: f64| {
        [
            of_kind(Kind::Track, -2.0, 4.0, 600.0),
            of_kind(Kind::Track, 2.0, 4.0, 600.0),
            of_kind(Kind::Track, 7.0, 4.0, siding_m),
        ]
    };
    assert!((settled_width(&tracks(100.0), 600.0) - 8.0).abs() < 0.01);
    assert!((settled_width(&tracks(600.0), 600.0) - 13.0).abs() < 0.01);
}

#[test]
fn a_station_platform_does_not_widen_a_rail_deck() {
    let carried = [
        of_kind(Kind::Track, -2.0, 4.0, 600.0),
        of_kind(Kind::Track, 2.0, 4.0, 600.0),
        of_kind(Kind::Platform, 7.0, 5.0, 150.0),
    ];
    assert!((settled_width(&carried, 600.0) - 8.0).abs() < 0.01);
}

#[test]
fn a_sidewalk_widens_a_road_deck_and_a_road_passing_for_a_stretch_does_not_widen_a_path() {
    let road = [
        of_kind(Kind::Road, 0.0, 8.0, 600.0),
        of_kind(Kind::Path, 6.0, 3.0, 500.0),
    ];
    assert!((settled_width(&road, 600.0) - 11.5).abs() < 0.01);
    let path = [
        of_kind(Kind::Path, 0.0, 3.0, 600.0),
        of_kind(Kind::Road, 8.0, 11.5, 200.0),
    ];
    assert!((settled_width(&path, 600.0) - 3.0).abs() < 0.01);
}

#[test]
fn a_distant_neighbour_does_not_widen_the_span() {
    let span = dominant_span(vec![
        way(-8.0, 11.5, 600.0),
        way(8.0, 11.5, 600.0),
        way(50.0, 11.5, 300.0),
    ]);
    assert!((span.1 - span.0 - 27.5).abs() < 0.01, "{span:?}");
}

#[test]
fn stacked_levels_inside_the_roadway_add_no_width() {
    let span = dominant_span(vec![
        way(-8.0, 11.5, 600.0),
        way(8.0, 11.5, 600.0),
        way(0.0, 3.0, 600.0),
        way(1.0, 8.0, 600.0),
    ]);
    assert!((span.1 - span.0 - 27.5).abs() < 0.01, "{span:?}");
}

#[test]
fn adjacent_ways_with_small_gaps_stay_together() {
    let span = dominant_span(vec![
        way(-12.0, 8.0, 500.0),
        way(-2.0, 3.0, 500.0),
        way(8.0, 8.0, 500.0),
    ]);
    assert!((span.1 - span.0 - 28.0).abs() < 0.01, "{span:?}");
}
