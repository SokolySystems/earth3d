//! Same-direction one-way carriageways mapped as separate ways but running edge to edge are one
//! roadway: each lane way is found its neighbour here so the pair can meet exactly at their
//! shared edge and paint it as a lane divider.

use earth3d_core::{LaneSource, RoadSegment};
use glam::DVec2;

use super::{COINCIDENT_M, EdgeIndex, MAX_HALF_M, PARALLEL_COS, cross2, dir_at, same_surface};

/// Widest strip (metres) left between two ribbons' edges that is still mapping slack rather
/// than a median: lane ways are drawn about a lane apart, not exactly one.
pub(super) const JOIN_GAP_M: f64 = 1.8;
/// Shortest stretch over which two ribbons must run edge to edge to count as one roadway;
/// shorter contact is two roads brushing past each other at a junction.
const MIN_RUN_M: f64 = 12.0;

/// The carriageway sharing one edge of a ribbon at a vertex.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Join {
    pub partner: usize,
    /// Centreline separation in metres.
    pub dist: f64,
}

/// Shared edges of one centreline vertex.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct VertexJoins {
    pub left: Option<Join>,
    pub right: Option<Join>,
}

impl VertexJoins {
    pub(super) fn is_partner(&self, road: usize) -> bool {
        [self.left, self.right]
            .iter()
            .flatten()
            .any(|j| j.partner == road)
    }
}

/// A one-way carriageway whose lanes are marked and whose width is mapped, not guessed: two
/// class-default widths touching says nothing about the real roadway.
fn eligible(road: &RoadSegment) -> bool {
    road.is_oneway
        && road.class.has_marked_lanes()
        && road.lanes.total > 0
        && road.lanes.source != LaneSource::ClassDefault
}

/// `(separation, on the left)` of edge `(road, edge)` when it runs beside `p` in direction
/// `dir`.
fn beside(
    idx: &EdgeIndex,
    (road, edge): (usize, usize),
    p: DVec2,
    dir: DVec2,
) -> Option<(f64, bool)> {
    let line = idx.pts.get(road)?;
    let (a, b) = (*line.get(edge)?, *line.get(edge.wrapping_add(1))?);
    let ab = b - a;
    let len2 = ab.length_squared();
    // Opposing traffic has a negative dot product: a centre line, never a lane divider.
    if len2 < 1e-12 || ab.normalize().dot(dir) < PARALLEL_COS {
        return None;
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    let off = a + ab * t - p;
    let d = off.length();
    if d <= COINCIDENT_M || (off / d).dot(dir).abs() > 0.5 {
        return None;
    }
    Some((d, cross2(dir, off) > 0.0))
}

fn joins_at(idx: &EdgeIndex, roads: &[RoadSegment], (ri, i): (usize, usize)) -> VertexJoins {
    let mut out = VertexJoins::default();
    let (Some(me), Some(pts)) = (roads.get(ri), idx.pts.get(ri)) else {
        return out;
    };
    let (Some(p), Some(dir)) = (pts.get(i).copied(), dir_at(pts, i)) else {
        return out;
    };
    let half = f64::from(me.width_m) * 0.5;
    for (rj, e) in idx.near(p, half + MAX_HALF_M) {
        let Some(other) = roads
            .get(rj)
            .filter(|o| rj != ri && eligible(o) && o.class == me.class && same_surface(me, o))
        else {
            continue;
        };
        let Some((dist, on_left)) = beside(idx, (rj, e), p, dir) else {
            continue;
        };
        if dist > half + f64::from(other.width_m) * 0.5 + JOIN_GAP_M {
            continue;
        }
        let slot = if on_left {
            &mut out.left
        } else {
            &mut out.right
        };
        if slot.is_none_or(|j| dist < j.dist) {
            *slot = Some(Join { partner: rj, dist });
        }
    }
    out
}

fn path_len(pts: &[DVec2]) -> f64 {
    pts.windows(2)
        .map(|w| match w {
            [a, b] => a.distance(*b),
            _ => 0.0,
        })
        .sum()
}

/// Clears every run of consecutive vertices joined on one side that is shorter than
/// [`MIN_RUN_M`] (or than the whole ribbon, when that is shorter still).
fn drop_short_runs(
    joins: &mut [VertexJoins],
    pts: &[DVec2],
    side: fn(&mut VertexJoins) -> &mut Option<Join>,
) {
    let need = MIN_RUN_M.min(path_len(pts) - 1e-6);
    let n = joins.len();
    let mut start = 0;
    while start < n {
        if joins.get_mut(start).is_none_or(|j| side(j).is_none()) {
            start = start.wrapping_add(1);
            continue;
        }
        let mut end = start;
        while joins.get_mut(end + 1).is_some_and(|j| side(j).is_some()) {
            end = end.wrapping_add(1);
        }
        if path_len(pts.get(start..=end).unwrap_or(&[])) < need {
            for j in joins.get_mut(start..=end).unwrap_or(&mut []) {
                *side(j) = None;
            }
        }
        start = end + 1;
    }
}

/// Per road and vertex, the carriageways running edge to edge with it over a sustained
/// stretch.
pub(super) fn find_joins(idx: &EdgeIndex, roads: &[RoadSegment]) -> Vec<Vec<VertexJoins>> {
    roads
        .iter()
        .enumerate()
        .map(|(ri, road)| {
            let n = road.points.len();
            if !eligible(road) {
                return vec![VertexJoins::default(); n];
            }
            let mut joins: Vec<VertexJoins> =
                (0..n).map(|i| joins_at(idx, roads, (ri, i))).collect();
            let pts = idx.pts.get(ri).map_or(&[][..], Vec::as_slice);
            drop_short_runs(&mut joins, pts, |j| &mut j.left);
            drop_short_runs(&mut joins, pts, |j| &mut j.right);
            joins
        })
        .collect()
}

#[cfg(test)]
mod tests;
