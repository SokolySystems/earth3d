use super::*;

fn way(v: f64, width: f64, len: f64) -> Carried {
    Carried { v, width, len }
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
