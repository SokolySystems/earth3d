use earth3d_core::{LaneLayout, LaneSource, LonLat, RoadClass, RoadSegment};

use super::*;
use crate::osm_lanes::{parse_lane_tags_json, resolve_lanes};

const LAT0: f64 = 51.91;
const LON0: f64 = 4.48;

fn at(east_m: f64, north_m: f64) -> LonLat {
    LonLat {
        lon: LON0 + east_m / (111_320.0 * LAT0.to_radians().cos()),
        lat: LAT0 + north_m / 110_574.0,
    }
}

/// Ways 1..=9 of "Hoofdstraat" (1, 5 tagged two lanes; 9 tagged four), a one-way stretch
/// (6) and a cross street (7), as Overpass returns them.
fn tags() -> LaneTagIndex {
    parse_lane_tags_json(
        br#"{"elements":[
          {"type":"way","id":1,"tags":{"highway":"residential","name":"Hoofdstraat","lanes":"2"}},
          {"type":"way","id":2,"tags":{"highway":"residential","name":"Hoofdstraat"}},
          {"type":"way","id":3,"tags":{"highway":"residential","name":"Hoofdstraat"}},
          {"type":"way","id":4,"tags":{"highway":"residential","name":"Hoofdstraat"}},
          {"type":"way","id":5,"tags":{"highway":"residential","name":"Hoofdstraat","lanes":"2"}},
          {"type":"way","id":6,"tags":{"highway":"residential","name":"Hoofdstraat","oneway":"yes"}},
          {"type":"way","id":7,"tags":{"highway":"residential","name":"Dwarsstraat"}},
          {"type":"way","id":8,"tags":{"highway":"residential"}},
          {"type":"way","id":9,"tags":{"highway":"residential","name":"Hoofdstraat","lanes":"4"}}]}"#,
        "t",
    )
    .expect("tags")
}

/// A local street piece of `way` from `a` to `b`, resolved from the way's own tags.
fn piece(index: &LaneTagIndex, way: i64, a: LonLat, b: LonLat) -> RoadSegment {
    let resolved = resolve_lanes(index.get(way), RoadClass::Local, false, None, 7.2);
    RoadSegment {
        id: format!("w{way}"),
        class: RoadClass::Local,
        width_m: resolved.width_m,
        v_start_m: 0.0,
        is_bridge: false,
        is_oneway: resolved.is_oneway,
        lanes: resolved.lanes,
        level: 0,
        osm_way_id: Some(way),
        on_structure: false,
        half_width_m: Vec::new(),
        shared_edges: Vec::new(),
        points: vec![a, b],
        elev_m: Vec::new(),
    }
}

fn source_of(roads: &[RoadSegment], way: i64) -> (LaneSource, u8) {
    let road = roads
        .iter()
        .find(|r| r.osm_way_id == Some(way))
        .expect("way");
    (road.lanes.source, road.lanes.total)
}

#[test]
fn an_untagged_block_between_tagged_blocks_takes_their_lanes() {
    let index = tags();
    let mut roads = vec![
        piece(&index, 1, at(0.0, 0.0), at(100.0, 0.0)),
        piece(&index, 2, at(100.0, 0.0), at(200.0, 0.0)),
        piece(&index, 5, at(200.0, 0.0), at(300.0, 0.0)),
        // Cross street, one-way stretch and unnamed stub all touch the untagged block.
        piece(&index, 7, at(100.0, 0.0), at(100.0, 80.0)),
        piece(&index, 6, at(200.0, 0.0), at(200.0, -80.0)),
        piece(&index, 8, at(100.0, 0.0), at(100.0, -80.0)),
    ];
    let before: Vec<LaneLayout> = roads.iter().map(|r| r.lanes).collect();
    assert_eq!(inherit_lanes(&mut roads, &index), 1);
    assert_eq!(source_of(&roads, 2), (LaneSource::Continuity, 2));
    assert_eq!(
        roads[1].width_m, roads[0].width_m,
        "ribbon as wide as its donor"
    );
    for i in [0, 2, 3, 4, 5] {
        assert_eq!(
            roads[i].lanes, before[i],
            "piece {i} keeps its own evidence"
        );
    }
}

#[test]
fn where_the_two_sides_disagree_each_block_follows_the_nearer_one() {
    let index = tags();
    let mut roads = vec![
        piece(&index, 1, at(0.0, 0.0), at(100.0, 0.0)),
        piece(&index, 2, at(100.0, 0.0), at(180.0, 0.0)),
        piece(&index, 3, at(180.0, 0.0), at(260.0, 0.0)),
        piece(&index, 9, at(260.0, 0.0), at(360.0, 0.0)),
    ];
    inherit_lanes(&mut roads, &index);
    assert_eq!(source_of(&roads, 2), (LaneSource::Continuity, 2));
    assert_eq!(source_of(&roads, 3), (LaneSource::Continuity, 4));
}

#[test]
fn evidence_is_not_carried_past_the_reach() {
    let index = tags();
    let mut roads = vec![
        piece(&index, 1, at(0.0, 0.0), at(100.0, 0.0)),
        piece(&index, 2, at(100.0, 0.0), at(300.0, 0.0)),
        piece(&index, 3, at(300.0, 0.0), at(500.0, 0.0)),
        piece(&index, 4, at(500.0, 0.0), at(700.0, 0.0)),
    ];
    inherit_lanes(&mut roads, &index);
    assert_eq!(source_of(&roads, 2).0, LaneSource::Continuity);
    assert_eq!(source_of(&roads, 3).0, LaneSource::Continuity);
    assert_eq!(
        source_of(&roads, 4).0,
        LaneSource::ClassDefault,
        "starts 400 m from the tagged block"
    );
}
