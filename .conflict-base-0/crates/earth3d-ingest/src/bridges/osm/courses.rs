//! The separate courses of a girder structure whose carriageways share none: a junction or a
//! pair of viaducts grouped as one bridge is several decks, each along the ways running side
//! by side on it.

use earth3d_core::LonLat;

use super::alignment::{Alignment, MAX_WANDER_M, MIN_BEND_M, simplified};
use super::width::{MAX_GAP_M, is_ramp, is_through, width_of};
use crate::bridges::axis::Axis;
use crate::bridges::cluster::dist_to_polyline;
use crate::bridges::typology::class_width_m;
use crate::local_frame::LocalFrame;
use crate::osm_infra::OsmWay;

#[cfg(test)]
mod tests;

const SAMPLE_STEP_M: f64 = 10.0;
/// Way ends this close are one node of the road graph.
const JOIN_M: f64 = 1.0;
/// A way continues another through a shared end when it turns less than this there; a sharper
/// turn is a branch leaving the carriageway.
const MAX_JOINT_TURN_DEG: f64 = 25.0;
/// A way runs on a course while every point of it keeps this close to one offset from it.
const HOLD_M: f64 = 2.0 * MAX_WANDER_M;
/// A course returning this many deck widths further along to within a deck width of itself
/// is a loop, which no deck drawn along one line carries.
const LOOP_REACH_WIDTHS: f64 = 4.0;

/// Carriageways or tracks continuing one another end to end on one `layer`, or one path or
/// ramp on its own.
struct Strand<'a> {
    ways: Vec<&'a OsmWay>,
    line: Vec<(f64, f64)>,
    layer: i32,
}

/// One course of a structure: its longest strand and the ways running beside it.
pub(super) struct Course<'a> {
    pub ways: Vec<&'a OsmWay>,
    line: Vec<(f64, f64)>,
    /// OSM `layer` of the carriageways or tracks the course is made of.
    pub layer: i32,
    /// Outer edges of the cross-section, as offsets to the left of `line`.
    lo: f64,
    hi: f64,
}

impl Course<'_> {
    fn width_m(&self) -> f32 {
        width_of(self.lo, self.hi)
    }

    fn centre_line(&self) -> Vec<(f64, f64)> {
        offset_line(&self.line, 0.5 * (self.lo + self.hi))
    }

    /// Whether the course leaves the chord between its ends by [`MIN_BEND_M`] or more.
    pub(super) fn bends(&self) -> bool {
        let (Some(a), Some(b)) = (self.line.first(), self.line.last()) else {
            return false;
        };
        let off = |p: &(f64, f64)| dist_to_polyline(*p, &[*a, *b]);
        self.line.iter().map(off).fold(0.0, f64::max) >= MIN_BEND_M
    }

    /// Whether any of `decks`, the ways of other structures with their lines, passes over or
    /// under the deck of this course on another `layer`: a girder there would meet that deck
    /// at its own height, where the slab decks built from the road ribbons stack by level.
    pub(super) fn is_stacked_with<'b>(
        &self,
        mut decks: impl Iterator<Item = (&'b OsmWay, &'b [(f64, f64)])>,
    ) -> bool {
        // A way crossing square between two samples of the centre line stays within half a
        // step of one of them.
        let reach = 0.5 * (f64::from(self.width_m()) + SAMPLE_STEP_M);
        let centre = sampled(&self.centre_line());
        decks.any(|(way, line)| {
            let near = |p: &(f64, f64)| dist_to_polyline(*p, line) < reach;
            layer_of(way) != self.layer && centre.iter().any(near)
        })
    }

    /// The deck along the course, ordered from the start of `axis` to its end.
    pub(super) fn alignment(&self, axis: &Axis, frame: &LocalFrame) -> Alignment {
        let mut line = simplified(&self.centre_line());
        if let (Some(a), Some(b)) = (line.first(), line.last())
            && axis.to_uv(*a).0 > axis.to_uv(*b).0
        {
            line.reverse();
        }
        Alignment {
            line: line.iter().map(|p| frame.to_lonlat(p.0, p.1)).collect(),
            width_m: self.width_m(),
        }
    }

    /// Whether the course comes back onto itself.
    fn loops(&self) -> bool {
        let width = f64::from(self.width_m());
        let pts = sampled(&self.line);
        let apart = (LOOP_REACH_WIDTHS * width / SAMPLE_STEP_M).ceil() as usize;
        pts.iter().enumerate().any(|(i, p)| {
            let later = pts.iter().skip(i + apart.max(1));
            later.into_iter().any(|q| distance(*p, *q) < width)
        })
    }

    /// Whether the deck of this course and that of `other` lie over each other anywhere.
    fn overlaps(&self, other: &Self) -> bool {
        let reach = 0.5 * f64::from(self.width_m() + other.width_m());
        let theirs = other.centre_line();
        let mine = sampled(&self.centre_line());
        mine.iter().any(|p| dist_to_polyline(*p, &theirs) < reach)
    }
}

