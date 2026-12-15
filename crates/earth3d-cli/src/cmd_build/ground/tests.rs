use super::*;

#[test]
fn preflight_limits_both_pyramids_before_ingestion() {
    let city = GeoBbox::new(-74.01, 40.74, -73.965, 40.77).unwrap();
    let counts = plan(city, true)
        .unwrap()
        .0
        .into_iter()
        .map(|(windows, _)| windows.into_iter().map(Window::count).sum::<u64>())
        .collect::<Vec<_>>();
    assert_eq!(counts, vec![11, 40]);
    let ocean = GeoBbox::new(3.0, 44.0, 3.01, 44.01).unwrap();
    assert!(plan(ocean, true).is_err());
    assert!(plan(ocean, false).unwrap().0.is_empty());
    let large = GeoBbox::new(-75.0, 39.0, -73.0, 41.0).unwrap();
    assert!(plan(large, true).is_err());
}
