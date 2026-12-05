use std::collections::BTreeMap;

use earth3d_core::GeoBbox;

use super::*;
use crate::bridges::osm::{Draft, Lay, drafts_from_osm};

const LAT0: f64 = 10.0;
const LON0: f64 = 5.0;
const SPAN_M: f64 = 600.0;

fn frame() -> LocalFrame {
    LocalFrame::new(LonLat {
        lon: LON0,
        lat: LAT0,
    })
}

fn bbox() -> GeoBbox {
    GeoBbox {
        min_lon: LON0 - 0.05,
        min_lat: LAT0 - 0.05,
        max_lon: LON0 + 0.05,
        max_lat: LAT0 + 0.05,
    }
}

fn way(id: i64, tags: &[(&str, &str)], pts: &[(f64, f64)]) -> OsmWay {
    let mut tags: BTreeMap<String, String> = tags
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect();
    tags.insert("bridge".to_string(), "yes".to_string());
    tags.insert("name".to_string(), "Junction".to_string());
    OsmWay {
        id,
        tags,
        nodes: (0..pts.len() as i64).map(|i| id * 1000 + i).collect(),
        geom: pts.iter().map(|&(e, n)| frame().to_lonlat(e, n)).collect(),
    }
}

/// Points from `from_m` to `to_m` east on a bow reaching `rise_m` north of the line between
/// the ends of the span, moved `side_m` north.
fn bow(rise_m: f64, side_m: f64, (from_m, to_m): (f64, f64)) -> Vec<(f64, f64)> {
    (0..=30)
        .map(|i| from_m + (to_m - from_m) * f64::from(i) / 30.0)
        .map(|e| {
            let t = e / SPAN_M;
            (e, 4.0 * rise_m * t * (1.0 - t) + side_m)
        })
        .collect()
}

fn motorway(id: i64, layer: &str, pts: &[(f64, f64)]) -> OsmWay {
    way(id, &[("highway", "motorway"), ("layer", layer)], pts)
}

/// Two carriageways leaving each other from a shared start: one bows north, one south.
fn fork() -> Vec<OsmWay> {
    vec![
        motorway(1, "2", &bow(30.0, 0.0, (0.0, SPAN_M))),
        motorway(2, "2", &bow(-15.0, -10.0, (0.0, SPAN_M))),
    ]
}

fn distance_to_way(p: LonLat, way: &OsmWay) -> f64 {
    let line: Vec<(f64, f64)> = way.geom.iter().map(|q| frame().to_xy(*q)).collect();
    dist_to_polyline(frame().to_xy(p), &line)
}

fn draft_of(drafts: &[Draft], way_id: i64) -> Option<&Draft> {
    drafts
        .iter()
        .find(|d| d.spec.carried_way_ids.contains(&way_id))
}

#[test]
fn carriageways_bending_apart_take_a_deck_each_along_their_own_line() {
    let ways = fork();
    let drafts = drafts_from_osm(&ways, bbox());
    assert_eq!(drafts.len(), 2, "one girder per carriageway");
    for way in &ways {
        let draft = draft_of(&drafts, way.id).expect("every carriageway is carried");
        assert_eq!(draft.spec.carried_way_ids, vec![way.id]);
        let Lay::Along(alignment) = &draft.lay else {
            panic!("the deck of way {} follows it, got {:?}", way.id, draft.lay);
        };
        let off = alignment.line.iter().map(|p| distance_to_way(*p, way));
        assert!(
            off.fold(0.0, f64::max) < 1.0,
            "the deck of way {} lies on it",
            way.id
        );
        assert_eq!(draft.spec.deck_layer, 2);
    }
}

#[test]
fn a_carriageway_crossing_a_longer_one_on_another_layer_takes_no_girder() {
    let mut ways = fork();
    ways.push(motorway(
        3,
        "1",
        &[(150.0, -20.0), (300.0, 20.0), (450.0, 60.0)],
    ));
    let drafts = drafts_from_osm(&ways, bbox());
    assert_eq!(drafts.len(), 2);
    assert!(
        draft_of(&drafts, 3).is_none(),
        "girders along a line do not stack, so the crossing way is left to the road layer"
    );
}

