use super::*;
use earth3d_core::{LonLat, RoadClass};
use glam::Vec3;

const LAT0: f64 = 40.7;
const LON0: f64 = -74.0;

fn at(east_m: f64, north_m: f64) -> LonLat {
    LonLat {
        lon: LON0 + east_m / (111_320.0 * LAT0.to_radians().cos()),
        lat: LAT0 + north_m / 110_574.0,
    }
}

fn road(points: Vec<LonLat>, width_m: f32, class: RoadClass) -> RoadSegment {
    RoadSegment {
        id: "r".to_string(),
        class,
        width_m,
        v_start_m: 5.0,
        is_bridge: false,
        is_oneway: false,
        half_width_m: Vec::new(),
        points,
        elev_m: Vec::new(),
    }
}

fn mesh_of(r: &RoadSegment) -> RoadMesh {
    let mut mesh = RoadMesh::default();
    let origin = (LON0, LAT0, 0.0);
    append_road_ribbon(r, origin, &mut mesh).expect("ribbon");
    mesh
}

#[test]
fn straight_ribbon_has_width_and_uv_contract() {
    let r = road(
        vec![at(0.0, 0.0), at(50.0, 0.0), at(100.0, 0.0)],
        8.0,
        RoadClass::Arterial,
    );
    let mesh = mesh_of(&r);
    assert_eq!(mesh.positions.len(), 6);
    assert_eq!(mesh.indices.len(), 12);
    for pair in mesh.positions.chunks(2) {
        let (l, rr) = (Vec3::from(pair[0]), Vec3::from(pair[1]));
        assert!((l.distance(rr) - 8.0).abs() < 0.02, "{}", l.distance(rr));
    }
    let us: Vec<f32> = mesh.uv0.iter().map(|uv| uv[0]).collect();
    assert_eq!(us, [-4.0, 4.0, -4.0, 4.0, -4.0, 4.0]);
    assert!((mesh.uv0[0][1] - 5.0).abs() < 1e-4);
    assert!((mesh.uv0[5][1] - 105.0).abs() < 0.2, "{}", mesh.uv0[5][1]);
    assert!(mesh.uv1.iter().all(|uv| *uv == [4.0, 1.0]));
    assert!(mesh.colors.iter().all(|c| c[3] == 255));
    assert!(mesh.normals.iter().all(|n| n[1] > 0.99));
    // Left of eastward travel is north, i.e. -Z in glTF.
    assert!(mesh.positions[0][2] < mesh.positions[1][2]);
}

#[test]
fn every_triangle_faces_up() {
    let r = road(
        vec![at(0.0, 0.0), at(40.0, 10.0), at(60.0, 60.0), at(20.0, 90.0)],
        6.0,
        RoadClass::Local,
    );
    let mesh = mesh_of(&r);
    for t in mesh.indices.chunks(3) {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(mesh.positions[t[k] as usize]));
        assert!((b - a).cross(c - a).y > 0.0);
    }
}

#[test]
fn right_angle_join_is_mitred() {
    let r = road(
        vec![at(0.0, 0.0), at(50.0, 0.0), at(50.0, 50.0)],
        10.0,
        RoadClass::Local,
    );
    let mesh = mesh_of(&r);
    let corner_l = Vec3::from(mesh.positions[2]);
    let corner_r = Vec3::from(mesh.positions[3]);
    let centre = (corner_l + corner_r) * 0.5;
    // Turning left from east to north: the inner (left) corner sits 5 m back and 5 m north,
    // i.e. perpendicular distance 5 m from both legs.
    let off = corner_l - centre;
    assert!(
        (off.x + 5.0).abs() < 0.02 && (-off.z - 5.0).abs() < 0.02,
        "{off}"
    );
    assert!((corner_l.distance(corner_r) - 10.0 * 2.0_f32.sqrt()).abs() < 0.03);
    assert_eq!(mesh.uv0[2][0], -5.0);
}

