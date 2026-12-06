//! The path the carriageways leaving a tunnel mouth take across the ground.

use super::{STEP_M, Xy};

/// A ground carriageway ending this close to the mouth is the tunnel's own continuation.
const MOUTH_REACH_M: f64 = 4.0;
/// Pieces of one carriageway meet end to end within this distance.
const JOIN_M: f64 = 0.5;
/// Lateral deviation a straightened path may have from the carriageways it follows.
const SIMPLIFY_M: f64 = 0.4;
/// Most straight stretches a cutting is built from.
const MAX_LEGS: usize = 6;
/// Shortest path worth bending a cutting along.
const MIN_PATH_M: f64 = 6.0;

/// A portal mouth at the origin of its local metre frame.
pub(super) struct Site {
    /// Unit vector pointing into the tunnel.
    pub axis: Xy,
    pub half_w: f64,
    /// Longest approach to trace.
    pub limit: f64,
}

impl Site {
    /// `(metres outside the mouth, metres off the axis)` of `q`.
    fn outside_and_across(&self, q: Xy) -> (f64, f64) {
        (
            -(q.0 * self.axis.0 + q.1 * self.axis.1),
            (q.0 * self.axis.1 - q.1 * self.axis.0).abs(),
        )
    }

    /// Indices of the roads that continue out of the mouth, and the path midway between them
    /// from the mouth outward, sampled every [`STEP_M`]. The path ends where the carriageways
    /// part by more than the mouth is wide; `None` when no road leaves the mouth.
    pub(super) fn carriageway_path(&self, lines: &[Vec<Xy>]) -> (Vec<usize>, Option<Vec<Xy>>) {
        let mut own: Vec<usize> = Vec::new();
        let mut traces: Vec<Vec<Xy>> = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            for from_end in [false, true] {
                let tip = if from_end { line.last() } else { line.first() };
                let Some((out, across)) = tip.map(|q| self.outside_and_across(*q)) else {
                    continue;
                };
                if out.abs() > MOUTH_REACH_M || across > self.half_w + 0.5 || own.contains(&i) {
                    continue;
                }
                let before = own.len();
                own.push(i);
                let trace = resample(&self.follow(lines, i, from_end, &mut own));
                // A street that merely starts above the mouth and runs on over the tunnel is
                // not the tunnel's road.
                let leaves = trace
                    .get(2)
                    .is_some_and(|q| self.outside_and_across(*q).0 > STEP_M);
                if leaves {
                    traces.push(trace);
                } else {
                    own.truncate(before);
                }
            }
        }
        let longest = traces.iter().map(Vec::len).max().unwrap_or(0);
        traces.retain(|t| t.len() * 2 >= longest);
        let steps = traces.iter().map(Vec::len).min().unwrap_or(0);
        let mut path: Vec<Xy> = vec![(0.0, 0.0)];
        for k in 1..steps {
            let at: Vec<Xy> = traces.iter().filter_map(|t| t.get(k).copied()).collect();
            let n = at.len().max(1) as f64;
            let mean = (
                at.iter().map(|q| q.0).sum::<f64>() / n,
                at.iter().map(|q| q.1).sum::<f64>() / n,
            );
            let apart = at
                .iter()
                .any(|q| (q.0 - mean.0).hypot(q.1 - mean.1) > self.half_w);
            if apart {
                break;
            }
            path.push(mean);
        }
        let routed = (length(&path) >= MIN_PATH_M).then_some(path);
        (own, routed)
    }

    /// The centreline of road `start`, walked from the end at the mouth through the pieces it
    /// is cut into, for at most the traced length.
    fn follow(
        &self,
        lines: &[Vec<Xy>],
        start: usize,
        from_end: bool,
        own: &mut Vec<usize>,
    ) -> Vec<Xy> {
        let oriented = |i: usize, from_end: bool| -> Vec<Xy> {
            let mut pts = lines.get(i).cloned().unwrap_or_default();
            if from_end {
                pts.reverse();
            }
            pts
        };
        let mut out = oriented(start, from_end);
        while length(&out) < self.limit {
            let (Some(&tail), Some(&prev)) = (
                out.last(),
                out.len().checked_sub(2).and_then(|k| out.get(k)),
            ) else {
                break;
            };
            let heading = unit((tail.0 - prev.0, tail.1 - prev.1));
            // Where the carriageway forks, the branch that runs straightest on is its continuation.
            let mut best: Option<(f64, usize, bool)> = None;
            for (j, next) in lines.iter().enumerate() {
                if own.contains(&j) || next.len() < 2 {
                    continue;
                }
                for from_end in [false, true] {
                    let pts = oriented(j, from_end);
                    let (Some(&a), Some(&b)) = (pts.first(), pts.get(1)) else {
                        continue;
                    };
                    if (a.0 - tail.0).hypot(a.1 - tail.1) > JOIN_M {
                        continue;
                    }
                    let dir = unit((b.0 - a.0, b.1 - a.1));
                    let straight = dir.0 * heading.0 + dir.1 * heading.1;
                    if best.is_none_or(|(s, _, _)| straight > s) {
                        best = Some((straight, j, from_end));
                    }
                }
            }
            let Some((straight, j, from_end)) = best else {
                break;
            };
            if straight <= 0.0 {
                break;
            }
            own.push(j);
            out.extend(oriented(j, from_end).into_iter().skip(1));
        }
        out
    }
}

