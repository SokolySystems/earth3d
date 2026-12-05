use earth3d_core::{
    BridgeMaterial, BridgeSpec, BridgeStyle, LaneLayout, LonLat, LowerDeck, RoadClass, RoadPaint,
    RoadSegment,
};

use super::*;
use crate::bridge_mesh::{BRIDGE_DECK_ALPHA, generate_bridges_mesh};
use crate::road_mesh::{RoadMesh, append_road_ribbon, resolve_road_overlaps};

mod bend;

const LAT0: f64 = 40.85;
const LON0: f64 = -73.95;

fn at(east_m: f64, north_m: f64) -> LonLat {
    LonLat {
        lon: LON0 + east_m / (111_320.0 * LAT0.to_radians().cos()),
        lat: LAT0 + north_m / 110_574.0,
    }
}

fn east_line(north_m: f64, from_m: f64, to_m: f64) -> Vec<LonLat> {
    (0..=10)
        .map(|i| at(from_m + (to_m - from_m) * f64::from(i) / 10.0, north_m))
        .collect()
}

/// A one-way bridge carriageway with tagged lanes on OSM `layer` `level`.
fn carriageway(id: &str, north_m: f64, (lanes, level): (u8, i8), way: i64) -> RoadSegment {
    RoadSegment {
        id: id.to_string(),
        class: RoadClass::Motorway,
        width_m: f32::from(lanes) * 3.6,
        v_start_m: 0.0,
        is_bridge: true,
        is_oneway: true,
        lanes: LaneLayout {
            total: lanes,
            backward: 0,
            source: earth3d_core::LaneSource::Tagged,
            travel_width_m: f32::from(lanes) * 3.6,
        },
        level,
        osm_way_id: Some(way),
        on_structure: false,
        half_width_m: Vec::new(),
        shared_edges: Vec::new(),
        // The two carriageways of a level carry opposing traffic.
        points: if north_m > 0.0 {
            east_line(north_m, 900.0, 100.0)
        } else {
            east_line(north_m, 100.0, 900.0)
        },
        elev_m: vec![3.0; 11],
    }
}

/// A 1 km suspension span whose upper deck (layer 2) carries ways 1 and 2 and whose lower deck
/// (layer 1) carries ways 3 and 4.
fn double_deck() -> BridgeSpec {
    BridgeSpec {
        id: "span".to_string(),
        name: "Span".to_string(),
        style: BridgeStyle::SteelSuspension,
        material: BridgeMaterial::Steel,
        centerline: vec![at(0.0, 0.0), at(500.0, 0.0), at(1000.0, 0.0)],
        tower_coords: Vec::new(),
        anchorage_coords: Vec::new(),
        deck_width_m: 34.0,
        deck_thickness_m: 6.0,
        deck_clearance_m: 55.0,
        approach_elev_m: 40.0,
        deck_levels: 2,
        deck_layer: 2,
        lower_decks: vec![LowerDeck {
            layer: 1,
            width_m: 30.0,
            drop_m: 7.0,
        }],
        carried_way_ids: vec![1, 2, 3, 4],
        has_central_promenade: false,
        cable_count: 4,
        tower_fractions: vec![0.25, 0.75],
        tower_height_m: 120.0,
        tower_width_m: 44.0,
        cable_sag_m: 61.0,
        ground_profile_m: Vec::new(),
        slab: None,
    }
}

fn stacked_roads() -> Vec<RoadSegment> {
    vec![
        carriageway("upper-east", -8.0, (4, 2), 1),
        carriageway("upper-west", 8.0, (4, 2), 2),
        carriageway("lower-east", -7.0, (3, 1), 3),
        carriageway("lower-west", 7.0, (3, 1), 4),
    ]
}

#[test]
fn each_layer_rides_its_own_deck_and_nothing_is_dropped() {
    let br = double_deck();
    let (roads, seated) = seat_roads_on_decks(stacked_roads(), core::slice::from_ref(&br));
    assert_eq!((roads.len(), seated), (4, 4));
    for road in &roads {
        assert!(road.on_structure, "{}", road.id);
        let drop = if road.level == 1 { 7.0 } else { 0.0 };
        for (p, h) in road.points.iter().zip(&road.elev_m) {
            let frac = ((p.lon - LON0) / (at(1000.0, 0.0).lon - LON0)) as f32;
            let deck = deck_surface_elevation_m(&br, frac).expect("deck") - drop;
            assert!(
                (h - deck).abs() < 0.05,
                "{} at {frac}: {h} vs {deck}",
                road.id
            );
        }
    }
    // Stacked carriageways overlap in plan but not in space: neither level is narrowed away.
    let resolved = resolve_road_overlaps(roads);
    assert_eq!(resolved.len(), 4);
    assert!(resolved.iter().all(|r| r.half_width_m.is_empty()));
}

