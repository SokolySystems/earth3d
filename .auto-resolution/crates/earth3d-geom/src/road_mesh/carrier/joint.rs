//! Where a carrier deck runs along an ingested structure: the leftover ways of a crossing join
//! the structure that already carries the rest of it instead of building a second deck over it.

use earth3d_core::{LonLat, RoadClass};

use super::chain::Chain;
use crate::road_mesh::DECK_MATCH_SLACK_M;
use crate::road_mesh::deck_seat::Deck;

/// Ways meeting the structure's axis at less than this angle run along it.
const ALONGSIDE_COS: f64 = 0.866;
/// Projections this close to an end of the axis lie beyond the structure, not beside it.
const END_SHARE: f32 = 1e-3;

#[derive(Default)]
pub(super) struct Joints {
    /// `(chain, vertex)` held at the structure's deck surface beside it.
    pub holds: Vec<((usize, usize), f32)>,
    /// Outlines of the structure decks the group runs along.
    pub outlines: Vec<Vec<LonLat>>,
}

/// Whether ways of `chain` ride the deck of `deck`: the same OSM layer, or a path, whose
/// layer is mapped too loosely to tell.
fn same_level(chain: &Chain, deck: &Deck<'_>) -> bool {
    let level = i32::from(chain.level);
    chain.class == RoadClass::Pedestrian
        || deck.spec.deck_layer == level
        || deck.spec.lower_decks.iter().any(|d| d.layer == level)
}

/// Vertices of `group` lying beside or on a structure deck they run along, with that deck's
/// surface there, and the outlines of the decks concerned.
pub(super) fn joints(group: &[&Chain], decks: &[Deck<'_>]) -> Joints {
    let mut out = Joints::default();
    for deck in decks {
        let reach = f64::from(deck.spec.deck_width_m) * 0.5 + DECK_MATCH_SLACK_M;
        let mut touched = false;
        for (m, chain) in group.iter().enumerate() {
            if !same_level(chain, deck) {
                continue;
            }
            for (v, p) in chain.points.iter().enumerate() {
                if !deck.near(*p) {
                    continue;
                }
                let Some((dist, frac)) = deck.locate(*p) else {
                    continue;
                };
                let beside = dist <= reach && frac > END_SHARE && frac < 1.0 - END_SHARE;
                let (along, axis) = (chain.tangent(v), deck.direction(frac));
                let alongside = (along.0 * axis.0 + along.1 * axis.1).abs() >= ALONGSIDE_COS;
                if !(beside && alongside) {
                    continue;
                }
                if let Some(surface) = deck.surface_m(chain.level, frac) {
                    out.holds.push(((m, v), surface));
                    touched = true;
                }
            }
        }
        if touched {
            out.outlines.push(deck.outline());
        }
    }
    out
}

/// Whether `chain` is roadway of one of `decks`: the structure names one of its ways as
/// carried and the chain runs along it somewhere. Towers, cables, trusses and arches span a
/// straight axis their roadway may leave, and ramps peel off a girder deck; a deck built for
/// the leftover length would be a second structure for the same ways.
pub(super) fn belongs_to_structure(chain: &Chain, decks: &[Deck<'_>]) -> bool {
    decks
        .iter()
        .filter(|deck| {
            let named = &deck.spec.carried_way_ids;
            chain.ways.iter().any(|way| named.contains(way))
        })
        .any(|deck| {
            !joints(&[chain], std::slice::from_ref(deck))
                .holds
                .is_empty()
        })
}
