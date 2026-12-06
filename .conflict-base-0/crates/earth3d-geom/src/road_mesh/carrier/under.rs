//! Ground ways crossing a deck that stands too low over the terrain for anything to pass
//! beneath it. The terrain model has no cutting there, so such a way would be drawn on the
//! ground inside the deck and show through its roadway; in the world it is out of sight under
//! the bridge, and here it stops at the deck's edges.

use std::collections::HashSet;

use earth3d_core::{LonLat, RoadSegment};

use super::chain::{Chain, node_key};
use super::{DECK_GAP_M, EDGE_MARGIN_M, local_m};
use crate::road_mesh::stations::densify_to;

/// Height of a deck over its terrain below which no way fits under it.
const HEADROOM_M: f32 = 2.5;
/// Spacing of the vertices a crossing way is cut at, so it ends close to the deck's edge.
const CUT_STATION_M: f64 = 1.0;

/// The strip of deck under one carried chain.
pub(super) struct Strip {
    xy: Vec<(f64, f64)>,
    /// Deck surface above the terrain per vertex.
    clear_m: Vec<f32>,
    half_m: f64,
    nodes: HashSet<(i64, i64)>,
    lo: (f64, f64),
    hi: (f64, f64),
}

impl Strip {
    pub(super) fn new(chain: &Chain, surface: &[f32]) -> Self {
        let half_m = f64::from(0.5 * chain.width_m + EDGE_MARGIN_M);
        let fold = |f: fn(f64, f64) -> f64, init: f64| {
            chain
                .xy
                .iter()
                .fold((init, init), |acc, p| (f(acc.0, p.0), f(acc.1, p.1)))
        };
        let (lo, hi) = (
            fold(f64::min, f64::INFINITY),
            fold(f64::max, f64::NEG_INFINITY),
        );
        Self {
            xy: chain.xy.clone(),
            clear_m: surface
                .iter()
                .zip(&chain.ground_m)
                .map(|(s, g)| s - g)
                .collect(),
            half_m,
            nodes: chain.points.iter().map(|p| node_key(*p)).collect(),
            lo: (lo.0 - half_m, lo.1 - half_m),
            hi: (hi.0 + half_m, hi.1 + half_m),
        }
    }

    fn may_touch(&self, lo: (f64, f64), hi: (f64, f64)) -> bool {
        lo.0 <= self.hi.0 && hi.0 >= self.lo.0 && lo.1 <= self.hi.1 && hi.1 >= self.lo.1
    }

    /// Distance from `p` to the centreline and the deck's height over the terrain there.
    fn locate(&self, p: (f64, f64)) -> Option<(f64, f32)> {
        let mut best: Option<(f64, f32)> = None;
        for (i, pair) in self.xy.windows(2).enumerate() {
            let [a, b] = pair else { continue };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 {
                (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let dist = (p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t);
            if best.is_some_and(|(d, _)| d <= dist) {
                continue;
            }
            let near = if t < 0.5 { i } else { i + 1 };
            best = Some((dist, self.clear_m.get(near).copied()?));
        }
        best
    }

    /// Whether the way through `xy` runs across the centreline rather than onto or along it.
    fn crossed_by(&self, xy: &[(f64, f64)]) -> bool {
        let side = |a: (f64, f64), b: (f64, f64), p: (f64, f64)| {
            (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
        };
        xy.windows(2).any(|w| {
            let [p, q] = w else { return false };
            self.xy.windows(2).any(|v| {
                let [a, b] = v else { return false };
                side(*a, *b, *p) * side(*a, *b, *q) < 0.0
                    && side(*p, *q, *a) * side(*p, *q, *b) < 0.0
            })
        })
    }
}

/// `road` with the extra vertices it is cut at and, per vertex, whether it lies under a low
/// stretch of one of `strips`; `None` when the road crosses none of them without sharing a node.
fn hidden_vertices(
    road: &RoadSegment,
    strips: &[Strip],
    origin: LonLat,
) -> Option<(RoadSegment, Vec<bool>)> {
    let plan = |road: &RoadSegment| -> Vec<(f64, f64)> {
        road.points.iter().map(|p| local_m(origin, *p)).collect()
    };
    let xy = plan(road);
    let fold = |f: fn(f64, f64) -> f64, init: f64| {
        xy.iter()
            .fold((init, init), |acc, p| (f(acc.0, p.0), f(acc.1, p.1)))
    };
    let (lo, hi) = (
        fold(f64::min, f64::INFINITY),
        fold(f64::max, f64::NEG_INFINITY),
    );
    let crossed: Vec<&Strip> = strips
        .iter()
        .filter(|s| s.may_touch(lo, hi))
        .filter(|s| !road.points.iter().any(|p| s.nodes.contains(&node_key(*p))))
        .filter(|s| s.crossed_by(&xy))
        .collect();
    if crossed.is_empty() {
        return None;
    }
    let mut dense = road.clone();
    densify_to(&mut dense, CUT_STATION_M);
    let hidden = plan(&dense)
        .into_iter()
        .map(|p| {
            crossed.iter().any(|s| {
                s.locate(p)
                    .is_some_and(|(dist, clear)| dist <= s.half_m && clear < HEADROOM_M)
            })
        })
        .collect();
    Some((dense, hidden))
}

/// Also hides the stubs a way would keep in the gaps a deck closes between its strips.
fn without_stubs(mut hidden: Vec<bool>) -> Vec<bool> {
    let reach = (f64::from(DECK_GAP_M) / CUT_STATION_M).ceil() as usize + 1;
    let mut last: Option<usize> = None;
    for i in 0..hidden.len() {
        if !hidden.get(i).copied().unwrap_or(false) {
            continue;
        }
        if let Some(from) = last.filter(|from| i - from <= reach) {
            for slot in hidden.get_mut(from..i).unwrap_or(&mut []) {
                *slot = true;
            }
        }
        last = Some(i);
    }
    hidden
}

/// Cuts every ground way out from under the low decks in `strips` that it crosses.
pub(super) fn hide_under_low_decks(
    roads: Vec<RoadSegment>,
    strips: &[Strip],
    origin: LonLat,
) -> Vec<RoadSegment> {
    roads
        .into_iter()
        .flat_map(|road| {
            // A bridge piece is some structure's roadway, never a way passing beneath one.
            if road.on_structure || road.is_bridge {
                return vec![road];
            }
            let Some((dense, hidden)) = hidden_vertices(&road, strips, origin) else {
                return vec![road];
            };
            let hidden = without_stubs(hidden);
            // The cut vertices are kept only on a way that is cut.
            if !hidden.contains(&true) {
                return vec![road];
            }
            let road = dense;
            let cut: HashSet<(i64, i64)> = road
                .points
                .iter()
                .zip(&hidden)
                .filter(|(_, h)| **h)
                .map(|(p, _)| node_key(*p))
                .collect();
            road.split_runs(|p| !cut.contains(&node_key(p)))
        })
        .collect()
}
