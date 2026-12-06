//! Parametric 3D roof geometry synthesis (`Flat`, `Pyramidal`, `Gabled`, `Hipped`, `Skillion`, `Dome`).

use earth3d_core::{MeshSurfaceKind, RoofShape};
use glam::{Vec2, Vec3};

use crate::mesh::BuildingMesh;

/// Appends roof triangles to `mesh` according to `shape`.
#[allow(clippy::too_many_arguments)]
pub fn append_roof_geometry(
    ring_en: &[[f32; 2]],
    holes_en: &[Vec<[f32; 2]>],
    eave_y: f32,
    peak_y: f32,
    shape: RoofShape,
    roof_dir_deg: Option<f32>,
    roof_rgba: [u8; 4],
    feature_id: u32,
    mesh: &mut BuildingMesh,
) {
    if peak_y <= eave_y + 0.05 || shape == RoofShape::Flat {
        append_flat_cap(ring_en, holes_en, eave_y, roof_rgba, feature_id, mesh);
        return;
    }

    match shape {
        RoofShape::Pyramidal | RoofShape::Dome => {
            append_pyramidal_roof(ring_en, eave_y, peak_y, roof_rgba, feature_id, mesh);
        }
        RoofShape::Gabled | RoofShape::Hipped | RoofShape::Gambrel | RoofShape::HalfHipped => {
            append_ridge_roof(
                ring_en,
                eave_y,
                peak_y,
                roof_dir_deg,
                roof_rgba,
                feature_id,
                mesh,
            );
        }
        RoofShape::Skillion => {
            append_skillion_roof(
                ring_en,
                holes_en,
                eave_y,
                peak_y,
                roof_dir_deg,
                roof_rgba,
                feature_id,
                mesh,
            );
        }
        RoofShape::Mansard | RoofShape::Round | RoofShape::Flat => {
            append_flat_cap(ring_en, holes_en, peak_y, roof_rgba, feature_id, mesh);
        }
    }
}

fn append_flat_cap(
    ring_en: &[[f32; 2]],
    holes_en: &[Vec<[f32; 2]>],
    y: f32,
    rgba: [u8; 4],
    feature_id: u32,
    mesh: &mut BuildingMesh,
) {
    let mut flat = Vec::with_capacity(ring_en.len() * 2);
    let mut hole_indices = Vec::with_capacity(holes_en.len());
    for pt in ring_en {
        flat.push(f64::from(pt[0]));
        flat.push(f64::from(pt[1]));
    }
    for hole in holes_en {
        hole_indices.push(flat.len() / 2);
        for pt in hole {
            flat.push(f64::from(pt[0]));
            flat.push(f64::from(pt[1]));
        }
    }
    let Ok(tris) = earcutr::earcut(&flat, &hole_indices, 2) else {
        return;
    };
    let Ok(base) = u32::try_from(mesh.positions.len()) else {
        return;
    };
    for &[ef, nf] in flat.as_chunks::<2>().0 {
        let e = ef as f32;
        let n = nf as f32;
        mesh.positions.push([e, y, -n]);
        mesh.normals.push([0.0, 1.0, 0.0]);
        mesh.colors.push(rgba);
        mesh.uvs.push([e * 0.1, n * 0.1]);
        mesh.feature_ids.push(feature_id);
    }
    for &[t0, t1, t2] in tris.as_chunks::<3>().0 {
        if let (Ok(a), Ok(b), Ok(c)) = (u32::try_from(t0), u32::try_from(t1), u32::try_from(t2))
            && let (Some(&va), Some(&vb), Some(&vc)) = (
                mesh.positions.get((base + a) as usize),
                mesh.positions.get((base + b) as usize),
                mesh.positions.get((base + c) as usize),
            )
        {
            let cross_y = (Vec3::from(vb) - Vec3::from(va))
                .cross(Vec3::from(vc) - Vec3::from(va))
                .y;
            if cross_y >= 0.0 {
                mesh.indices
                    .extend_from_slice(&[base + a, base + b, base + c]);
            } else {
                mesh.indices
                    .extend_from_slice(&[base + a, base + c, base + b]);
            }
            mesh.surface_kinds.push(MeshSurfaceKind::Roof);
        }
    }
}