fn layer_of(way: &OsmWay) -> i32 {
    way.tag("layer")
        .and_then(|l| l.trim().parse().ok())
        .unwrap_or(0)
}

fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn length(line: &[(f64, f64)]) -> f64 {
    let pieces = line.windows(2).filter_map(|w| {
        let [a, b] = w else { return None };
        Some(distance(*a, *b))
    });
    pieces.sum()
}

/// `line` with a point at least every [`SAMPLE_STEP_M`].
fn sampled(line: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for w in line.windows(2) {
        let [a, b] = w else { continue };
        let n = (distance(*a, *b) / SAMPLE_STEP_M).ceil().max(1.0) as usize;
        let at = |k: usize| {
            let t = k as f64 / n as f64;
            (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
        };
        out.extend((0..n).map(at));
    }
    out.extend(line.last().copied());
    out
}

/// Distance of `p` from `line`, positive to the left of its direction.
fn signed_offset(p: (f64, f64), line: &[(f64, f64)]) -> f64 {
    let mut best = (f64::INFINITY, 1.0);
    for w in line.windows(2) {
        let [a, b] = w else { continue };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 {
            (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let d = distance(p, (a.0 + dx * t, a.1 + dy * t));
        if d < best.0 {
            let side = dx * (p.1 - a.1) - dy * (p.0 - a.0);
            best = (d, if side < 0.0 { -1.0 } else { 1.0 });
        }
    }
    best.0 * best.1
}

/// The offset `line` keeps from `course` when every point of it holds that offset within
/// [`HOLD_M`]: a way leaving the course, or running on past its end, holds none.
fn held_offset(line: &[(f64, f64)], course: &[(f64, f64)]) -> Option<f64> {
    let mut offsets: Vec<f64> = sampled(line)
        .iter()
        .map(|p| signed_offset(*p, course))
        .collect();
    offsets.sort_by(f64::total_cmp);
    let median = *offsets.get(offsets.len() / 2)?;
    offsets
        .iter()
        .all(|o| (o - median).abs() <= HOLD_M)
        .then_some(median)
}

/// Whether `line` is the outline of an area, as platforms are mapped.
fn is_ring(line: &[(f64, f64)]) -> bool {
    matches!((line.first(), line.last()), (Some(a), Some(b)) if line.len() > 3 && distance(*a, *b) <= JOIN_M)
}

/// Outer offsets of the area outlined by `ring` from `course`, when it lies along the course:
/// it then reaches no further across than its own width, which for a strip is twice its area
/// over its perimeter, and [`HOLD_M`] to either side.
fn ring_span(ring: &[(f64, f64)], course: &[(f64, f64)]) -> Option<(f64, f64)> {
    let twice_area: f64 = ring
        .windows(2)
        .filter_map(|w| {
            let [a, b] = w else { return None };
            Some(a.0 * b.1 - b.0 * a.1)
        })
        .sum();
    let own_width = twice_area.abs() / length(ring).max(f64::MIN_POSITIVE);
    let offsets = sampled(ring).into_iter().map(|p| signed_offset(p, course));
    let (lo, hi) = offsets.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), o| {
        (lo.min(o), hi.max(o))
    });
    (hi - lo <= own_width + 2.0 * HOLD_M).then_some((lo, hi))
}

/// `line` moved `offset` metres to its left.
fn offset_line(line: &[(f64, f64)], offset: f64) -> Vec<(f64, f64)> {
    let normal = |a: (f64, f64), b: (f64, f64)| {
        let len = distance(a, b).max(f64::MIN_POSITIVE);
        (-(b.1 - a.1) / len, (b.0 - a.0) / len)
    };
    let at = |i: usize| {
        let p = *line.get(i)?;
        let before = i.checked_sub(1).and_then(|j| line.get(j));
        let (n0, n1) = match (before, line.get(i + 1)) {
            (Some(a), Some(b)) => (normal(*a, p), normal(p, *b)),
            (Some(a), None) => (normal(*a, p), normal(*a, p)),
            (None, Some(b)) => (normal(p, *b), normal(p, *b)),
            (None, None) => return None,
        };
        let (nx, ny) = (n0.0 + n1.0, n0.1 + n1.1);
        let len = nx.hypot(ny).max(f64::MIN_POSITIVE);
        Some((p.0 + offset * nx / len, p.1 + offset * ny / len))
    };
    (0..line.len()).filter_map(at).collect()
}

/// Turn in degrees between the last stretch of `a` and the first of `b`.
fn turn_deg(a: &[(f64, f64)], b: &[(f64, f64)]) -> Option<f64> {
    let (p, q) = (a.get(a.len().checked_sub(2)?)?, a.last()?);
    let (r, s) = (b.first()?, b.get(1)?);
    let (h0, h1) = ((q.1 - p.1).atan2(q.0 - p.0), (s.1 - r.1).atan2(s.0 - r.0));
    let turn = (h1 - h0).to_degrees().rem_euclid(360.0);
    Some(turn.min(360.0 - turn))
}

/// Grows `strand` at its tail by the ways of `pool` continuing it, the straightest first.
fn extend<'a>(strand: &mut Strand<'a>, pool: &mut Vec<(&'a OsmWay, Vec<(f64, f64)>)>) {
    loop {
        let Some(tail) = strand.line.last().copied() else {
            return;
        };
        let next = pool
            .iter()
            .enumerate()
            .filter(|(_, (w, _))| layer_of(w) == strand.layer)
            .filter_map(|(i, (_, xy))| {
                let (first, last) = (*xy.first()?, *xy.last()?);
                let mut oriented = xy.clone();
                if distance(last, tail) < distance(first, tail) {
                    oriented.reverse();
                }
                let joined = distance(*oriented.first()?, tail) <= JOIN_M;
                let turn = turn_deg(&strand.line, &oriented)?;
                (joined && turn <= MAX_JOINT_TURN_DEG).then_some((i, turn, oriented))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((i, _, oriented)) = next else { return };
        strand.ways.push(pool.remove(i).0);
        strand.line.extend(oriented.into_iter().skip(1));
    }
}

/// The carriageways and tracks among `ways` chained end to end, longest strand first.
fn strands<'a>(ways: &[&'a OsmWay], frame: &LocalFrame) -> Vec<Strand<'a>> {
    let mut pool: Vec<(&OsmWay, Vec<(f64, f64)>)> = ways
        .iter()
        .filter(|w| is_through(w))
        .map(|w| (*w, w.geom.iter().map(|p| frame.to_xy(*p)).collect()))
        .filter(|(_, line): &(_, Vec<(f64, f64)>)| !is_ring(line))
        .collect();
    // The longest way seeds each strand, so a strand never starts on a branch of another.
    pool.sort_by(|a, b| {
        length(&b.1)
            .total_cmp(&length(&a.1))
            .then(a.0.id.cmp(&b.0.id))
    });
    let mut out = Vec::new();
    while !pool.is_empty() {
        let (way, line) = pool.remove(0);
        let mut strand = Strand {
            ways: vec![way],
            line,
            layer: layer_of(way),
        };
        extend(&mut strand, &mut pool);
        strand.line.reverse();
        extend(&mut strand, &mut pool);
        strand.line.reverse();
        out.push(strand);
    }
    out.sort_by(|a, b| length(&b.line).total_cmp(&length(&a.line)));
    out
}

