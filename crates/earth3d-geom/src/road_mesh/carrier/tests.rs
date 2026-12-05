use earth3d_core::{LaneLayout, LonLat, RoadClass, RoadSegment};

use super::*;
use crate::bridge_mesh::generate_bridges_mesh;
use crate::road_mesh::viewer_ground_m;

const LAT0: f64 = 51.91;
const LON0: f64 = 4.48;

fn at(east_m: f64, north_m: f64) -> LonLat {
    LonLat {
        lon: LON0 + east_m / (111_320.0 * LAT0.to_radians().cos()),
        lat: LAT0 + north_m / 110_574.0,
    }
}

/// A bridge-flagged way through `pts` (metres east, north) over terrain `elev`.
fn way(id: &str, class: RoadClass, pts: &[(f64, f64)], elev: &[f32]) -> RoadSegment {
    RoadSegment {
        id: id.to_string(),
        class,
        width_m: if class == RoadClass::Pedestrian {
            2.0
        } else {
            6.4
        },
        v_start_m: 0.0,
        is_bridge: true,
        is_oneway: false,
        lanes: LaneLayout::default(),
        level: 1,
        osm_way_id: None,
        on_structure: false,
        half_width_m: Vec::new(),
        shared_edges: Vec::new(),
        points: pts.iter().map(|(e, n)| at(*e, *n)).collect(),
        elev_m: elev.to_vec(),
    }
}

fn carrier_decks_alone(roads: Vec<RoadSegment>) -> (Vec<RoadSegment>, Vec<BridgeSpec>) {
    carrier_decks(roads, &[])
}

fn lines(deck: &BridgeSpec) -> usize {
    deck.slab.as_ref().map_or(0, |s| s.lines.len())
}

#[test]
fn pieces_of_one_canal_bridge_share_a_deck_that_spans_bank_to_bank() {
    // Two pieces meet mid-canal: bank at 2 m, water at 0 m. Cut where the lanes change, they
    // are still one bridge, and the deck must not dip to the water at the cut.
    let west = way(
        "w",
        RoadClass::Local,
        &[(0.0, 0.0), (6.0, 0.0), (12.0, 0.0)],
        &[2.0, 0.0, 0.0],
    );
    let east = way(
        "e",
        RoadClass::Local,
        &[(12.0, 0.0), (18.0, 0.0), (24.0, 0.0)],
        &[0.0, 0.0, 2.0],
    );
    let (roads, decks) = carrier_decks_alone(vec![west, east]);
    assert_eq!(decks.len(), 1, "one deck for the end-to-end run");
    assert_eq!(lines(&decks[0]), 1, "the run is one carried way");
    assert_eq!(decks[0].deck_layer, 1);
    for road in &roads {
        assert!(road.on_structure, "every piece is carried");
        for (p, h) in road.points.iter().zip(&road.elev_m) {
            let on_bank = *p == at(0.0, 0.0) || *p == at(24.0, 0.0);
            assert!(
                on_bank || *h >= 1.9,
                "roadway stays at bank height over the water, got {h}"
            );
        }
    }
    let mesh = generate_bridges_mesh(&decks, (LON0, LAT0, 0.0));
    assert!(!mesh.positions.is_empty(), "the deck is meshed");
}

#[test]
fn ways_side_by_side_and_across_one_obstacle_share_one_deck() {
    let ground = [2.0, 0.0, 2.0];
    let span = |n: f64| [(0.0, n), (15.0, n), (30.0, n)];
    let north = way("n", RoadClass::Arterial, &span(5.0), &ground);
    let south = way("s", RoadClass::Arterial, &span(-5.0), &ground);
    let cycle = way("c", RoadClass::Pedestrian, &span(11.0), &ground);
    // A footway cutting diagonally across both carriageways.
    let across = way(
        "x",
        RoadClass::Pedestrian,
        &[(4.0, -11.0), (15.0, 0.0), (26.0, 11.0)],
        &ground,
    );
    let (roads, decks) = carrier_decks_alone(vec![north, south, cycle, across]);
    assert_eq!(decks.len(), 1, "one structure for the crossing");
    assert_eq!(lines(&decks[0]), 4);
    assert!(roads.iter().all(|r| r.on_structure));
    let spread = |f: fn(f32, f32) -> f32, init: f32| {
        roads
            .iter()
            // Between the banks: the ends themselves dive under them.
            .flat_map(|r| r.elev_m.iter().take(r.elev_m.len() - 1).skip(1).copied())
            .fold(init, f)
    };
    assert!(
        spread(f32::max, f32::MIN) - spread(f32::min, f32::MAX) < 0.8,
        "ways on one short deck ride one surface"
    );
    assert!(
        decks[0].deck_width_m > 20.0,
        "nominal width spans the carried ways, got {}",
        decks[0].deck_width_m
    );
}

