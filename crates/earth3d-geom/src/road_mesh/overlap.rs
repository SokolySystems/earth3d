//! Removes stacked ribbons: exact-duplicate centrelines are dropped and ribbons running
//! parallel to an equal- or higher-ranked neighbour are narrowed so they no longer overlap.
//! Lane ways of one roadway are instead made to meet at their shared edge.

mod adjoin;

use std::collections::{HashMap, HashSet};

use earth3d_core::{LonLat, RoadClass, RoadSegment, SharedEdges};

use adjoin::VertexJoins;
use glam::DVec2;

/// Grid cell (metres) of the edge index.
const CELL_M: f64 = 30.0;
/// Widest half-width any neighbour can have (metres); bounds the search radius.
const MAX_HALF_M: f64 = 20.0;
/// `|cos|` of the largest angle still treated as parallel (~25°).
const PARALLEL_COS: f64 = 0.9;
/// Neighbours closer than this are the same carriageway mapped twice.
const COINCIDENT_M: f64 = 0.75;
/// `|cos|` below which two touching centrelines form a junction (~5° or more apart).
const JUNCTION_MAX_COS: f64 = 0.996;
/// Caps narrower than this collapse the ribbon at that vertex.
const MIN_HALF_M: f64 = 0.3;

/// Rank for overlap resolution (lower wins); rail only interacts with rail.
fn rank(class: RoadClass) -> (bool, u8) {
    (class == RoadClass::Rail, class.class_id())
}

