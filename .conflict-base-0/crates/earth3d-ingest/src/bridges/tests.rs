use std::collections::BTreeMap;

use earth3d_core::{BridgeStyle, GeoBbox, LonLat};

use super::*;

mod coinciding;
mod contiguity;
mod input_order;
mod typed_extent;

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

/// East/north metres from the fixture origin to a coordinate.
fn at(east_m: f64, north_m: f64) -> LonLat {
    LonLat {
        lon: LON0 + east_m / (111_320.0 * LAT0.to_radians().cos()),
        lat: LAT0 + north_m / 110_574.0,
    }
}

fn way(id: i64, tags: &[(&str, &str)], pts: &[(f64, f64)]) -> OsmWay {
    OsmWay {
        id,
        tags: tags
            .iter()
            .map(|&(k, v)| (k.to_string(), v.to_string()))
            .collect::<BTreeMap<_, _>>(),
        nodes: (0..pts.len() as i64).map(|i| id * 1000 + i).collect(),
        geom: pts.iter().map(|&(e, n)| at(e, n)).collect(),
    }
}

fn deck(id: i64, north_m: f64, len_m: f64, extra: &[(&str, &str)]) -> OsmWay {
    let mut tags = vec![("highway", "primary"), ("bridge", "yes"), ("name", "Span")];
    tags.extend_from_slice(extra);
    way(
        id,
        &tags,
        &[(0.0, north_m), (len_m * 0.5, north_m), (len_m, north_m)],
    )
}

fn pylon(id: i64, east_m: f64, extra: &[(&str, &str)]) -> OsmWay {
    let mut tags = vec![("bridge:support", "pylon"), ("height", "90")];
    tags.extend_from_slice(extra);
    let c = (east_m, 0.0);
    way(
        id,
        &tags,
        &[
            (c.0 - 8.0, c.1 - 8.0),
            (c.0 + 8.0, c.1 - 8.0),
            (c.0 + 8.0, c.1 + 8.0),
            (c.0 - 8.0, c.1 + 8.0),
            (c.0 - 8.0, c.1 - 8.0),
        ],
    )
}

fn outline(id: i64, structure: &str, len_m: f64) -> OsmWay {
    way(
        id,
        &[("man_made", "bridge"), ("bridge:structure", structure)],
        &[
            (-5.0, -14.0),
            (len_m + 5.0, -14.0),
            (len_m + 5.0, 14.0),
            (-5.0, 14.0),
            (-5.0, -14.0),
        ],
    )
}

fn one(ways: &[OsmWay]) -> BridgeSpec {
    let bridges = bridges_from_osm(ways, bbox(), None);
    assert_eq!(bridges.len(), 1, "{bridges:?}");
    bridges.into_iter().next().expect("one bridge")
}

#[test]
fn parallel_carriageways_and_outline_merge_into_one_suspension_bridge() {
    let ways = [
        deck(1, -6.0, 1000.0, &[]),
        deck(2, 6.0, 1000.0, &[]),
        outline(3, "suspension", 1000.0),
        pylon(4, 250.0, &[("material", "steel")]),
        pylon(5, 750.0, &[("material", "steel")]),
    ];
    let b = one(&ways);
    assert_eq!(b.style, BridgeStyle::SteelSuspension);
    assert_eq!(b.tower_coords.len(), 2);
    assert!((b.tower_height_m - 90.0).abs() < 1e-3);
    assert!(
        b.deck_width_m > 18.0,
        "two carriageways span {}",
        b.deck_width_m
    );
    let frac = &b.tower_fractions;
    assert!(
        (frac[0] - 0.25).abs() < 0.03 && (frac[1] - 0.75).abs() < 0.03,
        "{frac:?}"
    );
}

#[test]
fn stone_pylons_select_masonry_towers() {
    let ways = [
        deck(1, 0.0, 800.0, &[]),
        pylon(4, 200.0, &[("material", "stone")]),
        pylon(5, 600.0, &[("material", "stone")]),
    ];
    assert_eq!(one(&ways).style, BridgeStyle::MasonrySuspension);
}

#[test]
fn suspension_tag_with_a_single_pylon_is_cable_stayed() {
    let ways = [
        deck(1, 0.0, 400.0, &[("bridge:structure", "suspension")]),
        pylon(4, 150.0, &[]),
    ];
    let b = one(&ways);
    assert_eq!(b.style, BridgeStyle::CableStayed);
    assert_eq!(b.tower_coords.len(), 1);
}