#[test]
fn hairpin_mitre_is_limited() {
    let r = road(
        vec![at(0.0, 0.0), at(50.0, 0.0), at(0.0, 2.0)],
        10.0,
        RoadClass::Local,
    );
    let mesh = mesh_of(&r);
    let center = Vec3::new(50.0, mesh.positions[2][1], 0.0);
    let reach = Vec3::from(mesh.positions[2]).distance(center);
    assert!(reach <= 5.0 * MITRE_LIMIT + 0.05, "{reach}");
}

#[test]
fn drape_uses_viewer_ground_formula_plus_class_lift() {
    let mut r = road(vec![at(0.0, 0.0), at(10.0, 0.0)], 4.0, RoadClass::Motorway);
    r.elev_m = vec![50.0, 0.0];
    let mesh = mesh_of(&r);
    let lift = ROAD_BASE_LIFT_M + RoadClass::Motorway.stack_lift_m();
    assert!((mesh.positions[0][1] - (49.95 + lift)).abs() < 0.01);
    assert!((mesh.positions[2][1] - (VIEWER_GROUND_FLOOR_M + lift)).abs() < 0.01);
    assert!(RoadClass::Motorway.stack_lift_m() > RoadClass::Pedestrian.stack_lift_m());
}

#[test]
fn grid_bins_whole_segments_and_bounds_cover_them() {
    let bounds = GeoBbox::new(
        at(0.0, 0.0).lon,
        LAT0,
        at(3000.0, 0.0).lon,
        at(0.0, 1000.0).lat,
    )
    .expect("bbox");
    let roads = vec![
        road(
            vec![at(100.0, 100.0), at(900.0, 100.0)],
            7.0,
            RoadClass::Local,
        ),
        road(
            vec![at(2500.0, 500.0), at(2900.0, 900.0)],
            7.0,
            RoadClass::Local,
        ),
    ];
    let tiles = generate_road_tile_meshes(&roads, bounds, 1000.0);
    assert_eq!(tiles.len(), 2);
    for (tile, r) in tiles.iter().zip(&roads) {
        assert!(
            r.points
                .iter()
                .all(|p| tile.bounds.contains_point(p.lon, p.lat))
        );
        assert!(tile.height_range.0 < 0.2 && tile.height_range.1 > 0.2);
    }
}

#[test]
fn clip_ring_cuts_outside_runs_and_advances_v() {
    let r = road(
        (0..10).map(|i| at(f64::from(i) * 10.0, 0.0)).collect(),
        6.0,
        RoadClass::Local,
    );
    let (w, e) = (at(35.0, 0.0).lon, at(200.0, 0.0).lon);
    let ring = [(w, 40.0), (e, 40.0), (e, 41.0), (w, 41.0)];
    let clipped = clip_roads_to_ring(vec![r], &ring);
    assert_eq!(clipped.len(), 1);
    assert_eq!(clipped[0].points.len(), 6);
    assert!(
        (clipped[0].v_start_m - 45.0).abs() < 0.1,
        "{}",
        clipped[0].v_start_m
    );
}

fn named(id: &str, r: RoadSegment) -> RoadSegment {
    RoadSegment {
        id: id.to_string(),
        ..r
    }
}

fn east_line(north_m: f64, from_m: f64, to_m: f64) -> Vec<LonLat> {
    (0..=10)
        .map(|k| at(from_m + (to_m - from_m) * f64::from(k) / 10.0, north_m))
        .collect()
}

#[test]
fn oneway_ribbons_encode_class_plus_eight() {
    let mut r = road(east_line(0.0, 0.0, 50.0), 8.0, RoadClass::Arterial);
    r.is_oneway = true;
    let mesh = mesh_of(&r);
    assert!(mesh.uv1.iter().all(|uv| (uv[1] - 9.0).abs() < 1e-6));
}