#[test]
fn seated_and_ground_pieces_get_no_deck() {
    let ground = [2.0, 0.0, 2.0];
    let mut seated = way(
        "s",
        RoadClass::Local,
        &[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)],
        &ground,
    );
    seated.on_structure = true;
    let mut plain = way(
        "g",
        RoadClass::Local,
        &[(60.0, 0.0), (70.0, 0.0), (80.0, 0.0)],
        &ground,
    );
    plain.is_bridge = false;
    let (roads, decks) = carrier_decks_alone(vec![seated, plain]);
    assert!(decks.is_empty());
    assert_eq!(
        roads[0].points.len(),
        3,
        "pieces without a deck are untouched"
    );
}

#[test]
fn a_flyover_on_another_level_keeps_its_own_deck() {
    let ground = [3.0, 3.0, 3.0];
    let lower = way(
        "l",
        RoadClass::Local,
        &[(0.0, 0.0), (20.0, 0.0), (40.0, 0.0)],
        &ground,
    );
    let mut upper = way(
        "u",
        RoadClass::Local,
        &[(21.0, -20.0), (21.0, 1.0), (21.0, 20.0)],
        &ground,
    );
    upper.level = 2;
    let (_, decks) = carrier_decks_alone(vec![lower, upper]);
    assert_eq!(
        decks.len(),
        2,
        "ways crossing on different levels are stacked"
    );
}

#[test]
fn a_path_alongside_joins_the_deck_whatever_level_it_is_mapped_on() {
    let ground = [3.0, 0.0, 3.0];
    let road = way(
        "r",
        RoadClass::Local,
        &[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)],
        &ground,
    );
    let mut path = way(
        "p",
        RoadClass::Pedestrian,
        &[(0.0, 6.0), (10.0, 6.0), (20.0, 6.0)],
        &ground,
    );
    path.level = 0;
    let (_, decks) = carrier_decks_alone(vec![road, path]);
    assert_eq!(decks.len(), 1);
}

#[test]
fn bridges_further_apart_than_a_median_stay_separate() {
    let ground = [3.0, 0.0, 3.0];
    let span = |n: f64| [(0.0, n), (10.0, n), (20.0, n)];
    let a = way("a", RoadClass::Local, &span(0.0), &ground);
    let b = way("b", RoadClass::Local, &span(20.0), &ground);
    let (_, decks) = carrier_decks_alone(vec![a, b]);
    assert_eq!(decks.len(), 2);
}

#[test]
fn a_deck_meeting_a_structure_continues_at_its_height() {
    // The seated piece ends 9 m up on a modelled bridge; the leftover piece carries on from
    // there instead of starting from the terrain 7 m below.
    let mut seated = way(
        "s",
        RoadClass::Local,
        &[(-40.0, 0.0), (-20.0, 0.0), (0.0, 0.0)],
        &[9.0, 9.0, 9.0],
    );
    seated.on_structure = true;
    let leftover = way(
        "l",
        RoadClass::Local,
        &[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)],
        &[2.0, 2.0, 2.0],
    );
    let (roads, decks) = carrier_decks_alone(vec![seated, leftover]);
    assert_eq!(decks.len(), 1);
    let joined = roads[1].elev_m.first().copied();
    assert_eq!(joined, Some(9.0), "no step where the two decks meet");
    let far = roads[1].elev_m.last().copied().unwrap_or(f32::MAX);
    assert!(far < 9.0, "and it comes down towards the bank, got {far}");
}

#[test]
fn every_exit_of_the_deck_is_a_mouth() {
    let ground = [2.0, 0.0, 2.0];
    let west = way(
        "w",
        RoadClass::Local,
        &[(0.0, 0.0), (6.0, 0.0), (12.0, 0.0)],
        &ground,
    );
    let east = way(
        "e",
        RoadClass::Pedestrian,
        &[(12.0, 0.0), (18.0, 0.0), (24.0, 0.0)],
        &ground,
    );
    let (_, decks) = carrier_decks_alone(vec![west, east]);
    assert_eq!(
        decks.len(),
        1,
        "a way continuing as a path is one structure"
    );
    let mouths = decks[0].slab.as_ref().map_or(0, |s| s.mouths.len());
    assert_eq!(mouths, 2, "the joint between the two ways is not a mouth");
}

#[test]
fn a_deck_lies_under_its_terrain_only_where_it_dives_under_a_bank() {
    // A road at grade over a path in a cutting the terrain model does not resolve: nothing dips
    // between the banks, and the terrain rises from them faster than a deck may climb.
    let ground = [15.4, 16.6, 16.9, 16.85, 16.4, 15.0];
    let pts: Vec<(f64, f64)> = (0..6).map(|i| (0.0, f64::from(i) * 6.0)).collect();
    let (roads, decks) = carrier_decks_alone(vec![way("r", RoadClass::Local, &pts, &ground)]);
    assert_eq!(decks.len(), 1);
    let road = &roads[0];
    let terrain = |p: LonLat| {
        let north = (p.lat - LAT0) * 110_574.0 / 6.0;
        let i = (north.floor() as usize).min(4);
        let t = (north - i as f64) as f32;
        viewer_ground_m(Some(ground[i] + (ground[i + 1] - ground[i]) * t))
    };
    let last = road.points.len() - 1;
    for (i, (p, h)) in road.points.iter().zip(&road.elev_m).enumerate() {
        let under = terrain(*p);
        if i == 0 || i == last {
            // The viewer lifts a ribbon end lying under its ground onto that ground, where the
            // ground ribbon it continues is drawn, whatever height was sampled here.
            assert!(*h < under - 0.3, "deck end {h} not under the bank {under}");
        } else {
            assert!(*h >= under - 1e-3, "deck {h} under terrain {under}");
        }
    }
}

