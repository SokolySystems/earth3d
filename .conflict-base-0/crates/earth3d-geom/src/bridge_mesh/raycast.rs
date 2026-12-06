//! Brute-force ray/triangle queries used by geometry-invariant tests.

use glam::Vec3;

use crate::mesh::BuildingMesh;

/// Nearest triangle hit along `dir` from `origin`, as `(distance, vertex alpha)`.
pub(crate) fn first_hit(mesh: &BuildingMesh, origin: Vec3, dir: Vec3) -> Option<(f32, u8)> {
    let mut best: Option<(f32, u8)> = None;
    for tri in mesh.indices.as_chunks::<3>().0 {
        let vert = |k: usize| {
            let i = *tri.get(k)? as usize;
            let v = mesh.positions.get(i)?;
            Some(Vec3::new(v[0], v[1], v[2]))
        };
        let (Some(a), Some(b), Some(c)) = (vert(0), vert(1), vert(2)) else {
            continue;
        };
        let (e1, e2) = (b - a, c - a);
        let pv = dir.cross(e2);
        let det = e1.dot(pv);
        if det.abs() < 1e-8 {
            continue;
        }
        let tv = origin - a;
        let u = tv.dot(pv) / det;
        let qv = tv.cross(e1);
        let v = dir.dot(qv) / det;
        let t = e2.dot(qv) / det;
        if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 1e-3 && best.is_none_or(|(bt, _)| t < bt) {
            let alpha = tri
                .first()
                .and_then(|&i| mesh.colors.get(i as usize))
                .map_or(0, |c| c[3]);
            best = Some((t, alpha));
        }
    }
    best
}
