//! Planar 2D-projected `earcutr` polygon triangulation (with holes) for CityGML faces.

use earth3d_core::MeshSurfaceKind;

struct Vec3d([f64; 3]);

impl Vec3d {
    fn sub(self, rhs: Self) -> Self {
        Self([
            self.0[0] - rhs.0[0],
            self.0[1] - rhs.0[1],
            self.0[2] - rhs.0[2],
        ])
    }

    fn dot(self, rhs: Self) -> f64 {
        self.0[0] * rhs.0[0] + self.0[1] * rhs.0[1] + self.0[2] * rhs.0[2]
    }

    fn cross(self, rhs: Self) -> Self {
        Self([
            self.0[1] * rhs.0[2] - self.0[2] * rhs.0[1],
            self.0[2] * rhs.0[0] - self.0[0] * rhs.0[2],
            self.0[0] * rhs.0[1] - self.0[1] * rhs.0[0],
        ])
    }

    fn len(self) -> f64 {
        (self.dot(self)).sqrt()
    }

    fn normalize(self) -> Option<Self> {
        let l = self.len();
        (l > 1e-9).then(|| Self([self.0[0] / l, self.0[1] / l, self.0[2] / l]))
    }
}

/// Triangulates a single 3D CityGML polygon (`exterior` + optional `interiors`) onto its best-fit plane.
pub(super) fn triangulate_polygon(
    exterior_raw: &[[f64; 3]],
    interiors_raw: &[Vec<[f64; 3]>],
    kind: MeshSurfaceKind,
    vertices: &mut Vec<[f64; 3]>,
    triangles: &mut Vec<[u32; 3]>,
    kinds: &mut Vec<MeshSurfaceKind>,
) {
    let ext = open_ring_3d(exterior_raw);
    let Some(&origin) = ext.first() else {
        return;
    };
    if ext.len() < 3 {
        return;
    }
    let holes: Vec<&[[f64; 3]]> = interiors_raw
        .iter()
        .map(|h| open_ring_3d(h.as_slice()))
        .filter(|h| h.len() >= 3)
        .collect();

    let scale_x = 111_320.0 * origin[1].to_radians().cos().abs().max(0.01);
    let scale_y = 110_574.0;
    let to_local = |p: [f64; 3]| -> Vec3d {
        Vec3d([
            (p[0] - origin[0]) * scale_x,
            (p[1] - origin[1]) * scale_y,
            p[2] - origin[2],
        ])
    };
    let ext_local: Vec<Vec3d> = ext.iter().copied().map(to_local).collect();
    let Some(normal) = newell_normal(&ext_local) else {
        return;
    };
    let Some((u_axis, v_axis)) = plane_basis(normal) else {
        return;
    };

    let Ok(base) = u32::try_from(vertices.len()) else {
        return;
    };
    let total_pts = ext.len() + holes.iter().map(|h| h.len()).sum::<usize>();
    let mut flat = Vec::with_capacity(total_pts.saturating_mul(2));
    let mut hole_indices = Vec::with_capacity(holes.len());
    let mut local_pts = Vec::with_capacity(total_pts);

    for (src, loc) in ext.iter().zip(ext_local.iter()) {
        vertices.push(*src);
        local_pts.push(*loc);
        flat.push(loc.dot(u_axis));
        flat.push(loc.dot(v_axis));
    }
    for hole in &holes {
        hole_indices.push(local_pts.len());
        for &pt in *hole {
            let loc = to_local(pt);
            vertices.push(pt);
            local_pts.push(loc);
            flat.push(loc.dot(u_axis));
            flat.push(loc.dot(v_axis));
        }
    }

    let Ok(tris) = earcutr::earcut(&flat, &hole_indices, 2) else {
        return;
    };
    emit_oriented_tris(&tris, base, &local_pts, normal, kind, triangles, kinds);
}

fn emit_oriented_tris(
    tris: &[usize],
    base: u32,
    local_pts: &[Vec3d],
    poly_normal: Vec3d,
    kind: MeshSurfaceKind,
    triangles: &mut Vec<[u32; 3]>,
    kinds: &mut Vec<MeshSurfaceKind>,
) {
    for &[i0, i1, i2] in tris.as_chunks::<3>().0 {
        let (Some(&p0), Some(&p1), Some(&p2)) =
            (local_pts.get(i0), local_pts.get(i1), local_pts.get(i2))
        else {
            continue;
        };
        let tri_n = p1.sub(p0).cross(p2.sub(p0));
        if tri_n.len() < 1e-8 {
            continue;
        }
        let (Ok(a), Ok(b), Ok(c)) = (u32::try_from(i0), u32::try_from(i1), u32::try_from(i2))
        else {
            continue;
        };
        if tri_n.dot(poly_normal) >= 0.0 {
            triangles.push([base + a, base + b, base + c]);
        } else {
            triangles.push([base + a, base + c, base + b]);
        }
        kinds.push(kind);
    }
}

impl Copy for Vec3d {}
impl Clone for Vec3d {
    fn clone(&self) -> Self {
        *self
    }
}

fn newell_normal(pts: &[Vec3d]) -> Option<Vec3d> {
    let mut sum = Vec3d([0.0, 0.0, 0.0]);
    for (idx, a) in pts.iter().enumerate() {
        let next = if idx.wrapping_add(1) == pts.len() {
            0
        } else {
            idx.wrapping_add(1)
        };
        let Some(b) = pts.get(next) else {
            continue;
        };
        sum.0[0] += (a.0[1] - b.0[1]) * (a.0[2] + b.0[2]);
        sum.0[1] += (a.0[2] - b.0[2]) * (a.0[0] + b.0[0]);
        sum.0[2] += (a.0[0] - b.0[0]) * (a.0[1] + b.0[1]);
    }
    sum.normalize()
}

fn plane_basis(normal: Vec3d) -> Option<(Vec3d, Vec3d)> {
    let ref_vec = if normal.0[2].abs() < 0.9 {
        Vec3d([0.0, 0.0, 1.0])
    } else {
        Vec3d([0.0, 1.0, 0.0])
    };
    let u_axis = ref_vec.cross(normal).normalize()?;
    let v_axis = normal.cross(u_axis).normalize()?;
    Some((u_axis, v_axis))
}

fn open_ring_3d(pts: &[[f64; 3]]) -> &[[f64; 3]] {
    if pts.len() >= 2
        && let (Some(a), Some(b)) = (pts.first(), pts.last())
        && (a[0] - b[0]).abs() < 1e-9
        && (a[1] - b[1]).abs() < 1e-9
        && (a[2] - b[2]).abs() < 1e-5
    {
        return pts.get(..pts.len().saturating_sub(1)).unwrap_or(pts);
    }
    pts
}
