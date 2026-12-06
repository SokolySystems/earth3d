//! Centre line of a girder bridge along the ways it carries. A viaduct that bends leaves the
//! straight axis fitted through its vertices; its deck is laid on the carriageways instead.

use earth3d_core::LonLat;

use super::width::{
    Carried, carried_ways, coverage, holds_axis, is_ramp, is_through, settled_span, span,
    straight_ways, straight_width, width_of,
};
use crate::bridges::axis::Axis;
use crate::bridges::cluster::{MAIN_SPAN_FRACTION, dist_to_polyline};
use crate::bridges::osm::MIN_SPAN_M;
use crate::local_frame::LocalFrame;
use crate::osm_infra::OsmWay;

#[cfg(test)]
mod tests;

const STATION_STEP_M: f64 = 10.0;
/// A bridge whose carriageways bend less than this off the chord between their ends keeps the
/// straight axis.
pub(super) const MIN_BEND_M: f64 = 3.0;
/// A way belongs to the cross-section while its offset from the shared course varies less than
/// this (standard deviation); paths and ramps leaving the deck vary more.
pub(super) const MAX_WANDER_M: f64 = 2.5;
/// Share of the ways' length that must hold a constant offset from the course for the deck to
/// take it: ways curving apart have a course between them that none of them runs along.
const MIN_FOLLOWING: f64 = 0.5;
/// Share of the central span the cross-section along the course must run along: a course held
/// over a short stretch only is pieced together across the gaps and is not the deck's line.
const MIN_COVERAGE: f64 = 0.5;
/// The course moves a deck, it does not add to what the deck carries: where the straight axis
/// accounts for every way of the cross-section found along the course, a cross-section wider
/// than the straight one by more than this factor and [`WIDENING_MARGIN_M`] has taken in a
/// neighbouring structure, and the deck along the course carries the ways of the straight
/// cross-section only.
const MAX_WIDENING: f32 = 1.3;
const WIDENING_MARGIN_M: f32 = 2.0;
/// Ways that cross the straight axis rather than run along it measure a cross-section there
/// narrower than they make; spread wider than this many times that along the course, they
/// are not one deck's.
const MAX_SPREAD: f32 = 2.0;
/// A through carriageway or track shorter than this share of the longest way beside it is a
/// stub among ramps, not what the structure is built for.
const MIN_THROUGH_SHARE: f64 = 0.25;
/// Vertices this close to the chord of their neighbours add nothing to the line.
const SIMPLIFY_TOL_M: f64 = 0.4;

/// Centre line and width of a deck that follows its carriageways.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::bridges) struct Alignment {
    /// Ordered from the start of the axis to its end.
    pub line: Vec<LonLat>,
    pub width_m: f32,
}

/// Lateral course of the carriageways at evenly spaced stations along the axis.
struct Course {
    u0: f64,
    step: f64,
    /// Across-axis coordinate at each station, up to one offset common to all of them.
    v: Vec<f64>,
}

impl Course {
    fn at(&self, u: f64) -> f64 {
        let f = ((u - self.u0) / self.step).clamp(0.0, (self.v.len().saturating_sub(1)) as f64);
        let i = (f as usize).min(self.v.len().saturating_sub(2));
        match (self.v.get(i), self.v.get(i + 1)) {
            (Some(a), Some(b)) => a + (b - a) * (f - i as f64),
            _ => 0.0,
        }
    }

    /// Largest distance of the course from the chord between its ends.
    fn bend(&self) -> f64 {
        let (Some(&a), Some(&b)) = (self.v.first(), self.v.last()) else {
            return 0.0;
        };
        let run = self.step * (self.v.len().saturating_sub(1)) as f64;
        let chord = run.hypot(b - a).max(f64::MIN_POSITIVE);
        self.v
            .iter()
            .enumerate()
            .map(|(k, v)| ((v - a) * run - (k as f64) * self.step * (b - a)).abs() / chord)
            .fold(0.0, f64::max)
    }
}

/// How a girder deck lies on the ways it carries.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::bridges) enum Lay {
    /// On the straight axis fitted through the structure.
    Straight,
    /// On the course its carriageways share.
    Along(Alignment),
    /// On no one line: the ways are ramps that bend and that no single deck carries.
    Apart,
}

