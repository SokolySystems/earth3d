use super::*;
use alloc::vec;

fn ll(lon: f64, lat: f64) -> LonLat {
    LonLat { lon, lat }
}

#[test]
fn overture_classes_map_to_contract_ids() {
    let cases = [
        ("road", Some("motorway"), 0),
        ("road", Some("trunk"), 0),
        ("road", Some("primary"), 1),
        ("road", Some("secondary"), 1),
        ("road", Some("tertiary"), 2),
        ("road", Some("residential"), 2),
        ("road", Some("unclassified"), 2),
        ("road", Some("service"), 3),
        ("road", Some("track"), 3),
        ("road", None, 3),
        ("road", Some("footway"), 4),
        ("road", Some("cycleway"), 4),
        ("road", Some("path"), 4),
        ("road", Some("pedestrian"), 4),
        ("rail", Some("standard_gauge"), 5),
        ("rail", Some("light_rail"), 5),
    ];
    for (subtype, class, id) in cases {
        let mapped = RoadClass::from_overture(subtype, class).map(RoadClass::class_id);
        assert_eq!(mapped, Some(id), "{subtype}/{class:?}");
    }
    assert_eq!(RoadClass::from_overture("rail", Some("subway")), None);
    assert_eq!(RoadClass::from_overture("water", None), None);
}

#[test]
fn default_widths_rank_by_class() {
    let motorway = default_road_width_m("road", Some("motorway"), None);
    let residential = default_road_width_m("road", Some("residential"), None);
    let footway = default_road_width_m("road", Some("footway"), None);
    assert!(motorway > residential && residential > footway);
    assert!((default_road_width_m("road", Some("primary"), Some("link")) - 6.0).abs() < 1e-6);
    assert!((default_road_width_m("rail", Some("standard_gauge"), None) - 3.2).abs() < 1e-6);
}

#[test]
fn slice_polyline_extracts_fraction_range() {
    let line = vec![ll(0.0, 0.0), ll(0.001, 0.0), ll(0.002, 0.0)];
    let total = polyline_length_m(&line);
    assert!((total - 222.64).abs() < 0.1, "{total}");
    let mid = slice_polyline(&line, 0.25, 0.75);
    assert_eq!(mid.len(), 3);
    assert!((polyline_length_m(&mid) - total * 0.5).abs() < 0.01);
    assert!((mid[0].lon - 0.0005).abs() < 1e-9);
    assert!((mid[2].lon - 0.0015).abs() < 1e-9);
    assert!(slice_polyline(&line, 0.6, 0.4).is_empty());
}

#[test]
fn densify_limits_edge_length_and_drops_duplicates() {
    let line = vec![ll(0.0, 0.0), ll(0.0, 0.0), ll(0.001, 0.0)];
    let dense = densify_polyline(&line, 10.0);
    assert_eq!(dense.len(), 13);
    for w in dense.windows(2) {
        assert!(polyline_length_m(w) <= 10.0 + 1e-6);
    }
}

#[test]
fn base_tones_are_linear_dark_asphalt() {
    // Linear targets the viewer shades with: asphalt ~0.05-0.09, paths ~0.25, ballast ~0.12.
    let lum = |c: RoadClass| f32::from(c.base_rgb()[1]) / 255.0;
    assert!((lum(RoadClass::Motorway) - 0.055).abs() < 0.01);
    assert!((lum(RoadClass::Local) - 0.08).abs() < 0.01);
    assert!((lum(RoadClass::Pedestrian) - 0.25).abs() < 0.01);
    assert!((lum(RoadClass::Rail) - 0.12).abs() < 0.01);
    assert!(lum(RoadClass::Motorway) < lum(RoadClass::Arterial));
    assert!(lum(RoadClass::Arterial) < lum(RoadClass::Local));
}
