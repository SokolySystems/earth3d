use super::*;

#[test]
fn unnamed_bbox_builds_get_a_deterministic_valid_slug() {
    let (id, _) = resolve_region(None, Some("-74.022,40.698,-73.988,40.73"), None).expect("bbox");
    assert_eq!(id, "bbox-w74p0220-n40p6980-w73p9880-n40p7300");
    assert!(is_valid_slug(&id));
    let (again, _) =
        resolve_region(None, Some("-74.022,40.698,-73.988,40.73"), None).expect("bbox");
    assert_eq!(id, again);
    let (other, _) = resolve_region(None, Some("4.465,51.903,4.5,51.925"), None).expect("bbox");
    assert_eq!(other, "bbox-e4p4650-n51p9030-e4p5000-n51p9250");
    let (named, _) =
        resolve_region(None, Some("4.465,51.903,4.5,51.925"), Some("rotterdam")).expect("slug");
    assert_eq!(named, "rotterdam");
}
