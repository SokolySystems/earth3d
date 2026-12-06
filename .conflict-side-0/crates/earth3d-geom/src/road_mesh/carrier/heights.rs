//! One deck surface for a group of chains: every carried ribbon and the slab under it read
//! the same heights, so two ways meeting or lying side by side cannot disagree.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use super::chain::{Chain, node_key};
use super::group::Link;
use crate::bridge_mesh::generic::{MAX_GRADE, clearance_level_m};
use crate::road_mesh::viewer_ground_m;

/// Crossfall allowed between ways lying side by side on the deck.
const LATERAL_GRADE: f32 = 0.01;
/// Links this short join the same node of the road graph.
const NODE_M: f32 = 0.2;
/// Depth of a deck end under the bank it leaves at. The ground ribbon arriving there is drawn
/// on the viewer's own terrain, which need not match the DEM sample taken here, and the viewer
/// lifts a seated ribbon onto that terrain wherever the deck lies under it: an end below the
/// bank leaves the ribbon end on the same ground as the ribbon it continues, without a step.
const EXIT_SINK_M: f32 = 0.5;
/// Share of a chain's length at each end that is approach, not the obstacle to clear.
const APPROACH_SHARE: f64 = 0.1;

pub(super) struct Solved {
    /// Deck surface per chain vertex, in the order of the group.
    pub surfaces: Vec<Vec<f32>>,
    /// `(chain, vertex)` of the ends where a way leaves the deck.
    pub exits: Vec<(usize, usize)>,
}

fn ends(chain: &Chain) -> [usize; 2] {
    [0, chain.points.len().saturating_sub(1)]
}

/// Ends that no other chain of the group continues from; all ends when the group is a ring.
fn exits_of(group: &[&Chain], links: &[Link]) -> Vec<(usize, usize)> {
    let joined: HashSet<(usize, usize)> = links
        .iter()
        .filter(|l| l.dist_m <= NODE_M)
        .flat_map(|l| [l.a, l.b])
        .collect();
    let all = || {
        group
            .iter()
            .enumerate()
            .flat_map(|(m, c)| ends(c).map(|v| (m, v)))
    };
    let open: Vec<(usize, usize)> = all().filter(|e| !joined.contains(e)).collect();
    if open.is_empty() {
        all().collect()
    } else {
        open
    }
}

/// Where a vertex is held: on a structure seated there, or on the bank at the terrain the
/// ground ribbon arriving there runs on.
#[derive(Clone, Copy, PartialEq)]
enum Hold {
    Structure,
    Bank,
}

type Anchor = ((usize, usize), f32, Hold);

fn anchors_of(
    group: &[&Chain],
    exits: &[(usize, usize)],
    seated: &HashMap<(i64, i64), f32>,
) -> Vec<Anchor> {
    let mut anchors = Vec::new();
    for (m, chain) in group.iter().enumerate() {
        for v in ends(chain) {
            let Some((p, g)) = chain.points.get(v).zip(chain.ground_m.get(v)) else {
                continue;
            };
            match seated.get(&node_key(*p)) {
                Some(deck) => anchors.push(((m, v), *deck, Hold::Structure)),
                None if exits.contains(&(m, v)) => {
                    anchors.push(((m, v), viewer_ground_m(Some(*g)), Hold::Bank));
                }
                None => {}
            }
        }
    }
    anchors
}

/// Level the group holds over the terrain between its approaches.
fn level_of(group: &[&Chain], floor: f32) -> f32 {
    group
        .iter()
        .map(|chain| {
            let cum = chain.cumulative();
            let total = cum.last().copied().unwrap_or(0.0);
            let (lo, hi) = (APPROACH_SHARE * total, (1.0 - APPROACH_SHARE) * total);
            let interior = cum
                .iter()
                .zip(&chain.ground_m)
                .filter(|(s, _)| **s >= lo && **s <= hi)
                .map(|(_, g)| *g);
            clearance_level_m(interior, total as f32, floor)
        })
        .fold(floor, f32::max)
}