fn append_pyramidal_roof(
    ring_en: &[[f32; 2]],
    eave_y: f32,
    peak_y: f32,
    rgba: [u8; 4],
    feature_id: u32,
    mesh: &mut BuildingMesh,
) {
    if ring_en.len() < 3 {
        return;
    }
    let (mut cx, mut cy) = (0.0_f32, 0.0_f32);
    for pt in ring_en {
        cx += pt[0];
        cy += pt[1];
    }
    let inv = 1.0 / (ring_en.len() as f32);
    let apex = Vec3::new(cx * inv, peak_y, -(cy * inv));

    for (idx, p0) in ring_en.iter().enumerate() {
        let next = if idx.wrapping_add(1) == ring_en.len() {
            0
        } else {
            idx.wrapping_add(1)
        };
        let Some(p1) = ring_en.get(next) else {
            continue;
        };
        let a = Vec3::new(p0[0], eave_y, -p0[1]);
        let b = Vec3::new(p1[0], eave_y, -p1[1]);
        push_tri(a, b, apex, rgba, feature_id, mesh);
    }
}

fn append_ridge_roof(
    ring_en: &[[f32; 2]],
    eave_y: f32,
    peak_y: f32,
    roof_dir_deg: Option<f32>,
    rgba: [u8; 4],
    feature_id: u32,
    mesh: &mut BuildingMesh,
) {
    if ring_en.len() < 3 {
        return;
    }
    let axis = dominant_axis_en(ring_en, roof_dir_deg);
    let perp = Vec2::new(-axis.y, axis.x);
    let (mut min_u, mut max_u, mut min_v, mut max_v) = (
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
    );
    for &[e, n] in ring_en {
        let p = Vec2::new(e, n);
        min_u = min_u.min(p.dot(axis));
        max_u = max_u.max(p.dot(axis));
        min_v = min_v.min(p.dot(perp));
        max_v = max_v.max(p.dot(perp));
    }
    let mid_v = 0.5 * (min_v + max_v);
    let r0_en = axis * (min_u + 0.1 * (max_u - min_u)) + perp * mid_v;
    let r1_en = axis * (max_u - 0.1 * (max_u - min_u)) + perp * mid_v;
    let r0 = Vec3::new(r0_en.x, peak_y, -r0_en.y);
    let r1 = Vec3::new(r1_en.x, peak_y, -r1_en.y);

    for (idx, p0) in ring_en.iter().enumerate() {
        let next = if idx.wrapping_add(1) == ring_en.len() {
            0
        } else {
            idx.wrapping_add(1)
        };
        let Some(p1) = ring_en.get(next) else {
            continue;
        };
        let mid_u = Vec2::new(0.5 * (p0[0] + p1[0]), 0.5 * (p0[1] + p1[1])).dot(axis);
        let apex = if (mid_u - min_u) < (max_u - mid_u) {
            r0
        } else {
            r1
        };
        push_tri(
            Vec3::new(p0[0], eave_y, -p0[1]),
            Vec3::new(p1[0], eave_y, -p1[1]),
            apex,
            rgba,
            feature_id,
            mesh,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn append_skillion_roof(
    ring_en: &[[f32; 2]],
    holes_en: &[Vec<[f32; 2]>],
    eave_y: f32,
    peak_y: f32,
    roof_dir_deg: Option<f32>,
    rgba: [u8; 4],
    feature_id: u32,
    mesh: &mut BuildingMesh,
) {
    let dir_rad = roof_dir_deg.unwrap_or(0.0).to_radians();
    let slope_dir = Vec2::new(dir_rad.sin(), dir_rad.cos());
    let mut min_d = f32::INFINITY;
    let mut max_d = f32::NEG_INFINITY;
    for &[e, n] in ring_en {
        let d = Vec2::new(e, n).dot(slope_dir);
        min_d = min_d.min(d);
        max_d = max_d.max(d);
    }
    let span = (max_d - min_d).max(1.0);
    let mut flat = Vec::with_capacity(ring_en.len() * 2);
    let mut hole_indices = Vec::with_capacity(holes_en.len());
    for pt in ring_en {
        flat.push(f64::from(pt[0]));
        flat.push(f64::from(pt[1]));
    }
    for hole in holes_en {
        hole_indices.push(flat.len() / 2);
        for pt in hole {
            flat.push(f64::from(pt[0]));
            flat.push(f64::from(pt[1]));
        }
    }
    let Ok(tris) = earcutr::earcut(&flat, &hole_indices, 2) else {
        return;
    };
    let Ok(base) = u32::try_from(mesh.positions.len()) else {
        return;
    };
    for &[ef, nf] in flat.as_chunks::<2>().0 {
        let e = ef as f32;
        let n = nf as f32;
        let t = ((Vec2::new(e, n).dot(slope_dir) - min_d) / span).clamp(0.0, 1.0);
        let y = eave_y + (peak_y - eave_y) * t;
        mesh.positions.push([e, y, -n]);
        mesh.normals.push([0.0, 1.0, 0.0]);
        mesh.colors.push(rgba);
        mesh.uvs.push([e * 0.1, n * 0.1]);
        mesh.feature_ids.push(feature_id);
    }
    for &[t0, t1, t2] in tris.as_chunks::<3>().0 {
        if let (Ok(a), Ok(b), Ok(c)) = (u32::try_from(t0), u32::try_from(t1), u32::try_from(t2))
            && let (Some(&va), Some(&vb), Some(&vc)) = (
                mesh.positions.get((base + a) as usize),
                mesh.positions.get((base + b) as usize),
                mesh.positions.get((base + c) as usize),
            )
        {
            let cross_y = (Vec3::from(vb) - Vec3::from(va))
                .cross(Vec3::from(vc) - Vec3::from(va))
                .y;
            if cross_y >= 0.0 {
                mesh.indices
                    .extend_from_slice(&[base + a, base + b, base + c]);
            } else {
                mesh.indices
                    .extend_from_slice(&[base + a, base + c, base + b]);
            }
            mesh.surface_kinds.push(MeshSurfaceKind::Roof);
        }
    }
}

fn dominant_axis_en(ring_en: &[[f32; 2]], roof_dir_deg: Option<f32>) -> Vec2 {
    if let Some(deg) = roof_dir_deg {
        let r = deg.to_radians();
        return Vec2::new(r.sin(), r.cos());
    }
    let mut best_len_sq = 0.0_f32;
    let mut best_dir = Vec2::X;
    for (idx, p0) in ring_en.iter().enumerate() {
        let next = if idx.wrapping_add(1) == ring_en.len() {
            0
        } else {
            idx.wrapping_add(1)
        };
        let Some(p1) = ring_en.get(next) else {
            continue;
        };
        let v = Vec2::new(p1[0] - p0[0], p1[1] - p0[1]);
        let lsq = v.length_squared();
        if lsq > best_len_sq {
            best_len_sq = lsq;
            best_dir = v.normalize_or_zero();
        }
    }
    if best_dir == Vec2::ZERO {
        Vec2::X
    } else {
        best_dir
    }
}

fn push_tri(a: Vec3, b: Vec3, c: Vec3, rgba: [u8; 4], feature_id: u32, mesh: &mut BuildingMesh) {
    let Ok(base) = u32::try_from(mesh.positions.len()) else {
        return;
    };
    let mut n = (b - a).cross(c - a).normalize_or_zero();
    if n.y < 0.0 {
        n = -n;
    }
    let n_arr = if n == Vec3::ZERO {
        [0.0, 1.0, 0.0]
    } else {
        [n.x, n.y, n.z]
    };
    for pt in [a, b, c] {
        mesh.positions.push([pt.x, pt.y, pt.z]);
        mesh.normals.push(n_arr);
        mesh.colors.push(rgba);
        mesh.uvs.push([pt.x * 0.1, pt.z * 0.1]);
        mesh.feature_ids.push(feature_id);
    }
    mesh.indices.extend_from_slice(&[base, base + 1, base + 2]);
    mesh.surface_kinds.push(MeshSurfaceKind::Roof);
}