#[test]
fn exact_duplicates_are_dropped_keeping_the_higher_class() {
    let a = named("a", road(east_line(0.0, 0.0, 100.0), 8.0, RoadClass::Local));
    let mut rev = east_line(0.0, 0.0, 100.0);
    rev.reverse();
    let b = named("b", road(rev, 13.6, RoadClass::Arterial));
    let out = resolve_road_overlaps(vec![a, b]);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].class, RoadClass::Arterial);
}

#[test]
fn parallel_carriageways_split_the_gap() {
    let a = named(
        "a",
        road(east_line(0.0, 0.0, 200.0), 13.6, RoadClass::Arterial),
    );
    let b = named(
        "b",
        road(east_line(10.0, 0.0, 200.0), 13.6, RoadClass::Arterial),
    );
    let out = resolve_road_overlaps(vec![a, b]);
    assert_eq!(out.len(), 2);
    for r in &out {
        for i in 1..r.points.len() - 1 {
            let h = r.half_width_at(i);
            assert!((h - 5.0).abs() < 0.05, "{} vertex {i}: half {h}", r.id);
        }
    }
    // Ribbons now meet without overlapping: generated meshes stay within ±5 m across.
    let mesh = mesh_of(&out[0]);
    assert!(mesh.uv0.iter().all(|uv| uv[0].abs() <= 5.05));
}

#[test]
fn lower_class_inside_a_wider_road_collapses_and_continuations_are_untouched() {
    let main = named(
        "main",
        road(east_line(0.0, 0.0, 200.0), 13.6, RoadClass::Arterial),
    );
    let next = named(
        "next",
        road(east_line(0.0, 200.0, 400.0), 13.6, RoadClass::Arterial),
    );
    let service = named(
        "svc",
        road(east_line(3.0, 20.0, 180.0), 4.0, RoadClass::Service),
    );
    let sidewalk = named(
        "walk",
        road(east_line(9.0, 0.0, 200.0), 2.0, RoadClass::Pedestrian),
    );
    let out = resolve_road_overlaps(vec![main, next, service, sidewalk]);
    let ids: Vec<&str> = out.iter().map(|r| r.id.as_str()).collect();
    assert!(
        !ids.contains(&"svc"),
        "service road inside the arterial is removed"
    );
    for r in &out {
        assert!(
            r.half_width_m.is_empty(),
            "{} must keep its full width",
            r.id
        );
    }
}

fn line_through(cx: f64, angle_deg: f64, half_len: f64) -> Vec<LonLat> {
    let (dx, dy) = (angle_deg.to_radians().cos(), angle_deg.to_radians().sin());
    (0..=10)
        .map(|k| {
            let t = -half_len + 2.0 * half_len * f64::from(k) / 10.0;
            at(cx + dx * t, dy * t)
        })
        .collect()
}

/// An avenue ending at a junction with a street crossing at `angle_deg` keeps full width
/// (square butt end) up to and including its last vertex.
fn assert_full_width_into_junction(angle_deg: f64) {
    let avenue = named(
        "avenue",
        road(east_line(0.0, 0.0, 100.0), 13.6, RoadClass::Arterial),
    );
    let cross = named(
        "cross",
        road(
            line_through(100.0, angle_deg, 80.0),
            13.6,
            RoadClass::Arterial,
        ),
    );
    let out = resolve_road_overlaps(vec![avenue, cross]);
    let avenue = out.iter().find(|r| r.id == "avenue").expect("avenue kept");
    for i in 0..avenue.points.len() {
        let h = avenue.half_width_at(i);
        assert!(
            (h - 6.8).abs() < 1e-4,
            "{angle_deg}° junction: vertex {i} half {h}"
        );
    }
    let mesh = mesh_of(avenue);
    let last = mesh.uv1.len() - 1;
    assert!((mesh.uv1[last][0] - 6.8).abs() < 1e-4 && (mesh.uv1[last - 1][0] - 6.8).abs() < 1e-4);
}