/// Lays the deck of `deck_ways` on the course they share, or on the straight axis when they
/// bend less than [`MIN_BEND_M`] between the ends of `axis`, do not share one course, or hold
/// it over less than [`MIN_COVERAGE`] of the central span. Link ramps count only where the structure is
/// built for them; it then has no deck of its own to fall back on, so bending ramps that fail
/// those conditions, or that the deck along the course does not fit, lie [`Lay::Apart`]
/// unless the other ways alone share a course.
pub(in crate::bridges) fn lay(deck_ways: &[&OsmWay], axis: &Axis, frame: &LocalFrame) -> Lay {
    let through: Vec<&OsmWay> = deck_ways.iter().copied().filter(|w| !is_ramp(w)).collect();
    let without_ramps = laid(&through, false, axis, frame);
    if !built_for_ramps(deck_ways, frame) {
        return without_ramps;
    }
    match laid(deck_ways, true, axis, frame) {
        Lay::Apart if matches!(without_ramps, Lay::Along(_)) => without_ramps,
        with_ramps => with_ramps,
    }
}

/// Whether the carriageways and tracks among `deck_ways` bend without a course in common and
/// the deck on the straight `axis`, `width_m` wide, does not fit them: the structure is then
/// several decks, which [`super::courses`] tells apart.
pub(in crate::bridges) fn strays(
    deck_ways: &[&OsmWay],
    width_m: f32,
    axis: &Axis,
    frame: &LocalFrame,
) -> bool {
    let ways: Vec<&OsmWay> = deck_ways
        .iter()
        .copied()
        .filter(|w| is_through(w))
        .collect();
    let tracks: Vec<Vec<(f64, f64)>> = ways
        .iter()
        .map(|w| w.geom.iter().map(|p| axis.to_uv(frame.to_xy(*p))).collect())
        .collect();
    let course = course(&tracks, axis);
    let count = (axis.length() / STATION_STEP_M).ceil().max(1.0) as usize;
    let chord: Vec<(f64, f64)> = (0..=count)
        .map(|k| {
            (
                axis.u0 + axis.length() * k as f64 / count as f64,
                axis.v_mid,
            )
        })
        .collect();
    course.bend() >= MIN_BEND_M
        && following(&tracks, &course) < MIN_FOLLOWING
        && !fits(&ways, &tracks, (&chord, width_m), frame)
}

/// [`lay`] of `ways` taken as the whole structure, `ramps` telling whether they are its ramps.
fn laid(ways: &[&OsmWay], ramps: bool, axis: &Axis, frame: &LocalFrame) -> Lay {
    let tracks: Vec<Vec<(f64, f64)>> = ways
        .iter()
        .map(|w| w.geom.iter().map(|p| axis.to_uv(frame.to_xy(*p))).collect())
        .collect();
    let course = course(&tracks, axis);
    if course.bend() < MIN_BEND_M {
        return Lay::Straight;
    }
    match alignment(ways, &tracks, &course, axis, frame) {
        Some((found, line)) if !ramps || fits(ways, &tracks, (&line, found.width_m), frame) => {
            Lay::Along(found)
        }
        None if !ramps => Lay::Straight,
        _ => Lay::Apart,
    }
}

/// Centre line and cross-section of `ways` along `course`, or `None` when they do not share
/// it or hold it over less than [`MIN_COVERAGE`] of the central span. A cross-section spanning
/// materially more than one the straight axis accounts for is cut back to it by [`own_span`],
/// which may leave no deck along the course either. Ways the bend hides from the straight
/// axis leave nothing to compare with; the deck is then as wide as the ways of its main kind
/// and of the kinds running most of its length beside them.
fn alignment(
    ways: &[&OsmWay],
    tracks: &[Vec<(f64, f64)>],
    course: &Course,
    axis: &Axis,
    frame: &LocalFrame,
) -> Option<(Alignment, Vec<(f64, f64)>)> {
    if following(tracks, course) < MIN_FOLLOWING {
        return None;
    }
    let carried = carried_ways(ways, axis, frame, (&|u| course.at(u), MAX_WANDER_M));
    if carried.is_empty() || coverage(&carried, axis) < MIN_COVERAGE {
        return None;
    }
    let accounted = ways
        .iter()
        .filter(|w| carried.iter().any(|c| c.is(w)))
        .all(|w| holds_axis(w, axis, frame));
    let (lo, hi) = match straight_width(ways, axis, frame).filter(|_| accounted) {
        Some(straight) => {
            let (lo, hi) = span(&carried);
            if width_of(lo, hi) > MAX_WIDENING * straight + WIDENING_MARGIN_M {
                own_span(ways, &carried, (axis, straight), frame)?
            } else {
                (lo, hi)
            }
        }
        None => settled_span(&carried, axis),
    };
    let (centre, width_m) = (0.5 * (lo + hi), width_of(lo, hi));
    let track: Vec<(f64, f64)> = course
        .v
        .iter()
        .enumerate()
        .map(|(k, v)| (course.u0 + course.step * k as f64, v + centre))
        .collect();
    let line = simplified(&track)
        .into_iter()
        .map(|(u, v)| {
            let (x, y) = axis.to_xy(u, v);
            frame.to_lonlat(x, y)
        })
        .collect();
    Some((Alignment { line, width_m }, track))
}

