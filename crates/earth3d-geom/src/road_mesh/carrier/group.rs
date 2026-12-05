//! Which chains cross one obstacle together and therefore share a deck.

use std::collections::HashMap;

use earth3d_core::RoadClass;

use super::EDGE_MARGIN_M;
use super::chain::{Chain, node_key};

/// Ribbons whose edges come this close are on one structure: the gap is a median, a kerb
/// separation or a verge on the deck, not open air between two bridges.
pub(crate) const DECK_GAP_M: f32 = 5.0;
/// Chains meeting at less than this angle run alongside each other.
const ALONGSIDE_COS: f64 = 0.866;
const CELL_M: f64 = 16.0;
/// Vertices this close are the same node of the road graph.
const NODE_M: f64 = 0.2;

/// Two vertices of different chains on one deck that lie beside or on each other.
#[derive(Clone, Copy)]
pub(super) struct Link {
    /// `(chain, vertex)`.
    pub a: (usize, usize),
    pub b: (usize, usize),
    pub dist_m: f32,
}

pub(super) struct Grouping {
    /// Chain indices of each deck.
    pub groups: Vec<Vec<usize>>,
    links: Vec<Link>,
}

impl Grouping {
    /// Links among `members`, with chains renumbered to their position in `members`.
    pub(super) fn links_within(&self, members: &[usize]) -> Vec<Link> {
        let position: HashMap<usize, usize> =
            members.iter().enumerate().map(|(k, c)| (*c, k)).collect();
        self.links
            .iter()
            .filter_map(|l| {
                Some(Link {
                    a: (*position.get(&l.a.0)?, l.a.1),
                    b: (*position.get(&l.b.0)?, l.b.1),
                    dist_m: l.dist_m,
                })
            })
            .collect()
    }
}

struct Dsu(Vec<usize>);

impl Dsu {
    fn find(&mut self, i: usize) -> usize {
        let mut root = i;
        while let Some(&p) = self.0.get(root) {
            if p == root {
                break;
            }
            root = p;
        }
        if let Some(slot) = self.0.get_mut(i) {
            *slot = root;
        }
        root
    }

    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if let Some(slot) = self.0.get_mut(ra.max(rb)) {
            *slot = ra.min(rb);
        }
    }
}

fn cell_of(p: (f64, f64)) -> (i64, i64) {
    ((p.0 / CELL_M).floor() as i64, (p.1 / CELL_M).floor() as i64)
}

type Grid = HashMap<(i64, i64), Vec<(usize, usize)>>;

fn grid_of(chains: &[Chain]) -> Grid {
    let mut grid = Grid::new();
    for (c, chain) in chains.iter().enumerate() {
        for (v, p) in chain.xy.iter().enumerate() {
            grid.entry(cell_of(*p)).or_default().push((c, v));
        }
    }
    grid
}

/// Whether a walked or cycled way and another chain on different levels still share a deck:
/// path levels are mapped far less consistently than carriageway layers, so a path running
/// alongside is taken to be on the structure beside it.
fn same_deck(a: &Chain, b: &Chain, (va, vb): (usize, usize), dist: f64) -> bool {
    if a.level == b.level || dist <= NODE_M {
        return true;
    }
    let (ta, tb) = (a.tangent(va), b.tangent(vb));
    let alongside = (ta.0 * tb.0 + ta.1 * tb.1).abs() >= ALONGSIDE_COS;
    alongside && (a.class == RoadClass::Pedestrian || b.class == RoadClass::Pedestrian)
}

/// Nearest vertex of every other chain within deck reach of vertex `va` of chain `a`.
fn neighbours(
    chains: &[Chain],
    grid: &Grid,
    (a, va): (usize, usize),
    max_half: f64,
) -> Vec<(usize, usize, f64)> {
    let (Some(chain), Some(p)) = (chains.get(a), chains.get(a).and_then(|c| c.xy.get(va))) else {
        return Vec::new();
    };
    let room = f64::from(2.0 * EDGE_MARGIN_M + DECK_GAP_M);
    let half = f64::from(chain.width_m) * 0.5;
    let span = ((half + max_half + room) / CELL_M).ceil() as i64;
    let home = cell_of(*p);
    let mut best: Vec<(usize, usize, f64)> = Vec::new();
    for cx in -span..=span {
        for cy in -span..=span {
            let Some(bucket) = grid.get(&(home.0 + cx, home.1 + cy)) else {
                continue;
            };
            for &(b, vb) in bucket.iter().filter(|(b, _)| *b != a) {
                let Some((other, q)) = chains.get(b).and_then(|c| Some((c, c.xy.get(vb)?))) else {
                    continue;
                };
                let dist = (q.0 - p.0).hypot(q.1 - p.1);
                let same_node = chain
                    .points
                    .get(va)
                    .zip(other.points.get(vb))
                    .is_some_and(|(x, y)| node_key(*x) == node_key(*y));
                let dist = if same_node { 0.0 } else { dist };
                if dist > half + f64::from(other.width_m) * 0.5 + room {
                    continue;
                }
                match best.iter_mut().find(|n| n.0 == b) {
                    Some(n) if n.2 <= dist => {}
                    Some(n) => *n = (b, vb, dist),
                    None => best.push((b, vb, dist)),
                }
            }
        }
    }
    best
}

/// Groups chains that share a node, overlap or run within [`DECK_GAP_M`] of each other on the
/// same level into decks, and records the vertex pairs that tie their surfaces together.
pub(super) fn group_chains(chains: &[Chain]) -> Grouping {
    let grid = grid_of(chains);
    let max_half = chains
        .iter()
        .map(|c| f64::from(c.width_m) * 0.5)
        .fold(0.0, f64::max);
    let mut dsu = Dsu((0..chains.len()).collect());
    let mut links = Vec::new();
    for (a, chain) in chains.iter().enumerate() {
        for va in 0..chain.xy.len() {
            for (b, vb, dist) in neighbours(chains, &grid, (a, va), max_half) {
                let Some(other) = chains.get(b) else { continue };
                if !same_deck(chain, other, (va, vb), dist) {
                    continue;
                }
                dsu.union(a, b);
                links.push(Link {
                    a: (a, va),
                    b: (b, vb),
                    dist_m: dist as f32,
                });
            }
        }
    }
    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::new();
    for c in 0..chains.len() {
        by_root.entry(dsu.find(c)).or_default().push(c);
    }
    let mut groups: Vec<Vec<usize>> = by_root.into_values().collect();
    groups.sort_by_key(|g| g.first().copied());
    Grouping { groups, links }
}
