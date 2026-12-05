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
        oneway: false,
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
        lanes: earth3d_core::LaneLayout::default(),
        level: 0,
        osm_way_id: None,
        on_structure: false,
        half_width_m: Vec::new(),
        shared_edges: Vec::new(),
        points: pts.iter().map(|&(e, n)| at(e, n)).collect(),
        elev_m: Vec::new(),
    }
}

#[test]
fn approach_follows_the_carriageway_that_leaves_the_mouth() {
    let ways = [road(&[(0.0, 0.0), (500.0, 0.0)], Carriage::Motorway)];
    let mut portals = portals_from_ways(&ways, bbox(), None);
    let west = portals
        .iter()
        .position(|p| (p.heading_deg - 90.0).abs() < 1.0)
        .expect("west portal");
    // The carriageway leaves the mouth along the axis for 20 m, then bends away, cut into two
    // pieces where its lane count changes.
    let near = ground(&[(0.0, 0.0), (-20.0, 0.0)]);
    let far = ground(&[(-20.0, 0.0), (-70.0, 15.0)]);
    // A parallel street beside the cutting is not the tunnel's road.
    let beside = ground(&[(-80.0, 30.0), (0.0, 30.0)]);
    let mut straight = portals.clone();
    trim_approaches(
        &mut straight,
        &[ground(&[(0.0, 0.0), (-200.0, 0.0)]), beside.clone()],
    );
    assert!((straight[west].approach_len_m - 60.0).abs() < 1e-3);
    assert_eq!(
        straight[west].approach_legs().len(),
        1,
        "a straight road is one stretch"
    );

    trim_approaches(&mut portals, &[far, near, beside]);
    let p = &portals[west];
    assert!(
        (p.approach_len_m - 60.0).abs() < 0.1,
        "{}",
        p.approach_len_m
    );
    let frame = crate::local_frame::LocalFrame::new(at(0.0, 0.0));
    let path: Vec<(f64, f64)> = p.approach_path.iter().map(|q| frame.to_xy(*q)).collect();
    assert_eq!(path.len(), 3, "{path:?}");
    assert!(path[0].0.hypot(path[0].1) < 0.05, "starts in the mouth");
    assert!(
        (path[1].0 + 20.0).abs() < 2.1 && path[1].1.abs() < 0.5,
        "{path:?}"
    );
    // 40 m further along the bend, which climbs 15 m north over 50 m west.
    assert!(
        (path[2].1 - 11.5).abs() < 1.0 && path[2].0 < -55.0,
        "{path:?}"
    );
    let legs = p.approach_legs();
    assert_eq!(legs.len(), 2);
    assert!((legs[0].heading_deg - 90.0).abs() < 1.5, "{legs:?}");
    assert!((legs[1].heading_deg - 106.7).abs() < 1.5, "{legs:?}");
    assert!((legs.iter().map(|l| l.len_m).sum::<f32>() - p.approach_len_m).abs() < 0.2);
}

#[test]
fn a_portal_with_no_road_at_its_mouth_keeps_a_straight_approach() {
    let ways = [road(&[(0.0, 0.0), (500.0, 0.0)], Carriage::Motorway)];
    let mut portals = portals_from_ways(&ways, bbox(), None);
    // A street starting above the mouth and running on over the tunnel is not its road.
    trim_approaches(&mut portals, &[ground(&[(1.0, 0.0), (120.0, 2.0)])]);
    assert!(portals.iter().all(|p| p.approach_path.is_empty()));
    assert!(portals.iter().all(|p| p.approach_legs().len() == 1));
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

/// The four tunnel ways at the Manhattan end of the Queens–Midtown Tunnel, as mapped: every
/// lane is its own one-way way, two entering one tube and two leaving the other.
const QUEENS_MIDTOWN: &[u8] = br#"{"elements":[
  {"type":"way","id":813727586,"nodes":[1,2],"tags":{"highway":"motorway","lanes":"1","oneway":"yes","tunnel":"yes","layer":"-2"},
   "geometry":[{"lat":40.7456811,"lon":-73.9724756},{"lat":40.7472356,"lon":-73.9709446}]},
  {"type":"way","id":1287670367,"nodes":[3,4],"tags":{"highway":"motorway","lanes":"1","oneway":"yes","tunnel":"yes","layer":"-2"},
   "geometry":[{"lat":40.7456467,"lon":-73.9724392},{"lat":40.7472101,"lon":-73.9709009}]},
  {"type":"way","id":706015228,"nodes":[5,6],"tags":{"highway":"motorway","lanes":"1","oneway":"yes","tunnel":"yes","layer":"-2"},
   "geometry":[{"lat":40.7473123,"lon":-73.9711001},{"lat":40.7459742,"lon":-73.9731241}]},
  {"type":"way","id":1287670363,"nodes":[7,8],"tags":{"highway":"motorway","lanes":"1","oneway":"yes","tunnel":"yes","layer":"-2"},
   "geometry":[{"lat":40.7472887,"lon":-73.9710581},{"lat":40.7459379,"lon":-73.9731246}]}]}"#;

