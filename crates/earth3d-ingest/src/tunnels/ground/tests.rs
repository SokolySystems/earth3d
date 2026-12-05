use super::*;

#[test]
fn a_raised_cell_under_the_mouth_does_not_lift_the_grade() {
    let at = LonLat {
        lon: -74.0,
        lat: 40.7,
    };
    let frame = LocalFrame::new(at);
    let sample = |c: LonLat| {
        let (x, y) = frame.to_xy(c);
        Some(if x.hypot(y) < 25.0 { 18.0 } else { 3.0 })
    };
    let h = robust_ground_m(&sample, at).expect("grade");
    assert!((h - 3.0).abs() < 0.01, "{h}");
}

#[test]
fn no_samples_means_no_grade() {
    let at = LonLat {
        lon: 4.0,
        lat: 52.0,
    };
    assert_eq!(robust_ground_m(&|_| None, at), None);
}

fn slope_toward_heading(heading_deg: f32, per_m: f64) -> (LonLat, impl Fn(LonLat) -> Option<f32>) {
    let at = LonLat {
        lon: -73.969,
        lat: 40.779,
    };
    let frame = LocalFrame::new(at);
    let (s, c) = f64::from(heading_deg).to_radians().sin_cos();
    let sample = move |p: LonLat| {
        let (x, y) = frame.to_xy(p);
        Some((5.0 + per_m * (x * s + y * c)) as f32)
    };
    (at, sample)
}

/// The street end of a straight approach `len_m` long.
fn outer_end(at: LonLat, heading_deg: f64, len_m: f64) -> LonLat {
    let (s, c) = heading_deg.to_radians().sin_cos();
    LocalFrame::new(at).to_lonlat(-s * len_m, -c * len_m)
}

#[test]
fn ground_rising_into_the_hill_is_a_cutting_as_deep_as_the_rise() {
    let (at, sample) = slope_toward_heading(40.0, 0.1);
    let rise = cutting_rise_m(&sample, at, 40.0, 12.0, outer_end(at, 40.0, 50.0));
    assert!((rise - 5.8).abs() < 0.2, "{rise}");
}

#[test]
fn flat_or_falling_ground_is_not_a_cutting() {
    let (at, flat) = slope_toward_heading(40.0, 0.0);
    assert_eq!(
        cutting_rise_m(&flat, at, 40.0, 12.0, outer_end(at, 40.0, 50.0)),
        0.0
    );
    let (at, falling) = slope_toward_heading(40.0, -0.1);
    assert_eq!(
        cutting_rise_m(&falling, at, 40.0, 12.0, outer_end(at, 40.0, 50.0)),
        0.0
    );
    assert_eq!(
        cutting_rise_m(&|_| None, at, 40.0, 12.0, outer_end(at, 40.0, 50.0)),
        0.0
    );
}