#[test]
fn untagged_beam_bridge_has_no_towers_and_a_concrete_default() {
    let b = one(&[deck(1, 0.0, 120.0, &[("bridge", "viaduct")])]);
    assert_eq!(b.style, BridgeStyle::Beam);
    assert!(b.tower_coords.is_empty());
}

#[test]
fn boardwalks_floating_and_joint_length_crossings_are_dropped() {
    let ways = [
        deck(1, 0.0, 300.0, &[("bridge", "boardwalk")]),
        deck(2, 100.0, 4.0, &[]),
        outline(3, "floating", 200.0),
    ];
    assert!(bridges_from_osm(&ways, bbox(), None).is_empty());
}

#[test]
fn separate_unnamed_bridges_are_not_merged() {
    let mut a = deck(1, 0.0, 200.0, &[]);
    let mut b = deck(2, 300.0, 200.0, &[]);
    a.tags.remove("name");
    b.tags.remove("name");
    assert_eq!(bridges_from_osm(&[a, b], bbox(), None).len(), 2);
}

#[test]
fn no_input_features_means_no_bridges() {
    assert!(bridges_from_osm(&[], bbox(), None).is_empty());
}

#[test]
fn every_spec_traces_to_an_input_way() {
    let ways = [
        deck(11, 0.0, 500.0, &[]),
        deck(12, 600.0, 300.0, &[("name", "Other")]),
    ];
    let ids: Vec<String> = ways
        .iter()
        .map(|w| format!("osm-bridge-{}", w.id))
        .collect();
    for spec in bridges_from_osm(&ways, bbox(), None) {
        assert!(ids.contains(&spec.id), "{}", spec.id);
    }
}

/// Coordinates typed into the ingest sources would be a landmark table; lat/lon-magnitude decimals
/// must not appear in non-test code of the bridge and tunnel builders.
#[test]
fn builders_contain_no_coordinate_literals() {
    let sources = [
        include_str!("../bridges.rs"),
        include_str!("axis.rs"),
        include_str!("cluster.rs"),
        include_str!("generic.rs"),
        include_str!("osm.rs"),
        include_str!("osm/alignment.rs"),
        include_str!("osm/assemble.rs"),
        include_str!("typology.rs"),
        include_str!("../tunnels.rs"),
        include_str!("../tunnels/chains.rs"),
        include_str!("../tunnels/sources.rs"),
    ];
    for src in sources {
        for tok in src.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
            let decimals = tok.split_once('.').map_or(0, |(_, d)| d.len());
            if let Ok(v) = tok.parse::<f64>()
                && decimals >= 3
                && (10.0..=180.0).contains(&v.abs())
            {
                panic!("coordinate-like literal {tok} in a bridge/tunnel builder");
            }
        }
    }
}

#[test]
fn same_named_ramp_at_a_bend_joins_the_main_span_into_one_bridge() {
    let main = way(
        1,
        &[("highway", "primary"), ("bridge", "yes"), ("name", "Span")],
        &[(0.0, 0.0), (400.0, 0.0), (800.0, 0.0)],
    );
    let ramp = way(
        2,
        &[("highway", "primary"), ("bridge", "yes"), ("name", "Span")],
        &[(820.0, 10.0), (850.0, 50.0), (880.0, 90.0)],
    );
    let bridges = bridges_from_osm(&[main, ramp], bbox(), None);
    assert_eq!(bridges.len(), 1, "{bridges:?}");
}

#[test]
fn deck_width_covers_every_carried_way_not_a_fixed_cap() {
    let ways: Vec<OsmWay> = [-18.0, -6.0, 6.0, 18.0]
        .iter()
        .enumerate()
        .map(|(i, &n)| deck(10 + i as i64, n, 600.0, &[("highway", "motorway")]))
        .collect();
    let b = one(&ways);
    assert!(b.deck_width_m > 40.0, "{}", b.deck_width_m);
}

#[test]
fn link_ramps_do_not_widen_the_deck() {
    let mut ways = vec![deck(1, 0.0, 600.0, &[]), deck(2, 12.0, 600.0, &[])];
    ways.push(deck(3, 40.0, 600.0, &[("highway", "motorway_link")]));
    let b = one(&ways);
    assert!(
        (15.0..=35.0).contains(&b.deck_width_m),
        "{}",
        b.deck_width_m
    );
}

