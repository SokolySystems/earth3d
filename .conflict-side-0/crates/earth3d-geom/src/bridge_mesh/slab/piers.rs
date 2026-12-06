//! Piers of a slab deck: placed along its carried ways but sized to the whole slab above them,
//! so ways side by side stand on one pier instead of one each.

use glam::{Vec2, Vec3};

use super::surface::Line;
use super::{Layout, SLAB_DROP_M, world};
use crate::bridge_mesh::generic::{EMBANKMENT_MAX_M, SEABED_FLOOR_M, WATER_LEVEL_M};
use crate::bridge_mesh::shape::{push_column, push_oriented_box, shade};
use crate::mesh::BuildingMesh;

const TARGET_SPAN_M: f32 = 38.0;
const CAP_H_M: f32 = 1.5;
/// Slab overhang beyond each end of a pier cap.
const CAP_INSET_M: f32 = 0.6;
/// A station this close to a standing pier's cap is carried by that pier.
const SHARED_PIER_REACH_M: f32 = 12.0;

/// A pier cap across the slab: centre, lateral unit vector and length.
struct Cap {
    centre: Vec2,
    across: Vec2,
    length: f32,
}

impl Cap {
    fn distance(&self, p: Vec2) -> f32 {
        let t = (p - self.centre)
            .dot(self.across)
            .clamp(-0.5 * self.length, 0.5 * self.length);
        (self.centre + self.across * t).distance(p)
    }
}

/// Stretch of the footprint through `at` along `across`, as offsets from `at`.
fn cross_extent(layout: &Layout, at: Vec2, across: Vec2) -> Option<(f32, f32)> {
    let mut lo = f32::NEG_INFINITY;
    let mut hi = f32::INFINITY;
    for ring in layout.shapes.iter().flatten() {
        for (i, a) in ring.iter().enumerate() {
            let b = ring.get((i + 1) % ring.len()).unwrap_or(a);
            let (a, b) = (
                Vec2::new(a[0] as f32, a[1] as f32) - at,
                Vec2::new(b[0] as f32, b[1] as f32) - at,
            );
            let d = b - a;
            let det = across.perp_dot(d);
            if det.abs() < 1e-6 {
                continue;
            }
            let u = a.perp_dot(across) / det;
            if !(0.0..=1.0).contains(&u) {
                continue;
            }
            let t = a.perp_dot(d) / det;
            if t < 0.0 {
                lo = lo.max(t);
            } else {
                hi = hi.min(t);
            }
        }
    }
    (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
}

/// Stations along `line` between its ends, one per target span.
fn stations(line: &Line) -> Vec<(Vec2, Vec2)> {
    let mut cum = vec![0.0_f32];
    for pair in line.pts.windows(2) {
        let [a, b] = pair else { continue };
        cum.push(cum.last().copied().unwrap_or(0.0) + a.distance(*b));
    }
    let total = cum.last().copied().unwrap_or(0.0);
    let spans = ((total / TARGET_SPAN_M).ceil() as usize).max(1);
    (1..spans)
        .filter_map(|k| {
            let s = total * (k as f32) / (spans as f32);
            let i = cum
                .iter()
                .rposition(|c| *c <= s)?
                .min(cum.len().checked_sub(2)?);
            let (a, b) = (*line.pts.get(i)?, *line.pts.get(i + 1)?);
            let (ca, cb) = (*cum.get(i)?, *cum.get(i + 1)?);
            let t = if cb > ca { (s - ca) / (cb - ca) } else { 0.0 };
            let along = (b - a).normalize_or_zero();
            Some((a.lerp(b, t), Vec2::new(along.y, -along.x)))
        })
        .collect()
}

/// Returns whether the slab stands high enough at `cap` for a pier.
fn append_pier(
    layout: &Layout,
    cap: &Cap,
    rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) -> bool {
    let surface = layout.surface();
    let ground = surface
        .ground_at(cap.centre)
        .max(SEABED_FLOOR_M - layout.origin_alt);
    let bottom = surface.deck_at(cap.centre) - SLAB_DROP_M - layout.thick;
    if bottom - ground <= EMBANKMENT_MAX_M {
        return false;
    }
    let right = Vec3::new(cap.across.x, 0.0, -cap.across.y);
    let fwd = Vec3::Y.cross(right).normalize_or_zero();
    let col_top = bottom - CAP_H_M;
    let height = col_top - ground + 1.2;
    let mid = 0.5 * (col_top + ground - 1.2);
    let columns: &[f32] = if cap.length >= 18.0 {
        &[-0.26, 0.26]
    } else {
        &[0.0]
    };
    let col_w = if columns.len() > 1 {
        2.2
    } else {
        (cap.length * 0.3).clamp(1.0, 4.5)
    };
    let depth = if cap.length < 5.0 { 1.2 } else { 2.8 };
    for c in columns {
        let at = cap.centre + cap.across * (c * cap.length);
        push_column(
            mesh,
            world(at, mid),
            (right, Vec3::Y, fwd),
            (col_w, height, depth),
            rgba,
            fid,
        );
    }
    push_oriented_box(
        mesh,
        world(cap.centre, col_top + CAP_H_M * 0.5),
        right,
        Vec3::Y,
        fwd,
        cap.length,
        CAP_H_M,
        depth + 0.6,
        shade(rgba, -8),
        fid,
    );
    if ground + layout.origin_alt > WATER_LEVEL_M {
        return true;
    }
    push_oriented_box(
        mesh,
        world(cap.centre, ground + 0.4),
        right,
        Vec3::Y,
        fwd,
        cap.length * 0.6 + col_w,
        1.6,
        depth + 1.6,
        shade(rgba, 18),
        fid,
    );
    true
}

/// Piers under the slab wherever it stands too high over the terrain for approach fill;
/// returns how many were built.
pub(super) fn append_piers(
    layout: &Layout,
    trim: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) -> usize {
    let rgba = shade(trim, 14);
    let mut built = 0_usize;
    let mut standing: Vec<Cap> = Vec::new();
    for line in &layout.lines {
        for (at, across) in stations(line) {
            if standing
                .iter()
                .any(|cap| cap.distance(at) <= SHARED_PIER_REACH_M)
            {
                continue;
            }
            let Some((lo, hi)) = cross_extent(layout, at, across) else {
                continue;
            };
            let length = (hi - lo - 2.0 * CAP_INSET_M).max(1.0);
            let cap = Cap {
                centre: at + across * (0.5 * (lo + hi)),
                across,
                length,
            };
            if append_pier(layout, &cap, rgba, fid, mesh) {
                built = built.wrapping_add(1);
            }
            standing.push(cap);
        }
    }
    built
}