/// Lowest height reachable at every vertex by climbing from one of `sources`: [`MAX_GRADE`]
/// along a way, [`LATERAL_GRADE`] across to a neighbour, nothing across a shared node.
fn ramp_heights(
    group: &[&Chain],
    links: &[Link],
    sources: &[((usize, usize), f32)],
) -> Vec<Vec<Option<f32>>> {
    let mut offsets = Vec::with_capacity(group.len());
    let mut total = 0_usize;
    for chain in group {
        offsets.push(total);
        total += chain.points.len();
    }
    let id = |(m, v): (usize, usize)| offsets.get(m).map(|o| o + v);
    let mut edges: Vec<Vec<(usize, i64)>> = vec![Vec::new(); total];
    let mut connect = |a: Option<usize>, b: Option<usize>, climb_m: f32| {
        let (Some(a), Some(b)) = (a, b) else { return };
        let cost = (climb_m * 1000.0).round().max(0.0) as i64;
        if let Some(out) = edges.get_mut(a) {
            out.push((b, cost));
        }
        if let Some(out) = edges.get_mut(b) {
            out.push((a, cost));
        }
    };
    for (m, chain) in group.iter().enumerate() {
        for (v, pair) in chain.xy.windows(2).enumerate() {
            let [a, b] = pair else { continue };
            let len = (b.0 - a.0).hypot(b.1 - a.1) as f32;
            connect(id((m, v)), id((m, v + 1)), MAX_GRADE * len);
        }
    }
    for link in links {
        let climb = if link.dist_m <= NODE_M {
            0.0
        } else {
            LATERAL_GRADE * link.dist_m
        };
        connect(id(link.a), id(link.b), climb);
    }
    let mut best: Vec<Option<i64>> = vec![None; total];
    let mut heap = BinaryHeap::new();
    for (at, height) in sources {
        if let Some(node) = id(*at) {
            heap.push(Reverse(((height * 1000.0).round() as i64, node)));
        }
    }
    while let Some(Reverse((height, node))) = heap.pop() {
        let Some(slot) = best.get_mut(node) else {
            continue;
        };
        if slot.is_some_and(|known| known <= height) {
            continue;
        }
        *slot = Some(height);
        for (next, cost) in edges.get(node).map_or(&[][..], Vec::as_slice) {
            heap.push(Reverse((height + cost, *next)));
        }
    }
    group
        .iter()
        .zip(&offsets)
        .map(|(chain, o)| {
            (0..chain.points.len())
                .map(|v| {
                    best.get(o + v)
                        .copied()
                        .flatten()
                        .map(|h| h as f32 / 1000.0)
                })
                .collect()
        })
        .collect()
}

/// Deck surface of `group`: held at its anchors, climbing away from them no steeper than a
/// road may, level once it clears the terrain it crosses, and under the terrain only at an exit onto a
/// bank, by [`EXIT_SINK_M`]. Where that would leave a step at a structure the deck continues
/// from or runs `beside`, the structure wins: its height is a modelled surface, the bank's only
/// the terrain's.
pub(super) fn solve(
    group: &[&Chain],
    links: &[Link],
    seated: &HashMap<(i64, i64), f32>,
    beside: &[((usize, usize), f32)],
) -> Solved {
    let exits = exits_of(group, links);
    let mut anchors = anchors_of(group, &exits, seated);
    anchors.extend(beside.iter().map(|(at, h)| (*at, *h, Hold::Structure)));
    let floor = anchors
        .iter()
        .map(|(_, h, _)| *h)
        .fold(f32::NEG_INFINITY, f32::max);
    let level = level_of(group, floor);
    let climbing: Vec<_> = anchors.iter().map(|(at, h, _)| (*at, *h)).collect();
    // Descending from a structure is climbing in mirrored heights.
    let descending: Vec<_> = anchors
        .iter()
        .filter(|(_, _, hold)| *hold == Hold::Structure)
        .map(|(at, h, _)| (*at, -*h))
        .collect();
    let ceilings = ramp_heights(group, links, &climbing);
    let floors = ramp_heights(group, links, &descending);
    let sunk: HashSet<(usize, usize)> = anchors
        .iter()
        .filter(|(_, _, hold)| *hold == Hold::Bank)
        .map(|(at, _, _)| *at)
        .collect();
    let surfaces = group
        .iter()
        .enumerate()
        .zip(ceilings.iter().zip(&floors))
        .map(|((m, chain), (ceiling, floor))| {
            chain
                .ground_m
                .iter()
                .enumerate()
                .zip(ceiling.iter().zip(floor))
                .map(|((v, g), (up, down))| {
                    let solved = level
                        .min(up.unwrap_or(level))
                        .max(down.map_or(f32::NEG_INFINITY, |d| -d))
                        .max(viewer_ground_m(Some(*g)));
                    if sunk.contains(&(m, v)) {
                        solved - EXIT_SINK_M
                    } else {
                        solved
                    }
                })
                .collect()
        })
        .collect();
    Solved { surfaces, exits }
}