fn pier(id: i64, east_m: f64) -> OsmWay {
    let c = (east_m, 3.0);
    way(
        id,
        &[("bridge:support", "pier"), ("building", "yes")],
        &[
            (c.0 - 6.0, c.1 - 6.0),
            (c.0 + 6.0, c.1 - 6.0),
            (c.0 + 6.0, c.1 + 6.0),
            (c.0 - 6.0, c.1 + 6.0),
            (c.0 - 6.0, c.1 - 6.0),
        ],
    )
}

#[test]
fn unmapped_pylon_is_placed_where_the_long_span_meets_the_short_ones() {
    let ways = [
        deck(1, 0.0, 700.0, &[("bridge:structure", "cable-stayed")]),
        pier(2, 450.0),
        pier(3, 542.0),
        pier(4, 616.0),
    ];
    let b = one(&ways);
    assert_eq!(b.style, BridgeStyle::CableStayed);
    assert_eq!(b.tower_coords.len(), 1, "{:?}", b.tower_coords);
    let f = b.tower_fractions.first().copied().unwrap_or(0.0);
    assert!((f - 450.0 / 700.0).abs() < 0.03, "{f}");
}

#[test]
fn evenly_spaced_piers_do_not_invent_a_pylon() {
    let ways = [
        deck(1, 0.0, 700.0, &[("bridge:structure", "cable-stayed")]),
        pier(2, 175.0),
        pier(3, 350.0),
        pier(4, 525.0),
    ];
    let b = one(&ways);
    assert!(b.tower_coords.is_empty(), "{:?}", b.tower_coords);
}

#[test]
fn a_long_span_between_two_piers_is_symmetric_and_gets_no_single_pylon() {
    let ways = [
        deck(1, 0.0, 700.0, &[("bridge:structure", "cable-stayed")]),
        pier(2, 100.0),
        pier(3, 600.0),
    ];
    let b = one(&ways);
    assert!(b.tower_coords.is_empty(), "{:?}", b.tower_coords);
}

#[test]
fn pylon_goes_at_the_short_span_end_of_an_interior_long_span() {
    let ways = [
        deck(1, 0.0, 714.0, &[("bridge:structure", "suspension")]),
        pier(2, 175.0),
        pier(3, 455.0),
        pier(4, 560.0),
        pier(5, 625.0),
    ];
    let b = one(&ways);
    assert_eq!(b.style, BridgeStyle::CableStayed);
    let f = b.tower_fractions.first().copied().unwrap_or(0.0);
    assert!((f - 455.0 / 714.0).abs() < 0.03, "{f}");
    // A lone pylon over a 280 m main span stands about half that span tall, not a share of the
    // whole structure with its approaches.
    assert!(
        (130.0..=145.0).contains(&b.tower_height_m),
        "pylon {} m",
        b.tower_height_m
    );
}

#[test]
fn tagged_pylon_height_and_base_elevation_win_over_the_span_rule() {
    let ways = [
        deck(1, 0.0, 714.0, &[("bridge:structure", "cable-stayed")]),
        pylon(2, 455.0, &[("height", "120"), ("ele", "5")]),
        pier(3, 175.0),
    ];
    let b = one(&ways);
    assert_eq!(b.style, BridgeStyle::CableStayed);
    assert!(
        (b.tower_height_m - 125.0).abs() < 1e-3,
        "{}",
        b.tower_height_m
    );
}

/// Upper level of two carriageways at `layer` 2 with a lower roadway `lower` beneath.
fn two_levels(lower: OsmWay) -> Vec<OsmWay> {
    vec![
        deck(1, -6.0, 1000.0, &[("layer", "2")]),
        deck(2, 6.0, 1000.0, &[("layer", "2")]),
        lower,
        outline(4, "suspension", 1000.0),
        pylon(5, 250.0, &[]),
        pylon(6, 750.0, &[]),
    ]
}