/// Outer edges, along the course, of the ways of `carried` that make the cross-section on the
/// straight axis, `straight_m` wide: the deck of a structure grouped with a neighbour running
/// beside it follows the course without taking the neighbour in. `None` when those ways run
/// along less than [`MIN_COVERAGE`] of the central span, or lie more than [`MAX_SPREAD`]
/// times further apart along the course than on the axis.
fn own_span(
    ways: &[&OsmWay],
    carried: &[Carried],
    (axis, straight_m): (&Axis, f32),
    frame: &LocalFrame,
) -> Option<(f64, f64)> {
    let on_axis = straight_ways(ways, axis, frame);
    let is_own = |c: &&Carried| on_axis.iter().any(|s| s.same_way(c));
    let own: Vec<Carried> = carried.iter().filter(is_own).cloned().collect();
    let (lo, hi) = span(&own);
    let held = coverage(&own, axis) >= MIN_COVERAGE && width_of(lo, hi) <= MAX_SPREAD * straight_m;
    held.then_some((lo, hi))
}

/// Length of `way` in metres.
fn run_m(way: &OsmWay, frame: &LocalFrame) -> f64 {
    let xy: Vec<(f64, f64)> = way.geom.iter().map(|p| frame.to_xy(*p)).collect();
    let pieces = xy.windows(2).filter_map(|pair| {
        let [a, b] = pair else { return None };
        Some((b.0 - a.0).hypot(b.1 - a.1))
    });
    pieces.sum()
}

/// Length of the longest carriageway or track among `ways`, ramps included.
fn longest_m(ways: &[&OsmWay], frame: &LocalFrame) -> f64 {
    let roads = ways.iter().filter(|w| is_through(w) || is_ramp(w));
    roads.map(|w| run_m(w, frame)).fold(0.0, f64::max)
}

/// Whether the structure is its ramps: one of them is long enough to be a structure, and no
/// through carriageway or track reaches [`MIN_THROUGH_SHARE`] of its longest way. A ramp
/// peeling off a deck built for through ways is not part of that deck, and the stubs of a
/// junction give no course to follow, while ramps with at most a stub of another road among
/// them are the structure.
fn built_for_ramps(deck_ways: &[&OsmWay], frame: &LocalFrame) -> bool {
    let main = MIN_THROUGH_SHARE * longest_m(deck_ways, frame);
    let ramp_m = |w: &&OsmWay| is_ramp(w).then(|| run_m(w, frame));
    deck_ways.iter().filter_map(ramp_m).fold(0.0, f64::max) >= MIN_SPAN_M
        && !deck_ways
            .iter()
            .any(|w| is_through(w) && run_m(w, frame) >= main)
}

/// Whether the deck `width_m` wide along `line` and the ramps fit each other: every way of the
/// main span lies on it from end to end, and it reaches nowhere bare of ways. A ramp doubling
/// back along the axis or running elsewhere leaves the deck, and one that only stretches the
/// axis draws the deck out past the others. `tracks` are `ways` in the frame of `line`.
fn fits(
    ways: &[&OsmWay],
    tracks: &[Vec<(f64, f64)>],
    (line, width_m): (&[(f64, f64)], f32),
    frame: &LocalFrame,
) -> bool {
    let half = 0.5 * f64::from(width_m);
    let main = MAIN_SPAN_FRACTION * longest_m(ways, frame);
    let mut main_span = ways
        .iter()
        .zip(tracks)
        .filter(|(w, _)| (is_through(w) || is_ramp(w)) && run_m(w, frame) >= main);
    let on_deck = |p: &(f64, f64)| dist_to_polyline(*p, line) <= half + MAX_WANDER_M;
    let under_way = |q: &(f64, f64)| {
        let near = |t: &Vec<(f64, f64)>| dist_to_polyline(*q, t) <= half + STATION_STEP_M;
        tracks.iter().any(near)
    };
    main_span.all(|(_, track)| track.iter().all(on_deck)) && line.iter().all(under_way)
}