#[test]
fn ribbon_meeting_a_cross_street_at_right_angles_keeps_full_width() {
    assert_full_width_into_junction(90.0);
}

#[test]
fn shallow_crossing_is_a_junction_not_a_parallel_neighbour() {
    // A diagonal (Broadway-like) street crossing at 20° lies inside the parallel cone but meets
    // the avenue at a junction, so it must not taper the avenue's end to a point.
    assert_full_width_into_junction(20.0);
}

fn deck(from_m: f64, to_m: f64, width: f32) -> earth3d_core::BridgeSpec {
    earth3d_core::BridgeSpec {
        id: "deck".to_string(),
        name: "Deck".to_string(),
        style: earth3d_core::BridgeStyle::Beam,
        material: earth3d_core::BridgeMaterial::Concrete,
        centerline: vec![at(from_m, 0.0), at(to_m, 0.0)],
        tower_coords: Vec::new(),
        anchorage_coords: Vec::new(),
        deck_width_m: width,
        deck_thickness_m: 2.8,
        deck_clearance_m: 13.5,
        approach_elev_m: 8.5,
        deck_levels: 1,
        lower_deck: None,
        has_central_promenade: false,
        cable_count: 2,
        tower_fractions: Vec::new(),
        tower_height_m: 0.0,
        tower_width_m: 0.0,
        cable_sag_m: 0.0,
        ground_profile_m: Vec::new(),
    }
}

#[test]
fn only_bridge_pieces_on_a_modelled_deck_are_dropped() {
    let flagged = |id: &str, north_m: f64, (a, b): (f64, f64)| {
        let mut r = named(id, road(east_line(north_m, a, b), 8.0, RoadClass::Local));
        r.is_bridge = true;
        r
    };
    let roads = vec![
        // Carriageway 4 m off a 20 m wide deck's centreline: carried (4 <= 10 + 6).
        flagged("on-deck", 4.0, (10.0, 190.0)),
        // Flagged overpass elsewhere with no modelled deck: stays at ground.
        flagged("unmodelled", 400.0, (0.0, 60.0)),
        // Parallel flagged piece 30 m away from the deck: not carried by it.
        flagged("beside", 30.0, (10.0, 190.0)),
        // Ground road under the deck is not bridge-flagged and always stays.
        named(
            "under",
            road(east_line(0.0, 50.0, 150.0), 8.0, RoadClass::Local),
        ),
    ];
    let kept = drop_roads_carried_by_decks(roads, &[deck(0.0, 200.0, 20.0)]);
    let ids: Vec<&str> = kept.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["unmodelled", "beside", "under"]);
}

#[test]
fn unmodelled_bridge_pieces_over_water_are_dropped() {
    let river = earth3d_core::WaterPolygon {
        id: "river".to_string(),
        class: earth3d_core::WaterClass::River,
        is_salt: false,
        elev_m: 0.0,
        polygon: earth3d_core::FootprintPolygon {
            exterior: vec![
                at(0.0, -50.0),
                at(200.0, -50.0),
                at(200.0, 50.0),
                at(0.0, 50.0),
            ],
            interiors: Vec::new(),
        },
    };
    let bridge = |id: &str, north_m: f64| {
        let mut r = named(
            id,
            road(east_line(north_m, 20.0, 180.0), 6.0, RoadClass::Local),
        );
        r.is_bridge = true;
        r
    };
    let roads = vec![
        bridge("over-river", 0.0),
        // Overpass on land, north of the river.
        bridge("overpass", 300.0),
        // Ordinary quay road along the water's edge stays whatever it touches.
        named(
            "quay",
            road(east_line(0.0, 20.0, 180.0), 6.0, RoadClass::Local),
        ),
    ];
    let kept = drop_bridge_pieces_over_water(roads, core::slice::from_ref(&river));
    let ids: Vec<&str> = kept.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["overpass", "quay"]);
}
