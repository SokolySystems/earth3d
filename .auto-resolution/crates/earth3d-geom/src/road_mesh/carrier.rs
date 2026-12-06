//! Decks for bridge-flagged road pieces that no ingested structure carries. Every such piece is
//! on a bridge in the road graph, so the pieces crossing one obstacle together (carriageways,
//! cycle and foot ways alike) get one slab shaped by their ribbons and are seated on it.

mod chain;
mod group;
mod heights;
mod joint;
mod under;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use earth3d_core::{
    BridgeMaterial, BridgeSpec, BridgeStyle, DeckSlab, LonLat, RoadSegment, SlabLine, SlabMouth,
};

use self::chain::{Chain, build_chains, node_key};
pub(crate) use self::group::DECK_GAP_M;
use super::deck_seat::Deck;
use super::stations::densify;

/// Kerb and parapet room added outside the outermost carried ribbon.
pub(crate) const EDGE_MARGIN_M: f32 = 0.45;
/// Parapet-free room beyond the corner of a carried ribbon where it leaves the deck.
const MOUTH_SLACK_M: f32 = 0.3;
/// Vertices further than this from the longest carried way belong to a branch, not to the
/// cross-section the nominal deck width describes.
const CROSS_SECTION_REACH_M: f64 = 30.0;
const MAX_DECK_WIDTH_M: f32 = 80.0;

fn wants_carrier(road: &RoadSegment) -> bool {
    road.is_bridge
        && !road.on_structure
        && road.points.len() >= 2
        && road.elev_m.len() == road.points.len()
}

/// Deck heights of seated pieces at their end nodes: a carrier deck meeting one continues at
/// that structure's surface instead of dropping to the terrain.
fn seated_ends(roads: &[RoadSegment]) -> HashMap<(i64, i64), f32> {
    let mut ends = HashMap::new();
    for road in roads.iter().filter(|r| r.on_structure) {
        for (p, e) in [
            (road.points.first(), road.elev_m.first()),
            (road.points.last(), road.elev_m.last()),
        ] {
            if let (Some(p), Some(e)) = (p, e) {
                ends.insert(node_key(*p), *e);
            }
        }
    }
    ends
}

/// Width the single-axis consumers of a [`BridgeSpec`] see: twice the reach of the carried
/// ribbons from the longest way, branches excluded.
fn cross_section_width(spine: &Chain, members: &[&Chain]) -> f32 {
    let reach = members
        .iter()
        .flat_map(|c| c.xy.iter().map(move |p| (spine.distance_to(*p), c.width_m)))
        .filter(|(d, _)| *d <= CROSS_SECTION_REACH_M)
        .map(|(d, w)| d as f32 + 0.5 * w)
        .fold(0.5 * spine.width_m, f32::max);
    (2.0 * (reach + EDGE_MARGIN_M)).min(MAX_DECK_WIDTH_M)
}

fn slab_of(
    members: &[&Chain],
    surfaces: &[Vec<f32>],
    exits: &[(usize, usize)],
    abutting: Vec<Vec<LonLat>>,
) -> DeckSlab {
    let lines = members
        .iter()
        .zip(surfaces)
        .map(|(c, surface)| SlabLine {
            points: c.points.clone(),
            surface_m: surface.clone(),
            ground_m: c.ground_m.clone(),
            half_width_m: 0.5 * c.width_m,
        })
        .collect();
    let mouths = exits
        .iter()
        .filter_map(|(m, v)| {
            let chain = members.get(*m)?;
            Some(SlabMouth {
                at: *chain.points.get(*v)?,
                radius_m: 0.5 * chain.width_m + EDGE_MARGIN_M + MOUTH_SLACK_M,
            })
        })
        .collect();
    DeckSlab {
        lines,
        mouths,
        abutting,
    }
}

