//! Wing walls and approach roadway stop short of any surface street that crosses the tunnel axis.

use earth3d_core::{RoadSegment, TunnelPortalSpec};

use crate::local_frame::LocalFrame;

/// Longest open-cut approach drawn outside a portal.
pub(super) const MAX_APPROACH_M: f32 = 60.0;
const MIN_APPROACH_M: f32 = 10.0;
const STEP_M: f64 = 2.0;
/// Streets running within this angle of the tunnel axis are its own surface continuation, not a crossing.
const CROSSING_MIN_DEG: f64 = 30.0;
/// Clear gap left between the wing-wall end and the crossing street's edge.
const CLEARANCE_M: f64 = 1.5;

/// Shortens each portal's approach so it ends before the first ground road that crosses the axis.
pub fn trim_approaches(portals: &mut [TunnelPortalSpec], roads: &[RoadSegment]) {
    for p in portals {
        let limit = p.approach_len_m.min(MAX_APPROACH_M);
        p.approach_len_m = crossing_distance(p, roads).map_or(limit, |d| {
            limit.min(d as f32).max(MIN_APPROACH_M.min(limit))
        });
    }
}

/// Distance outside the mouth at which the wall would first touch a crossing street's edge.
fn crossing_distance(p: &TunnelPortalSpec, roads: &[RoadSegment]) -> Option<f64> {
    let frame = LocalFrame::new(p.portal_coord);
    let (hs, hc) = f64::from(p.heading_deg).to_radians().sin_cos();
    let axis = (hs, hc);
    let reach = f64::from(MAX_APPROACH_M);
    let mut best: Option<f64> = None;
    for road in roads {
        let pts: Vec<(f64, f64)> = road.points.iter().map(|q| frame.to_xy(*q)).collect();
        for (i, w) in pts.windows(2).enumerate() {
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else {
                continue;
            };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = dx.hypot(dy);
            if len < 1e-3 || !crosses_axis(axis, (dx / len, dy / len)) {
                continue;
            }
            let edge = f64::from(road.half_width_at(i)) + CLEARANCE_M;
            let mut d = STEP_M;
            while d <= reach {
                let q = (-axis.0 * d, -axis.1 * d);
                if seg_dist(q, *a, *b) <= edge {
                    best = Some(best.map_or(d, |c| c.min(d)));
                    break;
                }
                d += STEP_M;
            }
        }
    }
    best
}

fn crosses_axis(axis: (f64, f64), dir: (f64, f64)) -> bool {
    let cos = (axis.0 * dir.0 + axis.1 * dir.1).abs().min(1.0);
    cos.acos().to_degrees() >= CROSSING_MIN_DEG
}

fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0);
    (a.0 + dx * t - p.0).hypot(a.1 + dy * t - p.1)
}
