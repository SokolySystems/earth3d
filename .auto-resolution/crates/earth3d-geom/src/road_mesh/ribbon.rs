//! Single-centreline ribbon extrusion with mitred joins.

use earth3d_core::{RoadSegment, geodetic_to_enu};
use glam::{Vec2, Vec3};

use super::{MITRE_LIMIT, ROAD_BASE_LIFT_M, RoadMesh, viewer_ground_m};

/// Left-hand unit normal of a 2D direction (east, north).
fn left_of(d: Vec2) -> Vec2 {
    Vec2::new(-d.y, d.x)
}

/// Mitre offset (unit direction × length factor) at vertex `i` of `pts`.
fn mitre_at(pts: &[Vec2], i: usize) -> Option<Vec2> {
    let prev = i.checked_sub(1).and_then(|k| pts.get(k));
    let here = pts.get(i)?;
    let next = pts.get(i.wrapping_add(1));
    let d_in = prev.map(|p| (*here - *p).normalize_or_zero());
    let d_out = next.map(|n| (*n - *here).normalize_or_zero());
    let (n_in, n_out) = match (d_in, d_out) {
        (Some(a), Some(b)) => (left_of(a), left_of(b)),
        (Some(a), None) => (left_of(a), left_of(a)),
        (None, Some(b)) => (left_of(b), left_of(b)),
        (None, None) => return None,
    };
    let sum = n_in + n_out;
    if sum.length_squared() < 1e-6 {
        return Some(n_in);
    }
    let m = sum.normalize();
    let cos_half = m.dot(n_in).max(1.0 / MITRE_LIMIT);
    Some(m / cos_half)
}

/// Per-vertex streams besides position and normal.
struct VertexAttrs {
    rgba: [u8; 4],
    uv0: [f32; 2],
    uv1: [f32; 2],
    uv2: [f32; 2],
}

fn push_vertex(mesh: &mut RoadMesh, pos: Vec3, normal: Vec3, attrs: &VertexAttrs) {
    mesh.positions.push(pos.to_array());
    mesh.normals.push(normal.to_array());
    mesh.colors.push(attrs.rgba);
    mesh.uv0.push(attrs.uv0);
    mesh.uv1.push(attrs.uv1);
    mesh.uv2.push(attrs.uv2);
}

/// Appends an upward-facing triangle, flipping winding if needed (single-sided material).
fn push_up_triangle(mesh: &mut RoadMesh, a: u32, b: u32, c: u32) {
    let (Some(pa), Some(pb), Some(pc)) = (
        mesh.positions.get(a as usize),
        mesh.positions.get(b as usize),
        mesh.positions.get(c as usize),
    ) else {
        return;
    };
    let e = Vec3::from(*pb) - Vec3::from(*pa);
    let f = Vec3::from(*pc) - Vec3::from(*pa);
    let cross_y = e.z * f.x - e.x * f.z;
    if cross_y.abs() < 1e-9 {
        return;
    }
    if cross_y > 0.0 {
        mesh.indices.extend_from_slice(&[a, b, c]);
    } else {
        mesh.indices.extend_from_slice(&[a, c, b]);
    }
}

/// Extrudes `road` into `mesh` around ENU `origin`; returns the `(min, max)` vertex height in
/// metres above the ellipsoid, or `None` if the centreline is degenerate.
pub fn append_road_ribbon(
    road: &RoadSegment,
    origin: (f64, f64, f64),
    mesh: &mut RoadMesh,
) -> Option<(f32, f32)> {
    if road.points.len() < 2 {
        return None;
    }
    let lift = ROAD_BASE_LIFT_M + road.class.stack_lift_m();
    // A deck surface is kept as modelled; only terrain heights follow the viewer's ground rule.
    let heights: Vec<f32> = (0..road.points.len())
        .map(|i| match road.elev_m.get(i).copied() {
            Some(deck) if road.on_structure => deck + lift,
            ground => viewer_ground_m(ground) + lift,
        })
        .collect();
    let enu: Vec<[f64; 3]> = road
        .points
        .iter()
        .zip(&heights)
        .map(|(p, h)| geodetic_to_enu(p.lon, p.lat, f64::from(*h), origin))
        .collect();
    let flat: Vec<Vec2> = enu
        .iter()
        .map(|p| Vec2::new(p[0] as f32, p[1] as f32))
        .collect();
    let rgb = road.class.base_rgb();
    let rgba = [rgb[0], rgb[1], rgb[2], 255];
    let (paint_code, lane_code) = road.paint().encode();
    // The lane code is decoded per fragment, so it must be constant across a triangle: where
    // the shared edges change, the vertex pair is doubled and each stretch keeps its own code.
    let last_stretch = road.points.len().saturating_sub(2);
    let stretch_code =
        |k: usize| lane_code + road.shared_edges_along(k.min(last_stretch)).lane_code();
    let mut starts: Vec<u32> = Vec::with_capacity(road.points.len());
    let mut ends: Vec<u32> = Vec::with_capacity(road.points.len());

    let mut v = road.v_start_m;
    for (i, p) in enu.iter().enumerate() {
        if let (Some(a), Some(b)) = (i.checked_sub(1).and_then(|k| flat.get(k)), flat.get(i)) {
            v += a.distance(*b);
        }
        let half = road.half_width_at(i);
        let m = mitre_at(&flat, i)? * half;
        let up = p[2] as f32;
        let center = Vec2::new(p[0] as f32, p[1] as f32);
        let (l, r) = (center + m, center - m);
        let normal = slope_normal(&enu, i);
        let mut push_pair = |code: f32| -> Option<u32> {
            let at = u32::try_from(mesh.positions.len()).ok()?;
            let mut attrs = VertexAttrs {
                rgba,
                uv0: [-half, v],
                uv1: [half, paint_code],
                uv2: [code, road.lanes.travel_half_m(half)],
            };
            push_vertex(mesh, Vec3::new(l.x, up, -l.y), normal, &attrs);
            attrs.uv0 = [half, v];
            push_vertex(mesh, Vec3::new(r.x, up, -r.y), normal, &attrs);
            Some(at)
        };
        let (before, after) = (stretch_code(i.saturating_sub(1)), stretch_code(i));
        let end = push_pair(before)?;
        ends.push(end);
        starts.push(if i > 0 && after != before {
            push_pair(after)?
        } else {
            end
        });
    }
    for (l0, l1) in starts.iter().zip(ends.iter().skip(1)) {
        let (r0, r1) = (l0 + 1, l1 + 1);
        push_up_triangle(mesh, *l0, r0, *l1);
        push_up_triangle(mesh, *l1, r0, r1);
    }
    let lo = heights.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = heights.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    Some((lo, hi))
}

/// Normal tilted by the along-track grade (cross-slope of the ribbon is flat).
fn slope_normal(enu: &[[f64; 3]], i: usize) -> Vec3 {
    let a = enu.get(i.saturating_sub(1)).or_else(|| enu.get(i));
    let b = enu.get(i.wrapping_add(1)).or_else(|| enu.get(i));
    let (Some(a), Some(b)) = (a, b) else {
        return Vec3::Y;
    };
    let t = Vec3::new(
        (b[0] - a[0]) as f32,
        (b[2] - a[2]) as f32,
        -(b[1] - a[1]) as f32,
    );
    let side = Vec3::new(-t.z, 0.0, t.x);
    let n = side.cross(t).normalize_or_zero();
    if n.y < 0.0 {
        -n
    } else if n == Vec3::ZERO {
        Vec3::Y
    } else {
        n
    }
}

#[cfg(test)]
mod tests;
