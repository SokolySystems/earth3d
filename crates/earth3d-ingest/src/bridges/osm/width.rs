//! Deck width from the ways a bridge carries (carriageways, tram, cycle and foot ways).

use crate::bridges::axis::Axis;
use crate::bridges::typology::class_width_m;
use crate::local_frame::LocalFrame;
use crate::osm_infra::OsmWay;

/// Ends of a span fan out into ramps; only this central share of the axis decides the width.
const CENTRAL_MARGIN: f64 = 0.2;
/// Longest sampling step; short spans are sampled finer so they still yield a cross-section.
const SAMPLE_STEP_M: f64 = 10.0;
/// Ways that wander laterally more than this are ramps diverging from the main axis.
const MAX_LATERAL_STD_M: f64 = 8.0;
const MIN_SAMPLES: usize = 3;
const MIN_WIDTH_M: f32 = 5.0;
const MAX_WIDTH_M: f32 = 80.0;

/// Ways whose edges are further apart than this belong to different structures.
const MAX_GAP_M: f64 = 6.0;

#[cfg(test)]
mod tests;

struct Carried {
    v: f64,
    width: f64,
    /// Sampled length inside the central span, used to pick the dominant contiguous group.
    len: f64,
}

impl Carried {
    fn lo(&self) -> f64 {
        self.v - self.width * 0.5
    }
    fn hi(&self) -> f64 {
        self.v + self.width * 0.5
    }
}

/// Outer-edge span of the carried ways in the central part of the bridge; link ramps and ways that
/// wander laterally are not part of the cross-section.
pub(super) fn deck_width(deck_ways: &[&OsmWay], axis: &Axis, frame: &LocalFrame) -> f32 {
    let carried: Vec<Carried> = deck_ways
        .iter()
        .filter_map(|w| central_lateral(w, axis, frame))
        .collect();
    if carried.is_empty() {
        return MIN_WIDTH_M;
    }
    let (lo, hi) = dominant_span(carried);
    ((hi - lo) as f32).clamp(MIN_WIDTH_M, MAX_WIDTH_M)
}

/// Lateral extent of the contiguous run of ways (no gap above [`MAX_GAP_M`]) carrying the most
/// length, so a neighbouring street or structure that merely lies close is not counted.
fn dominant_span(mut carried: Vec<Carried>) -> (f64, f64) {
    carried.sort_by(|a, b| a.lo().total_cmp(&b.lo()));
    let mut best = (0.0, 0.0, f64::NEG_INFINITY);
    let mut cur: Option<(f64, f64, f64)> = None;
    for c in &carried {
        cur = match cur {
            Some((lo, hi, w)) if c.lo() - hi <= MAX_GAP_M => Some((lo, hi.max(c.hi()), w + c.len)),
            done => {
                if let Some(g) = done.filter(|g| g.2 > best.2) {
                    best = g;
                }
                Some((c.lo(), c.hi(), c.len))
            }
        };
    }
    if let Some(g) = cur.filter(|g| g.2 > best.2) {
        best = g;
    }
    (best.0, best.1)
}

fn central_lateral(way: &OsmWay, axis: &Axis, frame: &LocalFrame) -> Option<Carried> {
    let len = axis.length();
    let step = (len / 8.0).clamp(1.0, SAMPLE_STEP_M);
    let mut vs: Vec<f64> = Vec::new();
    for pair in way.geom.windows(2) {
        let (a, b) = (frame.to_xy(*pair.first()?), frame.to_xy(*pair.get(1)?));
        let seg = (b.0 - a.0).hypot(b.1 - a.1);
        let steps = (seg / step).ceil().max(1.0) as usize;
        for k in 0..steps {
            let t = (k as f64) / (steps as f64);
            let (u, v) = axis.to_uv((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            if u - axis.u0 >= CENTRAL_MARGIN * len && axis.u1 - u >= CENTRAL_MARGIN * len {
                vs.push(v);
            }
        }
    }
    if vs.len() < MIN_SAMPLES {
        return None;
    }
    if way.tag("highway").is_some_and(|h| h.ends_with("_link")) {
        return None;
    }
    let n = vs.len() as f64;
    let mean = vs.iter().sum::<f64>() / n;
    let std = (vs.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt();
    (std <= MAX_LATERAL_STD_M).then(|| Carried {
        v: mean,
        width: f64::from(class_width_m(way)),
        len: n * step,
    })
}
