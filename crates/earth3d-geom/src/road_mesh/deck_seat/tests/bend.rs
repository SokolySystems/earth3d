//! A viaduct that bends, ingested from its mapped way: the deck follows the way and carries it.

use std::collections::BTreeMap;

use earth3d_core::{BridgeSpec, BridgeStyle, GeoBbox, LonLat, RoadSegment, geodetic_to_enu};
use earth3d_ingest::{OsmWay, bridges_from_osm};

use super::{LAT0, LON0, at, carriageway};
use crate::bridge_mesh::{BRIDGE_DECK_ALPHA, BRIDGE_STRUCT_ALPHA, generate_bridges_mesh};
use crate::road_mesh::deck_seat::{
    DECK_MATCH_SLACK_M, Deck, seat_roads_on_decks, structures_decked_without,
};

const WAY_ID: i64 = 7;
const SPAN_M: f64 = 700.0;
/// Distance the viaduct swings off the line between its ends.
const RISE_M: f64 = 80.0;
const ORIGIN: (f64, f64, f64) = (LON0, LAT0, 0.0);

fn way_points() -> Vec<LonLat> {
    (0..=40)
        .map(|i| {
            let t = f64::from(i) / 40.0;
            at(SPAN_M * t, 4.0 * RISE_M * t * (1.0 - t))
        })
        .collect()
}

fn viaduct() -> BridgeSpec {
    structure_carrying("primary")
}

/// The structure ingested from one bending way of class `highway`.
fn structure_carrying(highway: &str) -> BridgeSpec {
    let geom = way_points();
    let tags = [("highway", highway), ("bridge", "yes"), ("name", "Bend")];
    let way = OsmWay {
        id: WAY_ID,
        tags: tags
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect::<BTreeMap<_, _>>(),
        nodes: (0..geom.len() as i64).collect(),
        geom,
    };
    let bbox = GeoBbox {
        min_lon: LON0 - 0.05,
        min_lat: LAT0 - 0.05,
        max_lon: LON0 + 0.05,
        max_lat: LAT0 + 0.05,
    };
    let mut bridges = bridges_from_osm(&[way], bbox, None);
    assert_eq!(bridges.len(), 1, "{bridges:?}");
    bridges.pop().expect("one bridge")
}

fn roadway() -> RoadSegment {
    let mut road = carriageway("bend", 0.0, (2, 0), WAY_ID);
    road.points = way_points();
    road.elev_m = vec![3.0; road.points.len()];
    road
}

#[test]
fn the_roadway_of_a_bending_viaduct_rides_its_deck() {
    rides_its_deck(&viaduct());
}

#[test]
fn the_ramp_of_a_bending_ramp_structure_rides_its_deck() {
    rides_its_deck(&structure_carrying("motorway_link"));
}

#[test]
fn a_structure_is_decked_without_only_where_a_piece_of_its_ways_rides_a_deck() {
    let girder = viaduct();
    let ids =
        |roads: &[RoadSegment]| structures_decked_without(roads, core::slice::from_ref(&girder));
    let loose = roadway();
    assert!(ids(core::slice::from_ref(&loose)).is_empty());
    assert!(ids(&[]).is_empty());
    let (seated, _) = seat_roads_on_decks(vec![loose], core::slice::from_ref(&girder));
    assert!(ids(&seated).contains(&girder.id));
    let mut other = seated;
    for road in &mut other {
        road.osm_way_id = Some(WAY_ID + 1);
    }
    assert!(ids(&other).is_empty());
}

fn rides_its_deck(br: &BridgeSpec) {
    assert_eq!(br.style, BridgeStyle::Beam);
    assert_eq!(br.carried_way_ids, vec![WAY_ID]);
    let deck = Deck::new(br).expect("deck");
    let reach = f64::from(br.deck_width_m) * 0.5 + DECK_MATCH_SLACK_M;
    for p in way_points() {
        let (off, _) = deck.locate(p).expect("located");
        assert!(off <= reach, "way vertex {off} m from the deck line");
    }
    let (roads, seated) = seat_roads_on_decks(vec![roadway()], core::slice::from_ref(br));
    assert_eq!(seated, 1);
    let road = roads.first().expect("road");
    assert!(road.on_structure);
    for (p, h) in road.points.iter().zip(&road.elev_m) {
        let (off, frac) = deck.locate(*p).expect("located");
        assert!(off < 1.0, "seated vertex {off} m off the deck line");
        let surface = deck.surface_m(road.level, frac).expect("surface");
        assert!((h - surface).abs() < 0.05, "{h} vs {surface}");
    }
}

/// East and north metres of a mesh vertex or coordinate in the frame the mesh is built in.
fn plan_of(p: LonLat) -> (f64, f64) {
    let enu = geodetic_to_enu(p.lon, p.lat, 0.0, ORIGIN);
    (enu[0], enu[1])
}

fn off_line(line: &[(f64, f64)], q: (f64, f64)) -> f64 {
    line.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = (((q.0 - a.0) * dx + (q.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (q.0 - a.0 - dx * t).hypot(q.1 - a.1 - dy * t)
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn deck_parapets_and_piers_follow_the_bend() {
    let mut br = viaduct();
    // Level ground far below the deck's clearance selects the terrain-following deck on piers.
    br.ground_profile_m = vec![3.0; 36];
    let mesh = generate_bridges_mesh(core::slice::from_ref(&br), ORIGIN);
    let way: Vec<(f64, f64)> = way_points().into_iter().map(plan_of).collect();
    let half = f64::from(br.deck_width_m) * 0.5;
    let apex_north = plan_of(at(SPAN_M * 0.5, RISE_M)).1;
    for alpha in [BRIDGE_DECK_ALPHA, BRIDGE_STRUCT_ALPHA] {
        let plan: Vec<(f64, f64)> = mesh
            .positions
            .iter()
            .zip(&mesh.colors)
            .filter(|(_, c)| c[3] == alpha)
            .map(|(p, _)| (f64::from(p[0]), -f64::from(p[2])))
            .collect();
        assert!(!plan.is_empty());
        for q in &plan {
            let off = off_line(&way, *q);
            assert!(off <= half + 1.0, "vertex {off} m from the carriageway");
        }
        // The line between the ends runs `RISE_M` south of the apex.
        let north = plan.iter().map(|q| q.1).fold(f64::NEG_INFINITY, f64::max);
        assert!(north > apex_north - 1.0, "reaches {north} of {apex_north}");
    }
}
