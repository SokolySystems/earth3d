use super::*;
use earth3d_core::{
    BridgeMaterial, BridgeStyle, BuildingClass, FootprintPolygon, RoadClass, RoofShape, SourceTier,
    TunnelStyle,
};

const LAT0: f64 = 51.9;
const LON0: f64 = 4.46;

fn at(east_m: f64, north_m: f64) -> LonLat {
    LonLat {
        lon: LON0 + east_m / (111_320.0 * LAT0.to_radians().cos()),
        lat: LAT0 + north_m / 110_574.0,
    }
}

fn tree(east_m: f64, north_m: f64) -> [f64; 5] {
    let p = at(east_m, north_m);
    [p.lon, p.lat, 2.0, 3.0, 7.0]
}

/// 8 m carriageway running east along north = 0 from 0 to 200 m.
fn road() -> RoadSegment {
    RoadSegment {
        id: "r".to_string(),
        class: RoadClass::Arterial,
        width_m: 8.0,
        v_start_m: 0.0,
        is_bridge: false,
        is_oneway: false,
        lanes: earth3d_core::LaneLayout::default(),
        level: 0,
        osm_way_id: None,
        on_structure: false,
        half_width_m: Vec::new(),
        shared_edges: Vec::new(),
        points: (0..=10).map(|k| at(20.0 * f64::from(k), 0.0)).collect(),
        elev_m: Vec::new(),
    }
}

/// Portal at (500, 0) heading north: the 12 m wide approach runs 60 m south of the face.
fn portal() -> TunnelPortalSpec {
    TunnelPortalSpec {
        id: "p".to_string(),
        name: String::new(),
        style: TunnelStyle::RiverTunnelPortal,
        portal_coord: at(500.0, 0.0),
        heading_deg: 0.0,
        width_m: 12.0,
        height_m: 7.0,
        bore_count: 2,
        bores: Vec::new(),
        approach_len_m: 60.0,
        approach_path: Vec::new(),
        ground_elev_m: 0.0,
        ground_rise_m: 0.0,
        vent_tower_coord: None,
        vent_tower_height_m: 0.0,
    }
}

/// 20 m deck running east along north = 300 from 0 to 200 m.
fn deck() -> BridgeSpec {
    BridgeSpec {
        id: "deck".to_string(),
        name: "Deck".to_string(),
        style: BridgeStyle::Beam,
        material: BridgeMaterial::Concrete,
        centerline: vec![at(0.0, 300.0), at(200.0, 300.0)],
        tower_coords: Vec::new(),
        anchorage_coords: Vec::new(),
        deck_width_m: 20.0,
        deck_thickness_m: 2.0,
        deck_clearance_m: 12.0,
        approach_elev_m: 6.0,
        deck_levels: 1,
        deck_layer: 0,
        lower_decks: Vec::new(),
        carried_way_ids: Vec::new(),
        has_central_promenade: false,
        cable_count: 2,
        tower_fractions: Vec::new(),
        tower_height_m: 0.0,
        tower_width_m: 0.0,
        cable_sag_m: 0.0,
        ground_profile_m: Vec::new(),
        slab: None,
    }
}

/// 30 m square block at (800..830, 0..30) with a 10 m courtyard in the middle.
fn block() -> BuildingRecord {
    let square = |lo: f64, hi: f64| {
        let (y0, y1) = (lo - 800.0, hi - 800.0);
        vec![at(lo, y0), at(hi, y0), at(hi, y1), at(lo, y1)]
    };
    BuildingRecord {
        id: "b".to_string(),
        parent_id: None,
        is_part: false,
        has_parts: false,
        tier: SourceTier::Tier3GlobalBase,
        source: "test".to_string(),
        footprint: FootprintPolygon {
            exterior: square(800.0, 830.0),
            interiors: vec![square(810.0, 820.0)],
        },
        height_m: 12.0,
        min_height_m: 0.0,
        ground_elev_m: 0.0,
        skirt_depth_m: 0.0,
        num_floors: None,
        floor_height_m: 3.0,
        roof_shape: RoofShape::Flat,
        roof_height_m: 0.0,
        roof_direction_deg: None,
        roof_rgb: [128, 128, 128],
        facade_rgb: None,
        facade_style_id: 0,
        class: BuildingClass::Unknown,
        explicit_lod2: None,
    }
}

#[test]
fn trees_on_carriageways_approaches_decks_and_footprints_are_dropped() {
    let mut footpath = road();
    footpath.class = RoadClass::Pedestrian;
    footpath.width_m = 3.0;
    footpath.points = vec![at(0.0, 150.0), at(200.0, 150.0)];
    let roads = [road(), footpath];
    let tunnels = [portal()];
    let bridges = [deck()];
    let buildings = [block()];
    let obstacles = TreeObstacles {
        roads: &roads,
        tunnels: &tunnels,
        bridges: &bridges,
        buildings: &buildings,
    };
    let kept_ids = [
        // 3 m beyond the 4 m kerb, and a street tree 1 m behind it (kerb margin 0.5 m).
        tree(100.0, 7.0),
        tree(100.0, -7.0),
        tree(100.0, 5.0),
        // Park canopy on a footpath.
        tree(100.0, 150.0),
        // Beside the approach (half-width 6 + 1.5 margin), and inside the bored tunnel.
        tree(509.0, -30.0),
        tree(500.0, 30.0),
        // Beside the deck and in the block's courtyard.
        tree(100.0, 313.0),
        tree(815.0, 15.0),
    ];
    let mut trees = vec![
        tree(100.0, 0.0),
        tree(100.0, 4.3),
        tree(500.0, -30.0),
        tree(505.0, -59.0),
        tree(100.0, 305.0),
        tree(805.0, 5.0),
    ];
    trees.extend_from_slice(&kept_ids);

    let report = clear_trees_off_infrastructure(&mut trees, &obstacles);

    assert_eq!(
        report,
        TreeClearanceReport {
            on_road: 2,
            on_approach: 2,
            under_deck: 1,
            in_footprint: 1,
        }
    );
    assert_eq!(trees, kept_ids.to_vec());
}

#[test]
fn a_tree_on_both_a_road_and_an_approach_counts_once_as_road() {
    let mut r = road();
    r.points = vec![at(500.0, -60.0), at(500.0, 0.0)];
    let roads = [r];
    let tunnels = [portal()];
    let obstacles = TreeObstacles {
        roads: &roads,
        tunnels: &tunnels,
        ..TreeObstacles::default()
    };
    let mut trees = vec![tree(500.0, -30.0)];
    let report = clear_trees_off_infrastructure(&mut trees, &obstacles);
    assert!(trees.is_empty());
    assert_eq!((report.on_road, report.on_approach), (1, 0));
}

#[test]
fn diagonal_runway_excludes_overhanging_crowns_and_end_caps_without_clearing_the_bbox() {
    let b = at(200., 200.);
    let strip =
        crate::ExclusionPolygon::from_runway_segment("diagonal", (LON0, LAT0), (b.lon, b.lat), 10.)
            .unwrap();
    let clear = [tree(100., 130.), tree(100., 20.), tree(-5., -5.)];
    let mut trees = vec![
        tree(50., 50.),
        tree(100., 118.),
        tree(-2., -2.),
        tree(201., 201.),
    ];
    trees.extend(clear);
    strip.clear_tree_crowns(&mut trees);
    assert_eq!(trees, clear);
}