#[test]
fn a_roadway_under_the_span_on_a_lower_layer_is_a_lower_deck() {
    let b = one(&two_levels(deck(3, 0.0, 1000.0, &[("layer", "1")])));
    let lower = b.lower_decks.first().copied().expect("lower deck");
    assert!((lower.drop_m - 7.0).abs() < 1e-3, "{lower:?}");
    let ele = |e: &'static str| [("layer", "1"), ("ele", e)];
    let mut ways = two_levels(deck(3, 0.0, 1000.0, &ele("52")));
    for w in ways.iter_mut().take(2) {
        w.tags.insert("ele".to_string(), "60".to_string());
    }
    let lower = one(&ways).lower_decks.first().copied().expect("lower deck");
    assert!(
        (lower.drop_m - 8.0).abs() < 1e-3,
        "ele difference {lower:?}"
    );
}

#[test]
fn single_level_ramps_and_raised_walkways_make_no_lower_deck() {
    let same_layer = one(&two_levels(deck(3, 0.0, 1000.0, &[("layer", "2")])));
    assert!(
        same_layer.lower_decks.is_empty(),
        "{:?}",
        same_layer.lower_decks
    );
    let ramp = way(
        3,
        &[
            ("highway", "primary"),
            ("bridge", "yes"),
            ("name", "Span"),
            ("layer", "1"),
        ],
        &[(850.0, 0.0), (1000.0, 0.0)],
    );
    let ramp_only = one(&two_levels(ramp));
    assert!(
        ramp_only.lower_decks.is_empty(),
        "{:?}",
        ramp_only.lower_decks
    );
    let walkway = [
        deck(1, 0.0, 1000.0, &[("layer", "1")]),
        deck(2, 0.0, 1000.0, &[("layer", "2"), ("highway", "footway")]),
        outline(3, "suspension", 1000.0),
        pylon(4, 250.0, &[]),
        pylon(5, 750.0, &[]),
    ];
    let raised = one(&walkway);
    assert!(raised.lower_decks.is_empty(), "{:?}", raised.lower_decks);
}

#[test]
fn levels_side_by_side_are_not_stacked() {
    let beside = deck(3, 22.0, 1000.0, &[("layer", "1")]);
    let ways = two_levels(beside);
    let bridges = bridges_from_osm(&ways, bbox(), None);
    assert!(
        bridges.iter().all(|b| b.lower_decks.is_empty()),
        "{bridges:?}"
    );
}

#[test]
fn stacked_decks_named_by_level_are_one_bridge_on_shared_towers() {
    let ways = [
        deck(
            1,
            0.0,
            1000.0,
            &[("name", "Test Bridge Upper Level"), ("layer", "2")],
        ),
        deck(
            2,
            1.0,
            1000.0,
            &[("name", "Test Bridge Lower Level"), ("layer", "1")],
        ),
        outline(3, "suspension", 1000.0),
        pylon(4, 250.0, &[("material", "steel")]),
        pylon(5, 750.0, &[("material", "steel")]),
    ];
    let b = one(&ways);
    assert_eq!(b.style, BridgeStyle::SteelSuspension);
    assert_eq!(b.tower_coords.len(), 2);
    let lower = b
        .lower_decks
        .first()
        .copied()
        .expect("stacked levels give a lower deck");
    assert!((lower.drop_m - 7.0).abs() < 1e-3, "{lower:?}");
    assert!(
        lower.width_m <= b.deck_width_m,
        "{lower:?} vs {}",
        b.deck_width_m
    );
    assert_eq!(b.deck_levels, 2);
    assert_eq!((b.deck_layer, lower.layer), (2, 1));
    assert_eq!(
        b.carried_way_ids,
        vec![1, 2],
        "outline and pylons carry nothing"
    );
    assert!((b.deck_drop_for_level(1) - 7.0).abs() < 1e-3);
    assert!(b.deck_drop_for_level(2).abs() < 1e-6 && b.deck_drop_for_level(5).abs() < 1e-6);
}

#[test]
fn bent_approaches_do_not_widen_a_double_deck_structure() {
    use super::cluster::central_width_m;
    let line = |north: f64| -> Vec<(f64, f64)> {
        (0..=100).map(|i| (f64::from(i) * 10.0, north)).collect()
    };
    let mut points = line(0.0);
    points.extend(line(24.0));
    // An approach that swings 200 m off-axis within the last 10% of the span.
    points.extend((0..=10).map(|i| (1000.0 + f64::from(i) * 5.0, 20.0 * f64::from(i))));
    let w = central_width_m(&points);
    assert!((20.0..=60.0).contains(&w), "width {w}");
}
