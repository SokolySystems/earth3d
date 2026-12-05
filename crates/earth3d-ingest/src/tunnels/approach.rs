//! Routes each portal's approach cutting along the ground carriageways that leave its mouth, and
//! ends it short of any surface street that crosses it.

mod trace;

use earth3d_core::{RoadSegment, TunnelPortalSpec};

use crate::local_frame::LocalFrame;

/// Longest open-cut approach drawn outside a portal.
pub(super) const MAX_APPROACH_M: f32 = 60.0;
const MIN_APPROACH_M: f64 = 10.0;
const STEP_M: f64 = 2.0;
/// Streets running within this angle of the cutting are its own surface continuation, not a crossing.
const CROSSING_MIN_DEG: f64 = 30.0;
/// Clear gap left between the wing-wall end and the crossing street's edge.
const CLEARANCE_M: f64 = 1.5;
/// Roads further than this from the mouth cannot touch its approach.
const NEARBY_M: f64 = 160.0;

type Xy = (f64, f64);

/// Lays each portal's approach along the carriageways that continue out of its mouth (a mouth
/// with none keeps a straight approach on the tunnel axis) and shortens it so it ends before the
/// first other ground road that crosses it.
pub fn trim_approaches(portals: &mut [TunnelPortalSpec], roads: &[RoadSegment]) {
    for p in portals {
        let frame = LocalFrame::new(p.portal_coord);
        let limit = f64::from(p.approach_len_m.min(MAX_APPROACH_M));
        let (hs, hc) = f64::from(p.heading_deg).to_radians().sin_cos();
        let lines: Vec<Vec<Xy>> = roads
            .iter()
            .map(|r| {
                let line: Vec<Xy> = r.points.iter().map(|q| frame.to_xy(*q)).collect();
                if line.iter().any(|q| q.0.hypot(q.1) <= NEARBY_M) {
                    line
                } else {
                    Vec::new()
                }
            })
            .collect();
        let site = trace::Site {
            axis: (hs, hc),
            half_w: f64::from(p.width_m) * 0.5,
            limit,
        };
        let (own, routed) = site.carriageway_path(&lines);
        let path = routed.as_ref().map_or_else(
            || vec![(0.0, 0.0), (-hs * limit, -hc * limit)],
            |traced| trace::truncate(traced, limit),
        );
        let total = trace::length(&path);
        let stop = crossing_distance(&path, roads, &lines, &own).unwrap_or(total);
        let len = total.min(stop.max(MIN_APPROACH_M.min(limit)));
        p.approach_len_m = len as f32;
        p.approach_path = if routed.is_some() {
            trace::simplify(&trace::truncate(&path, len))
                .into_iter()
                .map(|q| frame.to_lonlat(q.0, q.1))
                .collect()
        } else {
            Vec::new()
        };
    }
}

/// Distance along `path` at which the wall would first touch the edge of a street crossing it.
/// The carriageways the path follows (`own`) are the approach itself, not crossings.
fn crossing_distance(
    path: &[Xy],
    roads: &[RoadSegment],
    lines: &[Vec<Xy>],
    own: &[usize],
) -> Option<f64> {
    let total = trace::length(path);
    let mut d = STEP_M;
    while d <= total {
        let (q, dir) = trace::point_at(path, d)?;
        for (i, (road, line)) in roads.iter().zip(lines).enumerate() {
            if own.contains(&i) {
                continue;
            }
            for (k, w) in line.windows(2).enumerate() {
                let [a, b] = w else { continue };
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len = dx.hypot(dy);
                if len < 1e-3 || !crosses(dir, (dx / len, dy / len)) {
                    continue;
                }
                if seg_dist(q, *a, *b) <= f64::from(road.half_width_at(k)) + CLEARANCE_M {
                    return Some(d);
                }
            }
        }
        d += STEP_M;
    }
    None
}

fn crosses(axis: Xy, dir: Xy) -> bool {
    let cos = (axis.0 * dir.0 + axis.1 * dir.1).abs().min(1.0);
    cos.acos().to_degrees() >= CROSSING_MIN_DEG
}

fn seg_dist(p: Xy, a: Xy, b: Xy) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0);
    (a.0 + dx * t - p.0).hypot(a.1 + dy * t - p.1)
}
