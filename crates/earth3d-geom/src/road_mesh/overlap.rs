//! Removes stacked ribbons: exact-duplicate centrelines are dropped and ribbons running
//! parallel to an equal- or higher-ranked neighbour are narrowed so they no longer overlap.

use std::collections::{HashMap, HashSet};

use earth3d_core::{LonLat, RoadClass, RoadSegment};
use glam::DVec2;

/// Grid cell (metres) of the edge index.
const CELL_M: f64 = 30.0;
/// Widest half-width any neighbour can have (metres); bounds the search radius.
const MAX_HALF_M: f64 = 20.0;
/// `|cos|` of the largest angle still treated as parallel (~25°).
const PARALLEL_COS: f64 = 0.9;
/// Neighbours closer than this are the same carriageway mapped twice.
const COINCIDENT_M: f64 = 0.75;
/// Caps narrower than this collapse the ribbon at that vertex.
const MIN_HALF_M: f64 = 0.3;

/// Rank for overlap resolution (lower wins); rail only interacts with rail.
fn rank(class: RoadClass) -> (bool, u8) {
    (class == RoadClass::Rail, class.class_id())
}

struct Local {
    origin: LonLat,
    m_per_lon: f64,
}

impl Local {
    fn new(roads: &[RoadSegment]) -> Option<Self> {
        let origin = *roads.iter().find_map(|r| r.points.first())?;
        Some(Self {
            origin,
            m_per_lon: 111_320.0 * origin.lat.to_radians().cos().max(0.05),
        })
    }

    fn xy(&self, p: LonLat) -> DVec2 {
        DVec2::new(
            (p.lon - self.origin.lon) * self.m_per_lon,
            (p.lat - self.origin.lat) * 110_574.0,
        )
    }
}

fn cell_of(p: DVec2) -> (i64, i64) {
    ((p.x / CELL_M).floor() as i64, (p.y / CELL_M).floor() as i64)
}

/// Canonical (direction-independent) vertex key sequence at ~0.1 m resolution.
fn geometry_key(r: &RoadSegment) -> Vec<(i64, i64)> {
    let q = |p: &LonLat| ((p.lon * 1e6).round() as i64, (p.lat * 1e6).round() as i64);
    let fwd: Vec<(i64, i64)> = r.points.iter().map(q).collect();
    let rev: Vec<(i64, i64)> = fwd.iter().rev().copied().collect();
    fwd.min(rev)
}

fn drop_duplicates(mut roads: Vec<RoadSegment>) -> Vec<RoadSegment> {
    roads.sort_by_key(|r| rank(r.class));
    let mut seen = HashSet::new();
    roads.retain(|r| seen.insert(geometry_key(r)));
    roads
}

/// Unit direction of polyline `pts` at vertex `i`.
fn dir_at(pts: &[DVec2], i: usize) -> Option<DVec2> {
    let a = pts.get(i.saturating_sub(1))?;
    let b = pts.get(i.wrapping_add(1)).or_else(|| pts.get(i))?;
    let d = *b - *a;
    (d.length_squared() > 1e-12).then(|| d.normalize())
}

struct EdgeIndex {
    pts: Vec<Vec<DVec2>>,
    cells: HashMap<(i64, i64), Vec<(usize, usize)>>,
}

impl EdgeIndex {
    fn build(pts: Vec<Vec<DVec2>>) -> Self {
        let mut cells: HashMap<(i64, i64), Vec<(usize, usize)>> = HashMap::new();
        for (r, line) in pts.iter().enumerate() {
            for (e, w) in line.windows(2).enumerate() {
                let [a, b] = w else { continue };
                let (c0, c1) = (cell_of(a.min(*b)), cell_of(a.max(*b)));
                for cx in c0.0..=c1.0 {
                    for cy in c0.1..=c1.1 {
                        cells.entry((cx, cy)).or_default().push((r, e));
                    }
                }
            }
        }
        Self { pts, cells }
    }

    /// Edges `(road, edge)` with a cell within `radius` of `p`.
    fn near(&self, p: DVec2, radius: f64) -> HashSet<(usize, usize)> {
        let (c0, c1) = (
            cell_of(p - DVec2::splat(radius)),
            cell_of(p + DVec2::splat(radius)),
        );
        let mut out = HashSet::new();
        for cx in c0.0..=c1.0 {
            for cy in c0.1..=c1.1 {
                if let Some(v) = self.cells.get(&(cx, cy)) {
                    out.extend(v.iter().copied());
                }
            }
        }
        out
    }
}

