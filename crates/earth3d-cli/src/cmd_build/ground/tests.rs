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

#[test]
fn separate_imagery_ceiling_supports_approaches_without_an_unbounded_dem() {
    let bounds = GeoBbox::new(-71.077, 42.323, -70.968, 42.406).unwrap();
    let levels = pyramid(bounds, 11..=13, 11..=15).unwrap().0;
    assert_eq!(
        levels[0].0.iter().copied().map(Window::count).sum::<u64>(),
        22
    );
    assert_eq!(
        levels[1].0.iter().copied().map(Window::count).sum::<u64>(),
        179
    );
    assert!(pyramid(bounds, 11..=14, 11..=15).is_err());
    assert!(pyramid(bounds, 11..=13, 11..=16).is_err());
    assert!(pyramid(bounds, 11..=13, RangeInclusive::new(12, 11)).is_err());
}