fn unit(v: Xy) -> Xy {
    let len = v.0.hypot(v.1);
    if len > 0.0 {
        (v.0 / len, v.1 / len)
    } else {
        (0.0, 0.0)
    }
}

/// Length of a polyline in metres.
pub(super) fn length(path: &[Xy]) -> f64 {
    path.windows(2)
        .map(|w| match w {
            [a, b] => (b.0 - a.0).hypot(b.1 - a.1),
            _ => 0.0,
        })
        .sum()
}

/// Point and unit direction of travel at distance `d` along `path`.
pub(super) fn point_at(path: &[Xy], d: f64) -> Option<(Xy, Xy)> {
    let mut left = d.max(0.0);
    let mut last = None;
    for w in path.windows(2) {
        let [a, b] = w else { continue };
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        if len <= 0.0 {
            continue;
        }
        let dir = ((b.0 - a.0) / len, (b.1 - a.1) / len);
        if left <= len {
            return Some(((a.0 + dir.0 * left, a.1 + dir.1 * left), dir));
        }
        left -= len;
        last = Some((*b, dir));
    }
    last
}

/// `path` sampled every [`STEP_M`] from its start.
fn resample(path: &[Xy]) -> Vec<Xy> {
    let total = length(path);
    let steps = (total / STEP_M).floor() as usize;
    (0..=steps)
        .filter_map(|k| point_at(path, k as f64 * STEP_M).map(|(q, _)| q))
        .collect()
}

/// The first `len` metres of `path`.
pub(super) fn truncate(path: &[Xy], len: f64) -> Vec<Xy> {
    let mut out: Vec<Xy> = Vec::new();
    let mut run = 0.0;
    for (i, q) in path.iter().enumerate() {
        let Some(prev) = i.checked_sub(1).and_then(|k| path.get(k)) else {
            out.push(*q);
            continue;
        };
        let seg = (q.0 - prev.0).hypot(q.1 - prev.1);
        if run + seg >= len {
            let t = if seg > 0.0 { (len - run) / seg } else { 0.0 };
            out.push((prev.0 + (q.0 - prev.0) * t, prev.1 + (q.1 - prev.1) * t));
            return out;
        }
        run += seg;
        out.push(*q);
    }
    out
}

/// `path` reduced to at most [`MAX_LEGS`] straight stretches that stay within a growing
/// tolerance of it, so a straight approach is one stretch and a curving one a few.
pub(super) fn simplify(path: &[Xy]) -> Vec<Xy> {
    let mut tolerance = SIMPLIFY_M;
    loop {
        let mut keep = vec![false; path.len()];
        if let (Some(first), Some(last)) = (keep.first_mut(), path.len().checked_sub(1)) {
            *first = true;
            if let Some(slot) = keep.get_mut(last) {
                *slot = true;
            }
            mark(path, 0, last, tolerance, &mut keep);
        }
        let out: Vec<Xy> = path
            .iter()
            .zip(&keep)
            .filter_map(|(q, k)| k.then_some(*q))
            .collect();
        if out.len() <= MAX_LEGS + 1 {
            return out;
        }
        tolerance *= 1.5;
    }
}

/// Keeps the vertex of `path[lo..=hi]` furthest from the chord while it exceeds `tolerance`.
fn mark(path: &[Xy], lo: usize, hi: usize, tolerance: f64, keep: &mut [bool]) {
    let (Some(&a), Some(&b)) = (path.get(lo), path.get(hi)) else {
        return;
    };
    let mut worst = (tolerance, None);
    for k in lo + 1..hi {
        let Some(&q) = path.get(k) else { continue };
        let d = super::seg_dist(q, a, b);
        if d > worst.0 {
            worst = (d, Some(k));
        }
    }
    if let Some(k) = worst.1 {
        if let Some(slot) = keep.get_mut(k) {
            *slot = true;
        }
        mark(path, lo, k, tolerance, keep);
        mark(path, k, hi, tolerance, keep);
    }
}