/// A modelled bridge on a straight axis from the origin 200 m east, 10 m up.
fn straight_viaduct(carried: Vec<i64>) -> BridgeSpec {
    BridgeSpec {
        id: "osm-bridge".to_string(),
        name: String::new(),
        style: BridgeStyle::Beam,
        material: BridgeMaterial::Concrete,
        centerline: vec![at(0.0, 0.0), at(100.0, 0.0), at(200.0, 0.0)],
        tower_coords: Vec::new(),
        anchorage_coords: Vec::new(),
        deck_width_m: 10.0,
        deck_thickness_m: 1.0,
        deck_clearance_m: 10.0,
        approach_elev_m: 10.0,
        deck_levels: 1,
        deck_layer: 1,
        lower_decks: Vec::new(),
        carried_way_ids: carried,
        has_central_promenade: false,
        cable_count: 0,
        tower_fractions: Vec::new(),
        tower_height_m: 0.0,
        tower_width_m: 0.0,
        cable_sag_m: 0.0,
        ground_profile_m: vec![10.0, 0.0, 0.0, 0.0, 10.0],
        slab: None,
    }
}

#[test]
fn a_way_its_own_structure_fails_to_follow_gets_no_second_deck() {
    // The real viaduct bends away from the straight axis it is modelled on, so most of the
    // way lies off that deck and is not seated on it.
    let bent = || {
        let mut road = way(
            "v",
            RoadClass::Arterial,
            &[(20.0, 1.0), (60.0, 1.0), (100.0, 30.0), (160.0, 70.0)],
            &[3.0, 3.0, 3.0, 3.0],
        );
        road.osm_way_id = Some(7);
        road
    };
    let named = straight_viaduct(vec![7]);
    let (roads, decks) = carrier_decks(vec![bent()], std::slice::from_ref(&named));
    assert!(decks.is_empty(), "the viaduct is already a structure");
    assert!(!roads[0].on_structure, "and the way stays on the ground");
    // Beside a structure that does not name it, the same way is a crossing of its own.
    let stranger = straight_viaduct(vec![8]);
    let (_, decks) = carrier_decks(vec![bent()], std::slice::from_ref(&stranger));
    assert_eq!(decks.len(), 1);
}

/// A north-south bridge piece over `ground` and a ground path crossing it without a shared
/// node, as `carrier_decks` leaves them.
fn crossed_by_a_path(ground: &[f32]) -> (Vec<RoadSegment>, Vec<RoadSegment>) {
    let pts: Vec<(f64, f64)> = (0..ground.len()).map(|i| (0.0, i as f64 * 6.0)).collect();
    let mid = 3.0 * (ground.len() - 1) as f64;
    let mut path = way(
        "p",
        RoadClass::Pedestrian,
        &[(-20.0, mid + 1.0), (20.0, mid + 1.0)],
        &[15.0, 15.0],
    );
    path.is_bridge = false;
    let (roads, _) = carrier_decks_alone(vec![way("r", RoadClass::Local, &pts, ground), path]);
    roads.into_iter().partition(|r| r.is_bridge)
}

#[test]
fn a_path_under_a_deck_at_grade_stops_at_its_edges_and_the_carried_way_is_whole() {
    let (carried, paths) = crossed_by_a_path(&[15.4, 15.1, 14.9, 14.85, 14.9, 15.0]);
    // 3.2 m of ribbon and the edge margin either side of the centreline.
    let edge = 3.2 + f64::from(EDGE_MARGIN_M);
    let east = |p: &LonLat| (p.lon - LON0) * 111_320.0 * LAT0.to_radians().cos();
    assert_eq!(paths.len(), 2, "the path is cut in two");
    for p in paths.iter().flat_map(|r| &r.points) {
        assert!(
            east(p).abs() > edge,
            "path vertex under the deck at {} m",
            east(p)
        );
    }
    let nearest = |sign: f64| {
        let reach = paths.iter().flat_map(|r| &r.points).map(|p| east(p) * sign);
        reach.filter(|e| *e > 0.0).fold(f64::INFINITY, f64::min)
    };
    assert!(nearest(1.0) < edge + 1.1 && nearest(-1.0) < edge + 1.1);
    assert_eq!(carried.len(), 1, "the carried way is one piece");
    assert!(carried[0].on_structure);
    assert_eq!(carried[0].points.first(), Some(&at(0.0, 0.0)));
    assert_eq!(carried[0].points.last(), Some(&at(0.0, 30.0)));
}

#[test]
fn a_path_under_a_high_deck_runs_through() {
    let mut ground = vec![15.0_f32; 31];
    for g in &mut ground[4..27] {
        *g = 0.5;
    }
    let (_, paths) = crossed_by_a_path(&ground);
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].points.len(), 2);
}
