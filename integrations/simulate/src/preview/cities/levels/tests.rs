use super::*;

#[test]
fn a_run_may_span_zoom_levels_without_scanning_each_tile() {
    let mut sizes = Sizes::default();
    record(&mut sizes, 4, 3, 700).unwrap();
    record(&mut sizes, 5, 1, 300).unwrap();
    assert_eq!(&sizes[..4], &[0, 700, 700, 0]);
    assert!(record(&mut sizes, 2, 0, 1).is_err());
    assert!(record(&mut sizes, u64::MAX, 2, 1).is_err());
}

#[test]
fn dense_footprints_split_before_giving_up_or_losing_low_buildings() {
    let mut sizes = [u64::MAX; 23];
    sizes[12..16].copy_from_slice(&[32_000, 570_000, 295_000, 175_000]);
    assert_eq!(choose(&sizes, 13, 2 << 20), Some(13));
    assert_eq!(choose(&sizes, 13, 512 << 10), Some(14));
    assert_eq!(choose(&sizes, 13, 175_000), Some(15));
    assert_eq!(choose(&sizes, 13, 174_999), None);
    assert_eq!(choose(&sizes, 18, 175_000), Some(15));
    sizes[14] = u64::MAX;
    assert_eq!(choose(&sizes, 13, 512 << 10), Some(15));
}