fn spec_of(members: &[&Chain], slab: DeckSlab) -> Option<BridgeSpec> {
    let spine = members
        .iter()
        .max_by(|a, b| a.length_m().total_cmp(&b.length_m()))?;
    let ground_profile_m = spine.ground_profile();
    let ends = (
        ground_profile_m.first().copied().unwrap_or(0.0),
        ground_profile_m.last().copied().unwrap_or(0.0),
    );
    let mut ways: Vec<i64> = members
        .iter()
        .flat_map(|c| c.ways.iter().copied())
        .collect();
    ways.sort_unstable();
    ways.dedup();
    Some(BridgeSpec {
        id: format!("carrier-{}", members.first()?.first_id),
        name: String::new(),
        style: BridgeStyle::Beam,
        material: BridgeMaterial::Concrete,
        centerline: spine.points.clone(),
        tower_coords: Vec::new(),
        anchorage_coords: Vec::new(),
        deck_width_m: cross_section_width(spine, members),
        deck_thickness_m: 1.0,
        deck_clearance_m: ends.0.max(ends.1),
        approach_elev_m: 0.5 * (ends.0 + ends.1),
        deck_levels: 1,
        deck_layer: i32::from(spine.level),
        lower_decks: Vec::new(),
        carried_way_ids: ways,
        has_central_promenade: false,
        cable_count: 0,
        tower_fractions: Vec::new(),
        tower_height_m: 0.0,
        tower_width_m: 0.0,
        cable_sag_m: 0.0,
        ground_profile_m,
        slab: Some(slab),
    })
}

/// Gives every bridge-flagged piece that is not seated on a structure a deck: pieces crossing
/// one obstacle side by side, end to end or through each other share one slab, whose surface is
/// solved once for the whole group, and are seated on it (`elev_m` becomes that surface and
/// `on_structure` is set). The slab leaves the banks at grade; where the group continues from
/// or runs along one of `bridges`, it takes that structure's deck height there and stops at
/// its outline instead of overlapping it. Pieces of a way that such a bridge names as carried
/// and that run along it are that bridge's roadway and get no deck here. A ground way crossing
/// under a deck too low to pass beneath is cut at the deck's edges.
///
/// Returns the roads and one deck per group.
#[must_use]
pub fn carrier_decks(
    mut roads: Vec<RoadSegment>,
    bridges: &[BridgeSpec],
) -> (Vec<RoadSegment>, Vec<BridgeSpec>) {
    let Some(origin) = roads
        .iter()
        .find(|r| wants_carrier(r))
        .and_then(|r| r.points.first().copied())
    else {
        return (roads, Vec::new());
    };
    for road in roads.iter_mut().filter(|r| wants_carrier(r)) {
        densify(road);
    }
    let structures: Vec<Deck<'_>> = bridges.iter().filter_map(Deck::new).collect();
    let mut chains = build_chains(&roads, origin, wants_carrier);
    chains.retain(|chain| !joint::belongs_to_structure(chain, &structures));
    let seated = seated_ends(&roads);
    let grouping = group::group_chains(&chains);
    let mut decks = Vec::new();
    let mut strips = Vec::new();
    for members in &grouping.groups {
        let group: Vec<&Chain> = members.iter().filter_map(|i| chains.get(*i)).collect();
        let links = grouping.links_within(members);
        let joints = joint::joints(&group, &structures);
        let solved = heights::solve(&group, &links, &seated, &joints.holds);
        for (chain, surface) in group.iter().zip(&solved.surfaces) {
            chain.seat(&mut roads, surface);
            strips.push(under::Strip::new(chain, surface));
        }
        let slab = slab_of(&group, &solved.surfaces, &solved.exits, joints.outlines);
        decks.extend(spec_of(&group, slab));
    }
    (under::hide_under_low_decks(roads, &strips, origin), decks)
}

/// Local metres east and north of `origin`.
pub(super) fn local_m(origin: LonLat, p: LonLat) -> (f64, f64) {
    (
        (p.lon - origin.lon) * 111_320.0 * origin.lat.to_radians().cos().max(0.05),
        (p.lat - origin.lat) * 110_574.0,
    )
}
