//! Centre line of a girder bridge along the ways it carries. A viaduct that bends leaves the
//! straight axis fitted through its vertices; its deck is laid on the carriageways instead.

use earth3d_core::LonLat;

use super::width::{
    carried_ways, coverage, holds_axis, settled_span, span, straight_width, width_of,
};
use crate::bridges::axis::Axis;
use crate::local_frame::LocalFrame;
use crate::osm_infra::OsmWay;

#[cfg(test)]
mod tests;

const STATION_STEP_M: f64 = 10.0;
/// A bridge whose carriageways bend less than this off the chord between their ends keeps the
/// straight axis.
const MIN_BEND_M: f64 = 3.0;
/// A way belongs to the cross-section while its offset from the shared course varies less than
/// this (standard deviation); paths and ramps leaving the deck vary more.
const MAX_WANDER_M: f64 = 2.5;
/// Share of the ways' length that must hold a constant offset from the course for the deck to
/// take it: ways curving apart have a course between them that none of them runs along.
const MIN_FOLLOWING: f64 = 0.5;
/// Share of the central span the cross-section along the course must run along: a course held
/// over a short stretch only is pieced together across the gaps and is not the deck's line.
const MIN_COVERAGE: f64 = 0.5;
/// The course moves a deck, it does not add to what the deck carries: where the straight axis
/// accounts for every way of the cross-section found along the course, a cross-section wider
/// than the straight one by more than this factor and [`WIDENING_MARGIN_M`] has taken in a
/// neighbouring structure, and the deck keeps the straight axis.
const MAX_WIDENING: f32 = 1.3;
const WIDENING_MARGIN_M: f32 = 2.0;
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

/// Centre line through the carriageways of `deck_ways`, or `None` when they bend less than
/// [`MIN_BEND_M`] between the ends of `axis`, do not share one course, hold it over less than
/// [`MIN_COVERAGE`] of the central span, or span materially more
/// than a cross-section the straight axis accounts for. Ways the bend hides from the straight
/// axis leave nothing to compare with; the deck is then as wide as the ways of its main kind and
/// of the kinds running most of its length beside them.
pub(in crate::bridges) fn alignment(
    deck_ways: &[&OsmWay],
    axis: &Axis,
    frame: &LocalFrame,
) -> Option<Alignment> {
    let tracks: Vec<Vec<(f64, f64)>> = deck_ways
        .iter()
        .filter(|w| !w.tag("highway").is_some_and(|h| h.ends_with("_link")))
        .map(|w| w.geom.iter().map(|p| axis.to_uv(frame.to_xy(*p))).collect())
        .collect();
    let course = course(&tracks, axis);
    if course.bend() < MIN_BEND_M || following(&tracks, &course) < MIN_FOLLOWING {
        return None;
    }
    let carried = carried_ways(deck_ways, axis, frame, (&|u| course.at(u), MAX_WANDER_M));
    if carried.is_empty() || coverage(&carried, axis) < MIN_COVERAGE {
        return None;
    }
    let accounted = deck_ways
        .iter()
        .filter(|w| carried.iter().any(|c| c.is(w)))
        .all(|w| holds_axis(w, axis, frame));
    let (lo, hi) = match straight_width(deck_ways, axis, frame).filter(|_| accounted) {
        Some(straight) => {
            let (lo, hi) = span(&carried);
            if width_of(lo, hi) > MAX_WIDENING * straight + WIDENING_MARGIN_M {
                return None;
            }
            (lo, hi)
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
    Some(Alignment { line, width_m })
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
fn simplified(track: &[(f64, f64)]) -> Vec<(f64, f64)> {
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
