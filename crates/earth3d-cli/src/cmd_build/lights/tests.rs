use super::*;

fn road() -> RoadSegment {
    RoadSegment {
        id: "curb".into(),
        class: RoadClass::Local,
        width_m: 10.0,
        v_start_m: 0.0,
        is_bridge: false,
        is_oneway: false,
        lanes: Default::default(),
        level: 0,
        osm_way_id: None,
        shared_edges: Vec::new(),
        on_structure: false,
        half_width_m: Vec::new(),
        points: vec![point(0.0), point(120.0)],
        elev_m: Vec::new(),
    }
}
fn point(m: f64) -> LonLat {
    LonLat {
        lon: m / east_m(0.0),
        lat: 0.0,
    }
}
fn positions(r: &RoadSegment) -> Vec<(i32, i32)> {
    let mut result = Vec::new();
    sample(r, |p| {
        result.push((
            (p.lon * east_m(0.0)).round() as i32,
            (p.lat * NORTH_M).round() as i32,
        ))
    });
    result
}
#[test]
fn curb_stationing_survives_cuts_and_repeated_nodes() {
    let mut r = road();
    assert_eq!(positions(&r), [(20, 5), (60, -5), (100, 5)]);
    r.v_start_m = 33.0;
    r.points = vec![point(33.0), point(60.0), point(60.0), point(120.0)];
    assert_eq!(positions(&r), [(60, -5), (100, 5)]);
}

#[test]
fn unlit_classes_decks_and_shared_lane_boundaries_are_skipped() {
    let mut r = road();
    r.shared_edges = vec![1, 1];
    assert_eq!(positions(&r), [(20, -5), (60, -5), (100, -5)]);
    r.shared_edges = vec![3, 3];
    assert!(positions(&r).is_empty());
    r.shared_edges.clear();
    r.is_bridge = true;
    assert!(positions(&r).is_empty());
    r.is_bridge = false;
    r.level = -1;
    assert!(positions(&r).is_empty());
    r.level = 0;
    for class in [
        RoadClass::Rail,
        RoadClass::Pedestrian,
        RoadClass::Service,
        RoadClass::Motorway,
    ] {
        r.class = class;
        assert!(positions(&r).is_empty());
    }
}

#[test]
fn lamps_stay_in_populated_blocks_and_outside_runways() {
    let bounds = GeoBbox::new(-0.01, -0.01, 0.01, 0.01).unwrap();
    let runway = ExclusionPolygon::from_runway_segment(
        "test",
        (point(50.0).lon, 0.0),
        (point(70.0).lon, 0.0),
        10.0,
    )
    .unwrap();
    let lamps = |building: f64, zones: &[ExclusionPolygon]| {
        infer(
            &[road(), road()],
            std::iter::once(point(building)),
            bounds,
            None,
            zones,
        )
    };
    assert!(lamps(800.0, &[]).is_empty());
    assert_eq!(lamps(50.0, &[]).len(), 3);
    let outside = lamps(50.0, std::slice::from_ref(&runway));
    assert_eq!(outside.len(), 2);
    assert!(
        outside
            .iter()
            .all(|(p, _)| !runway.bbox.contains_point(p.lon, p.lat))
    );
}
