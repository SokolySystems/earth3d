use earth3d_core::{LaneSource, RoadClass};

use super::*;

/// Tags-only Overpass output, as the lane query returns it.
const TAGS_ONLY: &[u8] = br#"{"elements":[
  {"type":"way","id":706015228,"tags":{"highway":"motorway","lanes":"1","oneway":"yes","tunnel":"yes","layer":"-2"}},
  {"type":"way","id":8028082,"tags":{"highway":"motorway","lanes":"4","layer":"2","bridge":"yes"}},
  {"type":"way","id":5,"tags":{"highway":"secondary","lanes":"5","lanes:forward":"3","lanes:backward":"2","parking:both":"lane","cycleway:right":"lane"}},
  {"type":"way","id":6,"tags":{"highway":"residential","oneway":"yes","lanes":"1","parking:lane:both":"parallel"}},
  {"type":"way","id":7,"tags":{"highway":"tertiary","width":"7.5","lanes":"2"}},
  {"type":"way","id":8,"tags":{"highway":"residential"}},
  {"type":"way","id":9,"tags":{"building":"yes","lanes":"3"}},
  {"type":"node","id":10,"lat":1.0,"lon":2.0}]}"#;

fn index() -> LaneTagIndex {
    parse_lane_tags_json(TAGS_ONLY, "t").expect("parse")
}

#[test]
fn tags_only_elements_are_indexed_by_way_id() {
    let idx = index();
    assert_eq!(idx.len(), 6, "non-highway ways and nodes are skipped");
    let tunnel = idx.get(706_015_228).expect("tunnel way");
    assert_eq!(
        (tunnel.lanes, tunnel.oneway, tunnel.layer),
        (Some(1), Some(true), -2)
    );
    let deck = idx.get(8_028_082).expect("deck way");
    assert_eq!(
        (deck.lanes, deck.oneway, deck.layer),
        (Some(4), Some(true), 2),
        "a motorway is one-way without saying so"
    );
    assert!(idx.get(9).is_none());
}

#[test]
fn remark_response_is_an_error() {
    let body = br#"{"elements":[],"remark":"runtime error: Query timed out"}"#;
    assert!(parse_lane_tags_json(body, "t").is_err());
}

#[test]
fn tagged_lanes_fix_count_direction_split_and_width() {
    let idx = index();
    let avenue = resolve_lanes(idx.get(5), RoadClass::Arterial, false, None, 13.6);
    assert!(avenue.lanes.is_tagged() && !avenue.is_oneway);
    assert_eq!((avenue.lanes.total, avenue.lanes.backward), (5, 2));
    assert!((avenue.lanes.travel_width_m - 16.0).abs() < 1e-4);
    assert!(
        (avenue.width_m - (16.0 + 2.0 * 2.2 + 1.6)).abs() < 1e-4,
        "lanes plus two parking lanes and a cycle lane: {}",
        avenue.width_m
    );

    let street = resolve_lanes(idx.get(6), RoadClass::Local, false, None, 7.2);
    assert!(street.is_oneway, "the way's own tag decides direction");
    assert_eq!((street.lanes.total, street.lanes.backward), (1, 0));
    assert!((street.width_m - (3.2 + 4.4)).abs() < 1e-4);

    let mapped = resolve_lanes(idx.get(7), RoadClass::Local, false, None, 8.0);
    assert!(
        (mapped.width_m - 7.5).abs() < 1e-4,
        "a mapped width beats lanes"
    );
    assert_eq!((mapped.lanes.total, mapped.lanes.backward), (2, 1));
    assert!((mapped.lanes.travel_width_m - 6.4).abs() < 1e-4);

    let segment_width = resolve_lanes(idx.get(7), RoadClass::Local, false, Some(9.0), 8.0);
    assert!((segment_width.width_m - 9.0).abs() < 1e-4);
}