/// Whether two ribbons lie on the same surface: both on the ground, or on the same deck level.
/// Ribbons stacked on different decks, or a deck over a street, never crowd each other.
fn same_surface(a: &RoadSegment, b: &RoadSegment) -> bool {
    a.on_structure == b.on_structure && (!a.on_structure || a.level == b.level)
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

fn point_seg_dist(p: DVec2, a: DVec2, b: DVec2) -> f64 {
    let ab = b - a;
    let len2 = ab.length_squared();
    let t = if len2 > 0.0 {
        ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a + ab * t - p).length()
}

fn cross2(a: DVec2, b: DVec2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// Distance between two segments (0 when they cross).
fn seg_seg_dist((a, b): (DVec2, DVec2), (c, d): (DVec2, DVec2)) -> f64 {
    let (r, s) = (b - a, d - c);
    let den = cross2(r, s);
    if den.abs() > 1e-12 {
        let t = cross2(c - a, s) / den;
        let u = cross2(c - a, r) / den;
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
            return 0.0;
        }
    }
    point_seg_dist(a, c, d)
        .min(point_seg_dist(b, c, d))
        .min(point_seg_dist(c, a, b))
        .min(point_seg_dist(d, a, b))
}

/// Whether two centrelines meet at a junction: they touch or cross at a clear angle. Such
/// streets share an intersection rather than running side by side, so neither narrows the
/// other (that would taper ribbon ends to a point); near-collinear contact is left to the
/// duplicate / coincident rules.
fn meets_at_junction(a: &[DVec2], b: &[DVec2]) -> bool {
    let edges = |l: &[DVec2]| -> Vec<(DVec2, DVec2)> {
        l.windows(2)
            .filter_map(|w| match w {
                [p, q] => Some((*p, *q)),
                _ => None,
            })
            .collect()
    };
    let (ea, eb) = (edges(a), edges(b));
    ea.iter().any(|&x| {
        eb.iter().any(|&y| {
            let (dx, dy) = (x.1 - x.0, y.1 - y.0);
            let crossing_angle = dx.length() > 1e-9
                && dy.length() > 1e-9
                && dx.normalize().dot(dy.normalize()).abs() < JUNCTION_MAX_COS;
            crossing_angle && seg_seg_dist(x, y) <= COINCIDENT_M
        })
    })
}

/// Lazily evaluated [`meets_at_junction`] per road pair.
type JunctionCache = HashMap<(usize, usize), bool>;

fn is_junction(idx: &EdgeIndex, cache: &mut JunctionCache, ri: usize, rj: usize) -> bool {
    let key = (ri.min(rj), ri.max(rj));
    *cache
        .entry(key)
        .or_insert_with(|| match (idx.pts.get(ri), idx.pts.get(rj)) {
            (Some(a), Some(b)) => meets_at_junction(a, b),
            _ => false,
        })
}

/// Half-width at vertex `i` of road `ri` against all lateral neighbours: half the separation
/// from a carriageway sharing its edge (which may widen the ribbon over mapping slack), else
/// the room other neighbours leave.
fn vertex_cap(
    idx: &EdgeIndex,
    junctions: &mut JunctionCache,
    roads: &[RoadSegment],
    (ri, i, joins): (usize, usize, VertexJoins),
) -> Option<f64> {
    let me = roads.get(ri)?;
    let pts = idx.pts.get(ri)?;
    let (p, dir) = (*pts.get(i)?, dir_at(pts, i)?);
    let half = f64::from(me.width_m) * 0.5;
    let mut cap: Option<f64> = [joins.left, joins.right]
        .iter()
        .flatten()
        .map(|j| 0.5 * j.dist)
        .reduce(f64::min);
    for (rj, e) in idx.near(p, half + MAX_HALF_M) {
        let Some(other) = roads.get(rj).filter(|_| rj != ri && !joins.is_partner(rj)) else {
            continue;
        };
        let (mine, theirs) = (rank(me.class), rank(other.class));
        if mine.0 != theirs.0 || theirs.1 > mine.1 || !same_surface(me, other) {
            continue;
        }
        let Some(d) = lateral_hit(idx, (rj, e), p, dir) else {
            continue;
        };
        let other_half = f64::from(other.width_m) * 0.5;
        if d >= half + other_half || is_junction(idx, junctions, ri, rj) {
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
        let limit = limit.min(half);
        cap = Some(cap.map_or(limit, |c: f64| c.min(limit)));
    }
    cap
}

/// Turns raw per-vertex caps into half-widths; end vertices copy their neighbour so ribbon
/// ends stay square (butt caps) instead of tapering over the last edge.
fn finish_caps(raw: &[Option<f64>], full: f32) -> Vec<f32> {
    if raw.iter().all(Option::is_none) {
        return Vec::new();
    }
    let mut out: Vec<f32> = raw
        .iter()
        .map(|c| match c {
            Some(c) if *c < MIN_HALF_M => 0.0,
            Some(c) => *c as f32,
            None => full,
        })
        .collect();
    let n = out.len();
    if n >= 3 {
        let (second, before_last) = (out.get(1).copied(), out.get(n - 2).copied());
        if let (Some(v), Some(first)) = (second, out.first_mut()) {
            *first = v;
        }
        if let (Some(v), Some(last)) = (before_last, out.last_mut()) {
            *last = v;
        }
    }
    out
}

/// Per-vertex [`SharedEdges::bits`] of `road`; of each pair the ribbon with the smaller id
/// paints the divider. Empty when no edge is shared.
fn shared_edge_bits(
    roads: &[RoadSegment],
    road: &RoadSegment,
    joins: impl Iterator<Item = VertexJoins>,
) -> Vec<u8> {
    let paints = |join: Option<adjoin::Join>| {
        join.and_then(|j| roads.get(j.partner))
            .is_some_and(|partner| road.id < partner.id)
    };
    let bits: Vec<u8> = joins
        .map(|j| {
            SharedEdges {
                left: j.left.is_some(),
                right: j.right.is_some(),
                divider_left: paints(j.left),
                divider_right: paints(j.right),
            }
            .bits()
        })
        .collect();
    if bits.iter().all(|b| *b == 0) {
        Vec::new()
    } else {
        bits
    }
}

/// Drops exact-duplicate centrelines and narrows ribbons where they would overlap a parallel
/// neighbour of equal or higher rank (equal rank: half the gap each; higher rank: whatever
/// room is left beside it). Same-direction one-way carriageways running edge to edge are made
/// to meet at half their separation and flagged as sharing that edge. Ribbons whose every
/// vertex collapses are removed.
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
    let joins = adjoin::find_joins(&idx, &roads);
    let mut junctions = JunctionCache::new();
    let mut caps: Vec<Vec<f32>> = Vec::with_capacity(roads.len());
    let mut shared: Vec<Vec<u8>> = Vec::with_capacity(roads.len());
    for (ri, road) in roads.iter().enumerate() {
        let at = |i: usize| {
            joins
                .get(ri)
                .and_then(|j| j.get(i))
                .copied()
                .unwrap_or_default()
        };
        let raw: Vec<Option<f64>> = (0..road.points.len())
            .map(|i| vertex_cap(&idx, &mut junctions, &roads, (ri, i, at(i))))
            .collect();
        caps.push(finish_caps(&raw, road.width_m * 0.5));
        shared.push(shared_edge_bits(
            &roads,
            road,
            (0..road.points.len()).map(at),
        ));
    }
    for ((road, cap), edges) in roads.iter_mut().zip(caps).zip(shared) {
        road.half_width_m = cap;
        road.shared_edges = edges;
    }
    roads.retain(|r| (0..r.points.len()).any(|i| r.half_width_at(i) > 0.0));
    roads
}
