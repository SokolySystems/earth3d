use super::*;

#[test]
fn remark_response_is_an_error_not_an_empty_result() {
    let body = br#"{"elements":[],"remark":"runtime error: Query timed out"}"#;
    assert!(parse_overpass_json(body, "t").is_err());
}

#[test]
fn ways_without_geometry_are_skipped_and_tags_kept() {
    let body = br#"{"elements":[
      {"type":"way","id":7,"nodes":[1,2],"geometry":[{"lat":1.0,"lon":2.0},{"lat":1.1,"lon":2.1}],"tags":{"bridge":"yes"}},
      {"type":"way","id":8,"nodes":[1,2],"tags":{"bridge":"yes"}},
      {"type":"node","id":9,"lat":1.0,"lon":2.0,"tags":{}}]}"#;
    let ways = parse_overpass_json(body, "t").unwrap_or_default();
    assert_eq!(ways.len(), 1);
    assert_eq!(ways.first().and_then(|w| w.tag("bridge")), Some("yes"));
}

#[test]
fn query_contains_every_feature_class_and_is_url_safe() {
    let bbox = GeoBbox {
        min_lon: 1.0,
        min_lat: 2.0,
        max_lon: 3.0,
        max_lat: 4.0,
    };
    let q = overpass_query(bbox, 120);
    for needle in ["man_made", "bridge:support", "tunnel", "2.00000,1.00000"] {
        assert!(q.contains(needle), "{needle}");
    }
    assert!(
        percent_encode(&q)
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.~%".contains(&b))
    );
}