#[test]
fn a_carriageway_over_the_deck_of_another_structure_takes_no_girder() {
    let mut ways = fork();
    let mut street = way(
        10,
        &[("highway", "primary"), ("layer", "1")],
        &[(300.0, 5.0), (300.0, 60.0)],
    );
    street.tags.insert("name".to_string(), "Street".to_string());
    ways.push(street);
    let drafts = drafts_from_osm(&ways, bbox());
    assert!(
        draft_of(&drafts, 1).is_none(),
        "a girder there would meet the street's deck at its own height"
    );
    assert!(matches!(
        draft_of(&drafts, 2).map(|d| &d.lay),
        Some(Lay::Along(_))
    ));
    assert!(draft_of(&drafts, 10).is_some());
    assert_eq!(drafts.len(), 2);
}

#[test]
fn pieces_end_to_end_and_a_path_beside_them_share_one_course() {
    let north = bow(30.0, 0.0, (0.0, SPAN_M));
    let (first, second) = (north.get(..=15), north.get(15..));
    let ways = [
        motorway(1, "2", first.expect("half of the bow")),
        motorway(4, "2", second.expect("half of the bow")),
        motorway(2, "2", &bow(-15.0, -10.0, (0.0, SPAN_M))),
        way(5, &[("highway", "footway")], &bow(30.0, 7.0, (0.0, SPAN_M))),
        way(
            6,
            &[("highway", "motorway_link"), ("layer", "1")],
            &bow(30.0, -9.0, (0.0, SPAN_M)),
        ),
    ];
    let refs: Vec<&OsmWay> = ways.iter().collect();
    let found = courses(&refs, &frame());
    let ids = |c: &Course<'_>| {
        let mut ids: Vec<i64> = c.ways.iter().map(|w| w.id).collect();
        ids.sort_unstable();
        ids
    };
    assert_eq!(found.len(), 2);
    assert_eq!(
        found.first().map(ids),
        Some(vec![1, 4, 5]),
        "the ramp on another layer is not part of the cross-section"
    );
    assert_eq!(found.get(1).map(ids), Some(vec![2]));
    let widest = found.first().map(Course::width_m).unwrap_or(0.0);
    assert!(
        (widest - 14.0).abs() < 0.5,
        "carriageway and path side by side, got {widest}"
    );
}

#[test]
fn a_platform_outlined_beside_the_tracks_widens_their_deck() {
    let rail = |id: i64, pts: &[(f64, f64)]| way(id, &[("railway", "rail"), ("layer", "2")], pts);
    let mut outline = bow(30.0, 5.0, (200.0, 400.0));
    outline.extend(bow(30.0, 13.0, (200.0, 400.0)).into_iter().rev());
    outline.extend(outline.first().copied());
    let ways = [
        rail(1, &bow(30.0, 0.0, (0.0, SPAN_M))),
        rail(2, &bow(-15.0, -10.0, (0.0, SPAN_M))),
        way(3, &[("railway", "platform"), ("layer", "2")], &outline),
    ];
    let refs: Vec<&OsmWay> = ways.iter().collect();
    let found = courses(&refs, &frame());
    assert_eq!(found.len(), 2, "the platform is no course of its own");
    let first = found.first().expect("the longer track");
    assert!(first.ways.iter().any(|w| w.id == 3));
    assert!(
        (first.width_m() - 17.0).abs() < 1.0,
        "track and platform side by side, got {}",
        first.width_m()
    );
}

#[test]
fn a_way_looping_back_onto_itself_takes_no_girder() {
    let ring: Vec<(f64, f64)> = (0..=40)
        .map(|i| f64::from(i) / 40.0 * 1.9 * std::f64::consts::PI)
        .map(|a| (30.0 * a.cos(), 30.0 * a.sin()))
        .collect();
    let ways = [motorway(1, "1", &ring)];
    let refs: Vec<&OsmWay> = ways.iter().collect();
    assert!(courses(&refs, &frame()).is_empty());
}