#[test]
fn rendered_decks_carry_their_tagged_lanes_on_a_slab() {
    let br = double_deck();
    let (roads, _) = seat_roads_on_decks(stacked_roads(), core::slice::from_ref(&br));
    let origin = (LON0, LAT0, 0.0);
    let slab = generate_bridges_mesh(core::slice::from_ref(&br), origin);
    let slab_y: Vec<f32> = slab
        .positions
        .iter()
        .zip(&slab.colors)
        .filter(|(_, c)| c[3] == BRIDGE_DECK_ALPHA)
        .map(|(p, _)| p[1])
        .collect();
    for road in &roads {
        let mut mesh = RoadMesh::default();
        append_road_ribbon(road, origin, &mut mesh).expect("ribbon");
        let expected = if road.level == 2 { 4 } else { 3 };
        for (uv1, uv2) in mesh.uv1.iter().zip(&mesh.uv2) {
            let paint = RoadPaint::decode(uv1[1], uv2[0]);
            assert_eq!(paint.lanes, expected, "{}", road.id);
            assert!(paint.oneway && paint.on_structure && paint.backward == 0);
        }
        // Mid-span the ribbon lies just above a deck slab of its own level, far above the
        // terrain height the piece arrived with.
        let mid = mesh.positions[mesh.positions.len() / 2][1];
        let gap = slab_y
            .iter()
            .map(|y| mid - y)
            .filter(|g| *g >= 0.0)
            .fold(f32::INFINITY, f32::min);
        assert!(gap < 0.5, "{} floats {gap} m above its slab", road.id);
        assert!(mid > 40.0, "{} left at ground height {mid}", road.id);
    }
    let upper = roads.iter().find(|r| r.level == 2).expect("upper");
    let lower = roads.iter().find(|r| r.level == 1).expect("lower");
    assert!((upper.elev_m[5] - lower.elev_m[5] - 7.0).abs() < 1e-3);
}

#[test]
fn only_pieces_over_a_modelled_deck_are_seated() {
    let flagged = |id: &str, north_m: f64, (a, b): (f64, f64)| {
        let mut r = carriageway(id, north_m, (2, 0), 99);
        r.points = east_line(north_m, a, b);
        r
    };
    let mut ground = flagged("under", 0.0, (300.0, 700.0));
    ground.is_bridge = false;
    let roads = vec![
        // 4 m off a 34 m wide deck's centreline: carried.
        flagged("on-deck", 4.0, (100.0, 900.0)),
        // Flagged overpass elsewhere with no modelled deck: stays at ground.
        flagged("unmodelled", 4000.0, (0.0, 60.0)),
        // Parallel flagged piece 40 m away from the deck: not carried by it.
        flagged("beside", 40.0, (100.0, 900.0)),
        // Ground road under the deck is not bridge-flagged and always stays on the terrain.
        ground,
    ];
    let (roads, seated) = seat_roads_on_decks(roads, &[double_deck()]);
    assert_eq!(seated, 1);
    let on: Vec<&str> = roads
        .iter()
        .filter(|r| r.on_structure)
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(on, ["on-deck"]);
    assert_eq!(roads.len(), 4, "unseated pieces remain ground ribbons");
    assert!(
        roads
            .iter()
            .filter(|r| !r.on_structure)
            .all(|r| r.elev_m == vec![3.0; 11])
    );
}

#[test]
fn the_bridge_naming_the_way_wins_over_one_that_merely_overlaps() {
    let mut low = double_deck();
    low.id = "low".to_string();
    low.carried_way_ids = vec![7];
    low.lower_decks.clear();
    low.deck_levels = 1;
    low.approach_elev_m = 10.0;
    low.deck_clearance_m = 12.0;
    let high = double_deck();
    let road = carriageway("r", 2.0, (4, 2), 1);
    let (roads, _) = seat_roads_on_decks(vec![road], &[low, high]);
    assert!(
        roads[0].elev_m.iter().all(|h| *h > 40.0),
        "{:?}",
        roads[0].elev_m
    );
}
