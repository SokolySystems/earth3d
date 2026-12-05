use earth3d_core::{GeoBbox, LonLat, TunnelStyle};

use super::*;
use crate::tunnels::chains::Carriage;

const LAT0: f64 = 10.0;
const LON0: f64 = 5.0;

fn bbox() -> GeoBbox {
    GeoBbox {
        min_lon: LON0 - 0.05,
        min_lat: LAT0 - 0.05,
        max_lon: LON0 + 0.05,
        max_lat: LAT0 + 0.05,
    }
}

fn at(east_m: f64, north_m: f64) -> LonLat {
    LonLat {
        lon: LON0 + east_m / (111_320.0 * LAT0.to_radians().cos()),
        lat: LAT0 + north_m / 110_574.0,
    }
}

fn road(pts: &[(f64, f64)], carriage: Carriage) -> TunnelWay {
    TunnelWay {
        points: pts.iter().map(|&(e, n)| at(e, n)).collect(),
        carriage,
        lanes: Some(2.0),
        width_m: None,
    }
}

#[test]
fn split_chain_gets_portals_only_at_its_two_ends() {
    let ways = [
        road(&[(0.0, 0.0), (300.0, 0.0)], Carriage::Motorway),
        road(&[(300.0, 0.0), (700.0, 0.0)], Carriage::Motorway),
    ];
    let portals = portals_from_ways(&ways, bbox(), None);
    assert_eq!(portals.len(), 2, "{portals:?}");
    let headings: Vec<f32> = portals.iter().map(|p| p.heading_deg).collect();
    assert!(
        headings.iter().any(|h| (h - 90.0).abs() < 1.0),
        "{headings:?}"
    );
    assert!(
        headings.iter().any(|h| (h - 270.0).abs() < 1.0),
        "{headings:?}"
    );
    assert!(
        portals
            .iter()
            .all(|p| p.style == TunnelStyle::RiverTunnelPortal)
    );
}

#[test]
fn parallel_one_way_bores_merge_into_one_twin_portal() {
    let ways = [
        road(&[(0.0, -9.0), (500.0, -9.0)], Carriage::Motorway),
        road(&[(500.0, 9.0), (0.0, 9.0)], Carriage::Motorway),
    ];
    let portals = portals_from_ways(&ways, bbox(), None);
    assert_eq!(portals.len(), 2, "one twin portal per end: {portals:?}");
    assert!(portals.iter().all(|p| p.bore_count == 2));
    assert!(portals.iter().all(|p| p.width_m > 20.0));
}

#[test]
fn short_local_underpass_is_an_urban_portal_and_stubs_are_dropped() {
    let ways = [
        road(&[(0.0, 0.0), (120.0, 0.0)], Carriage::Local),
        road(&[(0.0, 500.0), (20.0, 500.0)], Carriage::Local),
    ];
    let portals = portals_from_ways(&ways, bbox(), None);
    assert_eq!(portals.len(), 2);
    assert!(
        portals
            .iter()
            .all(|p| p.style == TunnelStyle::UrbanUnderpass)
    );
}

#[test]
fn no_input_features_means_no_portals() {
    assert!(portals_from_ways(&[], bbox(), None).is_empty());
}

#[test]
fn portals_outside_the_bbox_are_dropped() {
    let ways = [road(&[(9000.0, 0.0), (9500.0, 0.0)], Carriage::Motorway)];
    assert!(portals_from_ways(&ways, bbox(), None).is_empty());
}

fn ground(pts: &[(f64, f64)]) -> earth3d_core::RoadSegment {
    earth3d_core::RoadSegment {
        id: "g".to_string(),
        class: earth3d_core::RoadClass::Local,
        width_m: 10.0,
        v_start_m: 0.0,
        is_bridge: false,
        is_oneway: false,
        half_width_m: Vec::new(),
        points: pts.iter().map(|&(e, n)| at(e, n)).collect(),
        elev_m: Vec::new(),
    }
}

#[test]
fn approach_stops_before_a_crossing_street_and_is_capped() {
    let ways = [road(&[(0.0, 0.0), (500.0, 0.0)], Carriage::Motorway)];
    let mut portals = portals_from_ways(&ways, bbox(), None);
    let west = portals
        .iter()
        .position(|p| (p.heading_deg - 90.0).abs() < 1.0)
        .expect("west portal");
    assert!(portals[west].approach_len_m <= 60.0);
    let cross = ground(&[(-30.0, -80.0), (-30.0, 80.0)]);
    let own = ground(&[(-200.0, 0.0), (0.0, 0.0)]);
    trim_approaches(&mut portals, &[cross, own]);
    let len = portals[west].approach_len_m;
    assert!((15.0..=25.0).contains(&len), "{len}");
}