/// Across-axis coordinate at which `track` first crosses the station at `u`.
fn crossing(track: &[(f64, f64)], u: f64) -> Option<f64> {
    track.windows(2).find_map(|pair| {
        let [a, b] = pair else { return None };
        ((a.0 - u) * (b.0 - u) <= 0.0 && a.0 != b.0)
            .then(|| a.1 + (b.1 - a.1) * (u - a.0) / (b.0 - a.0))
    })
}

/// The course the ways share: between neighbouring stations it turns by the median turn of
/// the ways crossing both, so a ramp peeling off or a way starting part-way does not pull it,
/// and it runs straight on where no way spans the gap.
fn course(tracks: &[Vec<(f64, f64)>], axis: &Axis) -> Course {
    let len = axis.length();
    let count = (len / STATION_STEP_M).ceil().max(1.0) as usize;
    let step = len / count as f64;
    let at: Vec<Vec<Option<f64>>> = (0..=count)
        .map(|k| {
            let u = axis.u0 + step * k as f64;
            tracks.iter().map(|t| crossing(t, u)).collect()
        })
        .collect();
    let mut v = vec![0.0];
    let mut turn = 0.0;
    for pair in at.windows(2) {
        let [here, next] = pair else { continue };
        let mut turns: Vec<f64> = here
            .iter()
            .zip(next)
            .filter_map(|(a, b)| Some((*b)? - (*a)?))
            .collect();
        turns.sort_by(f64::total_cmp);
        let mid = turns.len() / 2;
        turn = match (
            turns.get(mid),
            mid.checked_sub(1).and_then(|i| turns.get(i)),
        ) {
            (Some(hi), Some(lo)) if turns.len().is_multiple_of(2) => 0.5 * (lo + hi),
            (Some(m), _) => *m,
            (None, _) => turn,
        };
        v.push(v.last().copied().unwrap_or(0.0) + turn);
    }
    Course {
        u0: axis.u0,
        step,
        v,
    }
}

/// Share of the stations crossed by `tracks` that belong to a way holding its offset from
/// `course` within [`MAX_WANDER_M`].
fn following(tracks: &[Vec<(f64, f64)>], course: &Course) -> f64 {
    let (mut held, mut all) = (0_usize, 0_usize);
    for track in tracks {
        let offsets: Vec<f64> = course
            .v
            .iter()
            .enumerate()
            .filter_map(|(k, v)| Some(crossing(track, course.u0 + course.step * k as f64)? - v))
            .collect();
        let n = offsets.len() as f64;
        let mean = offsets.iter().sum::<f64>() / n.max(1.0);
        let wander = (offsets.iter().map(|o| (o - mean).powi(2)).sum::<f64>() / n.max(1.0)).sqrt();
        all += offsets.len();
        if wander <= MAX_WANDER_M {
            held += offsets.len();
        }
    }
    held as f64 / (all.max(1) as f64)
}

/// `track` without the vertices lying within [`SIMPLIFY_TOL_M`] of the line through the
/// vertices kept around them.
pub(super) fn simplified(track: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let Some(last) = track.len().checked_sub(1) else {
        return Vec::new();
    };
    let mut keep = vec![false; track.len()];
    let mut pending = vec![(0, last)];
    while let Some((i, j)) = pending.pop() {
        for end in [i, j] {
            if let Some(slot) = keep.get_mut(end) {
                *slot = true;
            }
        }
        let (Some(&a), Some(&b)) = (track.get(i), track.get(j)) else {
            continue;
        };
        let (du, dv) = (b.0 - a.0, b.1 - a.1);
        let chord = du.hypot(dv).max(f64::MIN_POSITIVE);
        let off = |p: &(f64, f64)| ((p.0 - a.0) * dv - (p.1 - a.1) * du).abs() / chord;
        let inner = track.get(i + 1..j).unwrap_or(&[]);
        let far = inner
            .iter()
            .enumerate()
            .max_by(|x, y| off(x.1).total_cmp(&off(y.1)));
        if let Some((k, p)) = far
            && off(p) > SIMPLIFY_TOL_M
        {
            pending.push((i, i + 1 + k));
            pending.push((i + 1 + k, j));
        }
    }
    track
        .iter()
        .zip(keep)
        .filter_map(|(p, kept)| kept.then_some(*p))
        .collect()
}
