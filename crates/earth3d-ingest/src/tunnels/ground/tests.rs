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