#[test]
fn untagged_and_unknown_ways_fall_back_to_the_class_default() {
    let idx = index();
    for way in [idx.get(8), idx.get(424_242)] {
        let r = resolve_lanes(way, RoadClass::Local, true, None, 7.2);
        assert!(!r.lanes.is_tagged());
        assert!(r.is_oneway, "the segment's own one-way flag stands");
        assert!((r.width_m - 7.2).abs() < 1e-4);
        assert_eq!((r.lanes.total, r.lanes.backward), (2, 0));
    }
    let two_way = resolve_lanes(None, RoadClass::Arterial, false, None, 13.6);
    assert_eq!((two_way.lanes.total, two_way.lanes.backward), (4, 2));
    let rail = resolve_lanes(None, RoadClass::Rail, false, None, 3.2);
    assert_eq!(rail.lanes.total, 0);
}

#[test]
fn odd_values_do_not_poison_the_count() {
    let lanes = |v: &'static str| WayLanes::from_tags(|k| (k == "lanes").then_some(v)).lanes;
    assert_eq!(lanes("2;3"), Some(2));
    assert_eq!(lanes("1.5"), Some(1));
    assert_eq!(lanes("0"), None);
    assert_eq!(lanes("many"), None);
    let width = |v: &'static str| WayLanes::from_tags(|k| (k == "width").then_some(v)).width_m;
    assert_eq!(width("7 m"), Some(7.0));
    let feet = |v: &'static str| width(v).map(|w| (w * 100.0).round() as i32);
    assert_eq!(feet("24'"), Some(732));
    assert_eq!(feet("25'4\""), Some(772));
    assert_eq!(width("24 ft"), None);
    let est = WayLanes::from_tags(|k| (k == "est_width").then_some("6")).width_m;
    assert_eq!(est, Some(6.0));
}

#[test]
fn query_names_vehicle_classes_and_asks_for_tags_only() {
    let bbox = GeoBbox {
        min_lon: 1.0,
        min_lat: 2.0,
        max_lon: 3.0,
        max_lat: 4.0,
    };
    let q = lane_tags_query(bbox, 120);
    for needle in ["residential", "_link", "out tags;", "2.00000,1.00000"] {
        assert!(q.contains(needle), "{needle}");
    }
    assert!(!q.contains("geom"));
}

#[test]
fn a_mapped_width_decides_the_lanes_before_the_class_default_does() {
    // Ten metres kerb to kerb with parking on both sides leaves room for two lanes, not three.
    let way = WayLanes::from_tags(|k| match k {
        "width" => Some("10"),
        "parking:both" => Some("lane"),
        _ => None,
    });
    let r = resolve_lanes(Some(&way), RoadClass::Local, false, None, 7.2);
    assert_eq!(r.width_m, 10.0);
    assert_eq!((r.lanes.total, r.lanes.backward), (2, 1));
    assert_eq!(r.lanes.source, LaneSource::Width);
    assert!((r.lanes.travel_width_m - 5.6).abs() < 1e-4);
    // A service way has no marked lanes whatever its width.
    let s = resolve_lanes(Some(&way), RoadClass::Service, false, None, 4.0);
    assert_eq!(
        (s.lanes.total, s.lanes.source),
        (0, LaneSource::ClassDefault)
    );
}

#[test]
fn a_way_tagged_without_lane_markings_is_painted_bare() {
    let way = WayLanes::from_tags(|k| match k {
        "lanes" => Some("2"),
        "lane_markings" => Some("no"),
        _ => None,
    });
    let r = resolve_lanes(Some(&way), RoadClass::Local, false, None, 7.2);
    assert_eq!(r.width_m, 6.4, "the tagged lanes still size the ribbon");
    assert_eq!((r.lanes.total, r.lanes.backward), (0, 0));
    assert!(r.lanes.is_tagged());
}

#[test]
fn forward_lanes_alone_count_only_on_a_one_way() {
    let tags = |oneway: Option<&'static str>| {
        WayLanes::from_tags(move |k| match k {
            "lanes:forward" => Some("2"),
            "oneway" => oneway,
            _ => None,
        })
    };
    assert_eq!(tags(Some("yes")).tagged_total(), Some(2));
    assert_eq!(tags(None).tagged_total(), None);
}