/// Only the street ends of the fixture ways lie inside; their far ends continue under the river.
fn manhattan_end() -> GeoBbox {
    GeoBbox {
        min_lon: -73.9760,
        min_lat: 40.7440,
        max_lon: -73.9718,
        max_lat: 40.7480,
    }
}

#[test]
fn lanes_mapped_as_separate_ways_share_the_tube_they_enter() {
    let osm = crate::osm_infra::parse_overpass_json(QUEENS_MIDTOWN, "t").expect("fixture");
    let ways = tunnel_ways_from_osm(&osm);
    assert!(ways.iter().all(|w| w.lanes == Some(1.0)));
    let portals = portals_from_ways(&ways, manhattan_end(), None);
    assert_eq!(portals.len(), 2, "an entry and an exit portal: {portals:?}");
    for p in &portals {
        assert_eq!((p.bore_count, p.bores.len()), (1, 1), "{p:?}");
        let bore = p.bores[0];
        assert!(
            bore.offset_m.abs() < 0.01,
            "a lone bore is centred: {bore:?}"
        );
        assert!(
            (7.0..11.0).contains(&bore.width_m),
            "one tube of two lanes, not two tubes: {bore:?}"
        );
        assert!((p.width_m - bore.width_m).abs() < 1e-3);
    }
}

#[test]
fn a_tube_arriving_from_both_sources_still_ends_in_a_portal() {
    let osm = crate::osm_infra::parse_overpass_json(QUEENS_MIDTOWN, "t").expect("fixture");
    let known: std::collections::HashSet<i64> = osm.iter().map(|w| w.id).collect();
    let duplicate = |w: &crate::osm_infra::OsmWay| crate::overture_roads::FlaggedPortion {
        id: format!("seg#{}", w.id),
        name: None,
        kind: PortionKind::Tunnel,
        class: earth3d_core::RoadClass::Motorway,
        overture_class: "motorway".to_string(),
        width_m: 3.6,
        lanes: Some(1),
        osm_way_ids: vec![w.id],
        level: -2,
        points: w.geom.clone(),
        elev_m: Vec::new(),
    };
    let mut portions: Vec<_> = osm.iter().map(duplicate).collect();
    let mut ways = tunnel_ways_from_osm(&osm);
    ways.extend(tunnel_ways_from_overture(portions.iter(), &known));
    assert_eq!(
        ways.len(),
        4,
        "segments of ways already fetched add nothing"
    );
    assert_eq!(portals_from_ways(&ways, manhattan_end(), None).len(), 2);
    // A tunnel OSM did not return is still taken from the segments.
    portions[0].osm_way_ids = vec![42];
    assert_eq!(tunnel_ways_from_overture(portions.iter(), &known).len(), 1);
}

#[test]
fn twin_tubes_get_a_bore_each_at_their_own_position() {
    // The Maastunnel in Rotterdam: two one-way tubes of two lanes each.
    let tube = |north_m: f64, reversed: bool| {
        let mut pts = vec![at(0.0, north_m), at(600.0, north_m)];
        if reversed {
            pts.reverse();
        }
        crate::osm_infra::OsmWay {
            id: 7_514_714 + i64::from(reversed),
            tags: [
                ("highway", "trunk"),
                ("lanes", "2"),
                ("oneway", "yes"),
                ("tunnel", "yes"),
                ("layer", "-1"),
            ]
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect(),
            nodes: vec![1, 2],
            geom: pts,
        }
    };
    // Tube centrelines 9 m apart leave under 2 m between the carriageway edges.
    let ways = tunnel_ways_from_osm(&[tube(-4.5, false), tube(4.5, true)]);
    let portals = portals_from_ways(&ways, bbox(), None);
    assert_eq!(portals.len(), 2);
    for p in &portals {
        assert_eq!(p.bore_count, 2);
        let mut offsets: Vec<f32> = p.bores.iter().map(|b| b.offset_m).collect();
        offsets.sort_by(f32::total_cmp);
        assert!(
            (offsets[0] + 4.5).abs() < 0.3 && (offsets[1] - 4.5).abs() < 0.3,
            "{offsets:?}"
        );
        assert!(
            p.bores.iter().all(|b| (7.6..=8.3).contains(&b.width_m)),
            "two 3.5 m lanes plus lining clearance: {:?}",
            p.bores
        );
    }
}