/// Distance from `p` to edge `(road, edge)` when that edge runs parallel beside `p`.
fn lateral_hit(idx: &EdgeIndex, (road, edge): (usize, usize), p: DVec2, dir: DVec2) -> Option<f64> {
    let line = idx.pts.get(road)?;
    let (a, b) = (*line.get(edge)?, *line.get(edge.wrapping_add(1))?);
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 < 1e-12 || ab.normalize().dot(dir).abs() < PARALLEL_COS {
        return None;
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    let at_end = (edge == 0 && t <= 0.0) || (edge.wrapping_add(2) == line.len() && t >= 1.0);
    let off = a + ab * t - p;
    let d = off.length();
    if d <= COINCIDENT_M {
        // A shared end point is an end-to-end continuation, not a parallel neighbour.
        return (!at_end).then_some(d);
    }
    // Ahead or behind (a continuation or the next block), not beside.
    if (off / d).dot(dir).abs() > 0.5 {
        return None;
    }
    Some(d)
}

/// Half-width cap at vertex `i` of road `ri` against all lateral neighbours.
fn vertex_cap(idx: &EdgeIndex, roads: &[RoadSegment], ri: usize, i: usize) -> Option<f64> {
    let me = roads.get(ri)?;
    let pts = idx.pts.get(ri)?;
    let (p, dir) = (*pts.get(i)?, dir_at(pts, i)?);
    let half = f64::from(me.width_m) * 0.5;
    let mut cap: Option<f64> = None;
    for (rj, e) in idx.near(p, half + MAX_HALF_M) {
        let Some(other) = roads.get(rj).filter(|_| rj != ri) else {
            continue;
        };
        let (mine, theirs) = (rank(me.class), rank(other.class));
        if mine.0 != theirs.0 || theirs.1 > mine.1 {
            continue;
        }
        let Some(d) = lateral_hit(idx, (rj, e), p, dir) else {
            continue;
        };
        let other_half = f64::from(other.width_m) * 0.5;
        if d >= half + other_half {
            continue;
        }
        let limit = if theirs.1 < mine.1 {
            (d - other_half).max(0.0)
        } else if d < COINCIDENT_M {
            // Same carriageway twice: the later one (by id) yields entirely.
            if other.id < me.id { 0.0 } else { continue }
        } else {
            0.5 * d
        };
        cap = Some(cap.map_or(limit, |c: f64| c.min(limit)));
    }
    cap
}

/// Drops exact-duplicate centrelines and narrows ribbons where they would overlap a parallel
/// neighbour of equal or higher rank (equal rank: half the gap each; higher rank: whatever
/// room is left beside it). Ribbons whose every vertex collapses are removed.
#[must_use]
pub fn resolve_road_overlaps(roads: Vec<RoadSegment>) -> Vec<RoadSegment> {
    let mut roads = drop_duplicates(roads);
    let Some(local) = Local::new(&roads) else {
        return roads;
    };
    let idx = EdgeIndex::build(
        roads
            .iter()
            .map(|r| r.points.iter().map(|p| local.xy(*p)).collect())
            .collect(),
    );
    let caps: Vec<Vec<f32>> = (0..roads.len())
        .map(|ri| {
            let Some(road) = roads.get(ri) else {
                return Vec::new();
            };
            let full = road.width_m * 0.5;
            let n = road.points.len();
            let caps: Vec<Option<f64>> = (0..n).map(|i| vertex_cap(&idx, &roads, ri, i)).collect();
            if caps.iter().all(Option::is_none) {
                return Vec::new();
            }
            caps.iter()
                .map(|c| match c {
                    Some(c) if *c < MIN_HALF_M => 0.0,
                    Some(c) => *c as f32,
                    None => full,
                })
                .collect()
        })
        .collect();
    for (road, cap) in roads.iter_mut().zip(caps) {
        road.half_width_m = cap;
    }
    roads.retain(|r| (0..r.points.len()).any(|i| r.half_width_at(i) > 0.0));
    roads
}