/// Takes into `course` every candidate holding an offset from it and lying within
/// [`MAX_GAP_M`] of its cross-section, edge to edge, widening the cross-section as it goes.
fn gather<'a>(course: &mut Course<'a>, candidates: &mut Vec<Strand<'a>>) {
    loop {
        let beside = |s: &Strand<'a>| {
            let (lo, hi) = if is_ring(&s.line) {
                ring_span(&s.line, &course.line)?
            } else {
                let half = 0.5 * widest_m(&s.ways);
                let o = held_offset(&s.line, &course.line)?;
                (o - half, o + half)
            };
            let near = lo <= course.hi + MAX_GAP_M && hi >= course.lo - MAX_GAP_M;
            near.then_some((lo, hi))
        };
        let mut edges = candidates.iter().enumerate();
        let Some((i, (lo, hi))) = edges.find_map(|(i, s)| Some((i, beside(s)?))) else {
            return;
        };
        course.lo = course.lo.min(lo);
        course.hi = course.hi.max(hi);
        course.ways.extend(candidates.remove(i).ways);
    }
}

fn widest_m(ways: &[&OsmWay]) -> f64 {
    let widths = ways.iter().map(|w| f64::from(class_width_m(w)));
    widths.fold(0.0, f64::max)
}

/// The courses of `deck_ways` that each take a deck of their own, longest first: every strand
/// of carriageways or tracks not running beside a longer one on its `layer` is a course, and
/// takes the strands, paths and ramps that run beside it from end to end. A course crossing
/// or lying over an earlier one on another `layer`, and one that loops, takes no deck, since
/// decks drawn along a line neither stack nor turn back; its ways, and those leaving every
/// course, are returned in no course.
pub(super) fn courses<'a>(deck_ways: &[&'a OsmWay], frame: &LocalFrame) -> Vec<Course<'a>> {
    let mut free: Vec<Strand<'a>> = strands(deck_ways, frame);
    let mut found: Vec<Course<'a>> = Vec::new();
    while !free.is_empty() {
        let seed = free.remove(0);
        let half = 0.5 * widest_m(&seed.ways);
        let mut course = Course {
            ways: seed.ways,
            line: seed.line,
            layer: seed.layer,
            lo: -half,
            hi: half,
        };
        let (mut beside, rest): (Vec<_>, Vec<_>) =
            free.into_iter().partition(|s| s.layer == course.layer);
        gather(&mut course, &mut beside);
        free = rest;
        free.extend(beside);
        free.sort_by(|a, b| length(&b.line).total_cmp(&length(&a.line)));
        found.push(course);
    }
    let mut kept: Vec<Course<'a>> = Vec::new();
    for course in found {
        let stacked = |k: &Course<'a>| k.layer != course.layer && course.overlaps(k);
        if !course.loops() && !kept.iter().any(stacked) {
            kept.push(course);
        }
    }
    let mut others: Vec<Strand<'a>> = deck_ways
        .iter()
        .map(|w| Strand {
            ways: vec![*w],
            line: w.geom.iter().map(|p| frame.to_xy(*p)).collect(),
            layer: layer_of(w),
        })
        .filter(|s| is_ring(&s.line) || !s.ways.iter().any(|w| is_through(w)))
        .collect();
    for course in &mut kept {
        // Path layers are mapped far less consistently than those of carriageways, so a path
        // beside the course rides its deck whatever layer it carries; a ramp or a platform
        // must share it.
        let layer = course.layer;
        let is_path = |w: &&OsmWay| !is_ramp(w) && !is_through(w);
        let rides = |s: &Strand<'a>| s.layer == layer || s.ways.iter().all(is_path);
        let (mut beside, rest): (Vec<_>, Vec<_>) = others.into_iter().partition(rides);
        gather(course, &mut beside);
        others = rest;
        others.extend(beside);
    }
    kept
}

/// Vertices of the ways of `course` in `frame`, for fitting its axis.
pub(super) fn points(course: &Course<'_>, frame: &LocalFrame) -> Vec<(f64, f64)> {
    let geom = course.ways.iter().flat_map(|w| w.geom.iter());
    geom.map(|p: &LonLat| frame.to_xy(*p)).collect()
}
