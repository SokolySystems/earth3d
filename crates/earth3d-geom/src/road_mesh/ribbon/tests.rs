//! Guard: the lane count and direction a ribbon is rendered with are the source way's tags.

use earth3d_core::{LonLat, RoadClass, RoadPaint, RoadSegment};
use earth3d_ingest::osm_lanes::{parse_lane_tags_json, resolve_lanes};

use super::*;

/// Ways around the Queens–Midtown Tunnel portal, a Midtown avenue and cross street, and the
/// George Washington Bridge decks, with the tags `OpenStreetMap` carries for them.
const NEW_YORK: &[u8] = br#"{"elements":[
  {"type":"way","id":706015228,"tags":{"highway":"motorway","lanes":"1","oneway":"yes","tunnel":"yes","layer":"-2"}},
  {"type":"way","id":813727586,"tags":{"highway":"motorway","lanes":"1","oneway":"yes","tunnel":"yes","layer":"-2"}},
  {"type":"way","id":5672965,"tags":{"highway":"secondary","lanes":"3","name":"5th Avenue","oneway":"yes"}},
  {"type":"way","id":5672464,"tags":{"highway":"residential","lanes":"1","cycleway:left":"lane","name":"West 43rd Street","oneway":"yes"}},
  {"type":"way","id":8028082,"tags":{"highway":"motorway","lanes":"4","layer":"2","bridge":"yes","oneway":"yes"}},
  {"type":"way","id":46590477,"tags":{"highway":"motorway","lanes":"3","layer":"1","bridge":"yes","oneway":"yes"}}]}"#;

/// Maastunnel tubes and Coolsingel carriageways in Rotterdam.
const ROTTERDAM: &[u8] = br#"{"elements":[
  {"type":"way","id":7514714,"tags":{"highway":"trunk","lanes":"2","layer":"-1","name":"Maastunnel","oneway":"yes","tunnel":"yes"}},
  {"type":"way","id":7523402,"tags":{"highway":"tertiary","lanes":"2","name":"Coolsingel"}},
  {"type":"way","id":130303139,"tags":{"highway":"tertiary","lanes":"3","lanes:forward":"1","name":"Coolsingel"}},
  {"type":"way","id":666374660,"tags":{"highway":"tertiary","lanes":"3","name":"Coolsingel","oneway":"yes","turn:lanes":"left|through|right"}}]}"#;

fn line() -> Vec<LonLat> {
    (0..4)
        .map(|i| LonLat {
            lon: 4.48 + f64::from(i) * 2e-4,
            lat: 51.92,
        })
        .collect()
}

/// Paint decoded from every vertex of the ribbon meshed for way `id` of `fixture`, with the
/// rendered half-widths of the ribbon and of its marked lanes.
fn rendered(fixture: &[u8], id: i64, class: RoadClass) -> (RoadPaint, f32, f32) {
    let tags = parse_lane_tags_json(fixture, "fixture").expect("fixture");
    // Where the way states its direction the segment claims the opposite, so only the tag can
    // make the assertions below hold; a way without the tag is two-way like its segment.
    let segment_oneway = tags.get(id).and_then(|w| w.oneway).is_some_and(|o| !o);
    let resolved = resolve_lanes(tags.get(id), class, segment_oneway, None, 99.0);
    let road = RoadSegment {
        id: id.to_string(),
        class,
        width_m: resolved.width_m,
        v_start_m: 0.0,
        is_bridge: false,
        is_oneway: resolved.is_oneway,
        lanes: resolved.lanes,
        level: 0,
        osm_way_id: Some(id),
        on_structure: false,
        half_width_m: Vec::new(),
        shared_edges: Vec::new(),
        points: line(),
        elev_m: Vec::new(),
    };
    let mut mesh = RoadMesh::default();
    append_road_ribbon(&road, (4.48, 51.92, 0.0), &mut mesh).expect("ribbon");
    let paints: Vec<RoadPaint> = mesh
        .uv1
        .iter()
        .zip(&mesh.uv2)
        .map(|(a, b)| RoadPaint::decode(a[1], b[0]))
        .collect();
    assert!(
        paints.windows(2).all(|w| w[0] == w[1]),
        "one paint per ribbon"
    );
    (paints[0], mesh.uv1[0][0], mesh.uv2[0][1])
}

#[test]
fn new_york_ribbons_render_their_tagged_lanes_and_direction() {
    // (way, class, lanes, one-way, lanes against the centreline)
    let cases = [
        (706_015_228, RoadClass::Motorway, 1, true, 0),
        (813_727_586, RoadClass::Motorway, 1, true, 0),
        (5_672_965, RoadClass::Arterial, 3, true, 0),
        (5_672_464, RoadClass::Local, 1, true, 0),
        (8_028_082, RoadClass::Motorway, 4, true, 0),
        (46_590_477, RoadClass::Motorway, 3, true, 0),
    ];
    for (id, class, lanes, oneway, backward) in cases {
        let (paint, _, _) = rendered(NEW_YORK, id, class);
        assert_eq!(
            (paint.lanes, paint.oneway, paint.backward),
            (lanes, oneway, backward),
            "way {id}"
        );
        assert_eq!(paint.class_id, class.class_id());
    }
    let (_, half, lanes_half) = rendered(NEW_YORK, 5_672_965, RoadClass::Arterial);
    assert!((half - 4.8).abs() < 1e-4, "three 3.2 m lanes, got {half}");
    assert!((lanes_half - half).abs() < 1e-4);
    let (_, half, lanes_half) = rendered(NEW_YORK, 5_672_464, RoadClass::Local);
    assert!(
        (half - 2.4).abs() < 1e-4 && (lanes_half - 1.6).abs() < 1e-4,
        "one lane beside a cycle lane: {half} / {lanes_half}"
    );
}

#[test]
fn rotterdam_ribbons_render_their_tagged_lanes_and_direction() {
    let cases = [
        (7_514_714, RoadClass::Motorway, 2, true, 0),
        // Two-way, two lanes: one each way, split by the centre line.
        (7_523_402, RoadClass::Local, 2, false, 1),
        // Two-way, three lanes of which one runs forward: the centre line sits off-centre.
        (130_303_139, RoadClass::Local, 3, false, 2),
        (666_374_660, RoadClass::Local, 3, true, 0),
    ];
    for (id, class, lanes, oneway, backward) in cases {
        let (paint, _, _) = rendered(ROTTERDAM, id, class);
        assert_eq!(
            (paint.lanes, paint.oneway, paint.backward),
            (lanes, oneway, backward),
            "way {id}"
        );
    }
}

#[test]
fn an_untagged_way_falls_back_to_the_class_default_and_says_so() {
    let tags = parse_lane_tags_json(ROTTERDAM, "fixture").expect("fixture");
    let resolved = resolve_lanes(tags.get(1), RoadClass::Local, false, None, 7.2);
    assert!(!resolved.lanes.is_tagged());
    assert_eq!((resolved.lanes.total, resolved.lanes.backward), (2, 1));
    assert!((resolved.width_m - 7.2).abs() < 1e-4);
}
