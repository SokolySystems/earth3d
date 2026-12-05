use earth3d_core::{
    LaneLayout, LaneSource, LonLat, RoadClass, RoadPaint, RoadSegment, SharedEdges,
};

use crate::road_mesh::{RoadMesh, append_road_ribbon, resolve_road_overlaps};

const LAT0: f64 = 40.7457;
const LON0: f64 = -73.9730;
const LANE_M: f32 = 3.6;

fn at(east_m: f64, north_m: f64) -> LonLat {
    LonLat {
        lon: LON0 + east_m / (111_320.0 * LAT0.to_radians().cos()),
        lat: LAT0 + north_m / 110_574.0,
    }
}

/// A one-lane one-way lane way through `(east, north)` stations, lanes tagged.
fn lane_way(id: &str, stations: &[(f64, f64)]) -> RoadSegment {
    RoadSegment {
        id: id.to_string(),
        class: RoadClass::Motorway,
        width_m: LANE_M,
        v_start_m: 0.0,
        is_bridge: false,
        is_oneway: true,
        lanes: LaneLayout {
            total: 1,
            backward: 0,
            source: LaneSource::Tagged,
            travel_width_m: LANE_M,
        },
        level: 0,
        osm_way_id: None,
        on_structure: false,
        half_width_m: Vec::new(),
        shared_edges: Vec::new(),
        points: stations.iter().map(|(e, n)| at(*e, *n)).collect(),
        elev_m: Vec::new(),
    }
}

fn eastbound(id: &str, north_m: f64) -> RoadSegment {
    let stations: Vec<(f64, f64)> = (0..=6).map(|i| (f64::from(i) * 10.0, north_m)).collect();
    lane_way(id, &stations)
}

fn by_id<'a>(roads: &'a [RoadSegment], id: &str) -> &'a RoadSegment {
    roads.iter().find(|r| r.id == id).expect("road")
}

/// The ribbon as rendered: per triangle its shared edges, and the north offset (metres) of
/// every vertex with its `u` coordinate.
fn rendered(road: &RoadSegment) -> (Vec<SharedEdges>, Vec<(f32, f32)>) {
    let mut mesh = RoadMesh::default();
    append_road_ribbon(road, (LON0, LAT0, 0.0), &mut mesh).expect("ribbon");
    let per_triangle = mesh
        .indices
        .chunks(3)
        .map(|tri| {
            let codes: Vec<f32> = tri.iter().map(|i| mesh.uv2[*i as usize][0]).collect();
            assert!(
                codes.iter().all(|c| *c == codes[0]),
                "one code per triangle"
            );
            assert_eq!(
                RoadPaint::decode(8.0, codes[0]).lanes,
                1,
                "lane count survives"
            );
            SharedEdges::decode(codes[0])
        })
        .collect();
    let edges = mesh
        .positions
        .iter()
        .zip(&mesh.uv0)
        .map(|(p, uv)| (-p[2], uv[0]))
        .collect();
    (per_triangle, edges)
}

#[test]
fn lane_ways_running_edge_to_edge_share_a_dashed_divider_and_leave_no_gap() {
    // Two lanes of one roadway mapped as separate ways 4.6 m apart: a metre of mapping slack.
    let roads = resolve_road_overlaps(vec![eastbound("a", 0.0), eastbound("b", -4.6)]);
    let (a, b) = (by_id(&roads, "a"), by_id(&roads, "b"));
    let (a_tris, a_edges) = rendered(a);
    let (b_tris, b_edges) = rendered(b);
    let a_shared = SharedEdges {
        right: true,
        divider_right: true,
        ..SharedEdges::default()
    };
    let b_shared = SharedEdges {
        left: true,
        ..SharedEdges::default()
    };
    assert!(a_tris.iter().all(|s| *s == a_shared), "{a_tris:?}");
    assert!(
        b_tris.iter().all(|s| *s == b_shared),
        "exactly one ribbon paints the divider"
    );
    // a's right edge (u > 0) and b's left edge (u < 0) are the same line, midway.
    for (north, _) in a_edges.iter().filter(|(_, u)| *u > 0.0) {
        assert!((north + 2.3).abs() < 0.02, "a's inner edge at {north}");
    }
    for (north, _) in b_edges.iter().filter(|(_, u)| *u < 0.0) {
        assert!((north + 2.3).abs() < 0.02, "b's inner edge at {north}");
    }
}

#[test]
fn opposing_carriageways_keep_their_solid_edges() {
    let mut back = eastbound("b", -4.6);
    back.points.reverse();
    let roads = resolve_road_overlaps(vec![eastbound("a", 0.0), back]);
    for road in &roads {
        assert!(road.shared_edges.is_empty(), "{}", road.id);
        assert!(road.half_width_m.is_empty(), "{} is not widened", road.id);
        assert!(
            rendered(road)
                .0
                .iter()
                .all(|s| *s == SharedEdges::default())
        );
    }
}

#[test]
fn carriageways_either_side_of_a_median_are_left_alone() {
    let roads = resolve_road_overlaps(vec![eastbound("a", 0.0), eastbound("b", -9.6)]);
    for road in &roads {
        assert!(
            road.shared_edges.is_empty() && road.half_width_m.is_empty(),
            "{}",
            road.id
        );
    }
}

#[test]
fn class_default_widths_touching_prove_nothing() {
    let mut guessed = eastbound("b", -4.6);
    guessed.lanes.source = LaneSource::ClassDefault;
    let roads = resolve_road_overlaps(vec![eastbound("a", 0.0), guessed]);
    assert!(roads.iter().all(|r| r.shared_edges.is_empty()));
}

#[test]
fn the_divider_ends_where_the_lanes_part() {
    // Edge to edge for 30 m, then b peels away to the south.
    let b = lane_way(
        "b",
        &[
            (0.0, -3.6),
            (10.0, -3.6),
            (20.0, -3.6),
            (30.0, -3.6),
            (40.0, -12.0),
            (50.0, -22.0),
            (60.0, -32.0),
        ],
    );
    let roads = resolve_road_overlaps(vec![eastbound("a", 0.0), b]);
    let (tris, _) = rendered(by_id(&roads, "a"));
    assert!(tris.first().expect("tri").divider_right);
    assert_eq!(*tris.last().expect("tri"), SharedEdges::default());
    let flips = tris.windows(2).filter(|w| w[0] != w[1]).count();
    assert_eq!(flips, 1, "one change of paint along the ribbon: {tris:?}");
}
