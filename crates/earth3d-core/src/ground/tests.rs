use super::*;

#[test]
fn rows_follow_xyz_order_and_budget_matches_coverage() {
    let bounds = GeoBbox::new(-74.01, 40.74, -73.965, 40.77).unwrap();
    for (z, count) in [(8, 1), (12, 2), (13, 4), (14, 9), (15, 20)] {
        let w = Window::new(bounds, z).unwrap();
        assert_eq!(w.count(), count);
        assert_eq!(w.tiles().count() as u64, count);
        assert!(w.tiles().map(|(_, x, y)| (y, x)).is_sorted());
    }
}

#[test]
fn impossible_windows_cannot_turn_into_unbounded_work() {
    let bounds = GeoBbox::new(-180.0, -85.0, 180.0, 85.0).unwrap();
    assert!(Window::new(bounds, 23).is_none());
    assert!(
        Window::new(
            GeoBbox {
                min_lon: 181.0,
                ..bounds
            },
            12
        )
        .is_none()
    );
    assert!(
        Window::new(
            GeoBbox {
                max_lat: 89.0,
                ..bounds
            },
            12
        )
        .is_none()
    );
    assert!(
        Window::new(
            GeoBbox {
                max_lat: f64::NAN,
                ..bounds
            },
            12
        )
        .is_none()
    );
}

#[test]
fn focus_windows_do_not_wrap_or_leave_the_signed_extent() {
    let b = GeoBbox::new(-180., -85., 180., 85.).unwrap();
    let world = Window::new(b, 7).unwrap();
    let corner = world.around(0, 0, 1).unwrap();
    assert_eq!(corner.count(), 4);
    assert_eq!(corner.around(1, 1, u32::MAX), Some(corner));
    assert!(corner.around(127, 127, 1).is_none());
}
