//! CityJSON boundary decoding and per-face triangulation into [`Lod2Mesh`].

use earth3d_core::{FootprintPolygon, Lod2Mesh, LonLat, MeshSurfaceKind};

use super::schema::{CityGeometry, CitySemantics};

/// Metres per degree of latitude, and of longitude at the equator, for local planar projection.
const M_PER_DEG_LAT: f64 = 110_574.0;
const M_PER_DEG_LON_EQUATOR: f64 = 111_320.0;

/// Triangulated geometry plus the vertical extent and footprint derived from it.
pub(super) struct TriangulatedGeometry {
    pub(super) mesh: Lod2Mesh,
    pub(super) min_z: f64,
    pub(super) max_z: f64,
    pub(super) footprint: FootprintPolygon,
}

/// Picks the highest-LoD solid or surface geometry above LoD0 (LoD0 is a flat outline).
pub(super) fn select_best_geometry(geoms: &[CityGeometry]) -> Option<&CityGeometry> {
    geoms
        .iter()
        .filter(|g| lod_value(&g.lod) >= 1.0)
        .max_by_key(|g| {
            let lod_score = (lod_value(&g.lod) * 10.0) as i32;
            let type_score = i32::from(g.geom_type == "Solid" || g.geom_type == "MultiSurface");
            lod_score.saturating_mul(10).saturating_add(type_score)
        })
}

fn lod_value(lod: &serde_json::Value) -> f64 {
    match lod {
        serde_json::Value::String(s) => s.parse::<f64>().unwrap_or(1.0),
        serde_json::Value::Number(n) => n.as_f64().unwrap_or(1.0),
        _ => 1.0,
    }
}

pub(super) fn triangulate_city_geom(
    geom: &CityGeometry,
    verts: &[[f64; 3]],
) -> Option<TriangulatedGeometry> {
    let mut surfaces = Vec::new();
    collect_surfaces(
        geom.geom_type.as_str(),
        &geom.boundaries,
        geom.semantics.as_ref(),
        &mut surfaces,
    );
    let mut acc = MeshAccumulator::default();
    for (face, kind) in surfaces {
        acc.push_face(face, kind, verts);
    }
    acc.finish()
}

struct MeshAccumulator {
    vertices: Vec<[f64; 3]>,
    triangles: Vec<[u32; 3]>,
    kinds: Vec<MeshSurfaceKind>,
    ground_ring: Option<(f64, Vec<LonLat>)>,
    fallback_ring: Option<Vec<LonLat>>,
    min_z: f64,
    max_z: f64,
}

impl Default for MeshAccumulator {
    fn default() -> Self {
        Self {
            vertices: Vec::new(),
            triangles: Vec::new(),
            kinds: Vec::new(),
            ground_ring: None,
            fallback_ring: None,
            min_z: f64::INFINITY,
            max_z: f64::NEG_INFINITY,
        }
    }
}

impl MeshAccumulator {
    fn push_face(&mut self, face: &serde_json::Value, kind: MeshSurfaceKind, verts: &[[f64; 3]]) {
        let Some(rings) = face.as_array() else {
            return;
        };
        let rings: Vec<Vec<[f64; 3]>> = rings
            .iter()
            .filter_map(|r| resolve_ring(r, verts))
            .collect();
        let Some(exterior) = rings.first().filter(|r| r.len() >= 3) else {
            return;
        };
        let lon_lat: Vec<LonLat> = exterior
            .iter()
            .map(|p| LonLat {
                lon: p[0],
                lat: p[1],
            })
            .collect();
        for p in exterior {
            self.min_z = self.min_z.min(p[2]);
            self.max_z = self.max_z.max(p[2]);
        }
        if kind == MeshSurfaceKind::Ground {
            let area = ring_area_deg2(&lon_lat);
            if self
                .ground_ring
                .as_ref()
                .is_none_or(|(best, _)| area > *best)
            {
                self.ground_ring = Some((area, lon_lat));
            }
        } else if self.fallback_ring.is_none() {
            self.fallback_ring = Some(lon_lat);
        }
        self.append_triangles(&rings, kind);
    }

    fn append_triangles(&mut self, rings: &[Vec<[f64; 3]>], kind: MeshSurfaceKind) {
        let Ok(base) = u32::try_from(self.vertices.len()) else {
            return;
        };
        let local_tris = triangulate_face(rings);
        for ring in rings {
            self.vertices.extend_from_slice(ring);
        }
        for [a, b, c] in local_tris {
            if let (Some(a), Some(b), Some(c)) = (
                base.checked_add(a),
                base.checked_add(b),
                base.checked_add(c),
            ) {
                self.triangles.push([a, b, c]);
                self.kinds.push(kind);
            }
        }
    }

    fn finish(self) -> Option<TriangulatedGeometry> {
        if self.triangles.is_empty() {
            return None;
        }
        let exterior = self.ground_ring.map(|(_, r)| r).or(self.fallback_ring)?;
        Some(TriangulatedGeometry {
            mesh: Lod2Mesh {
                vertices: self.vertices,
                triangles: self.triangles,
                surface_kinds: self.kinds,
            },
            min_z: self.min_z,
            max_z: self.max_z,
            footprint: FootprintPolygon {
                exterior,
                interiors: Vec::new(),
            },
        })
    }
}

fn resolve_ring(ring: &serde_json::Value, verts: &[[f64; 3]]) -> Option<Vec<[f64; 3]>> {
    let pts: Vec<[f64; 3]> = ring
        .as_array()?
        .iter()
        .filter_map(|idx| {
            let vi = usize::try_from(idx.as_u64()?).ok()?;
            verts.get(vi).copied()
        })
        .collect();
    (pts.len() >= 3).then_some(pts)
}

fn ring_area_deg2(ring: &[LonLat]) -> f64 {
    let mut twice = 0.0;
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        twice += a.lon * b.lat - b.lon * a.lat;
    }
    twice.abs() * 0.5
}

/// Ear-clips a (possibly concave, possibly holed) planar face; indices address the
/// exterior ring followed by each hole ring. Winding follows the exterior ring's normal.
fn triangulate_face(rings: &[Vec<[f64; 3]>]) -> Vec<[u32; 3]> {
    let Some((exterior, hole_rings)) = rings.split_first() else {
        return Vec::new();
    };
    let Some(&origin) = exterior.first() else {
        return Vec::new();
    };
    let scale_x = M_PER_DEG_LON_EQUATOR * origin[1].to_radians().cos().abs().max(0.01);
    let to_local = |p: &[f64; 3]| {
        [
            (p[0] - origin[0]) * scale_x,
            (p[1] - origin[1]) * M_PER_DEG_LAT,
            p[2] - origin[2],
        ]
    };
    let local: Vec<[f64; 3]> = rings.iter().flatten().map(to_local).collect();
    let exterior_local: Vec<[f64; 3]> = exterior.iter().map(to_local).collect();
    let Some(normal) = newell_normal(&exterior_local) else {
        return Vec::new();
    };
    let (u, v) = plane_basis(normal);
    let flat: Vec<f64> = local
        .iter()
        .flat_map(|p| [dot(*p, u), dot(*p, v)])
        .collect();
    let mut holes = Vec::with_capacity(hole_rings.len());
    let mut offset = exterior.len();
    for ring in hole_rings {
        holes.push(offset);
        offset += ring.len();
    }
    let Ok(tris) = earcutr::earcut(&flat, &holes, 2) else {
        return Vec::new();
    };
    tris.as_chunks::<3>()
        .0
        .iter()
        .filter_map(|t| oriented_triangle(t, &local, normal))
        .collect()
}

/// Maps one earcut triangle to u32 indices wound along the polygon normal; degenerate
/// (zero-area) triangles are dropped.
fn oriented_triangle(t: &[usize; 3], local: &[[f64; 3]], normal: [f64; 3]) -> Option<[u32; 3]> {
    let [i0, i1, i2] = *t;
    let (p0, p1, p2) = (*local.get(i0)?, *local.get(i1)?, *local.get(i2)?);
    let n = cross(sub(p1, p0), sub(p2, p0));
    if dot(n, n) < 1e-16 {
        return None;
    }
    let (a, b, c) = (
        u32::try_from(i0).ok()?,
        u32::try_from(i1).ok()?,
        u32::try_from(i2).ok()?,
    );
    Some(if dot(n, normal) >= 0.0 {
        [a, b, c]
    } else {
        [a, c, b]
    })
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn newell_normal(ring: &[[f64; 3]]) -> Option<[f64; 3]> {
    let mut n = [0.0; 3];
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let len = dot(n, n).sqrt();
    (len > 1e-9).then(|| [n[0] / len, n[1] / len, n[2] / len])
}

/// Orthonormal in-plane axes for a unit normal.
fn plane_basis(normal: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let helper = if normal[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let u = cross(helper, normal);
    let u_len = u.iter().map(|c| c * c).sum::<f64>().sqrt();
    let u = [u[0] / u_len, u[1] / u_len, u[2] / u_len];
    (u, cross(normal, u))
}

fn collect_surfaces<'a>(
    geom_type: &str,
    boundaries: &'a serde_json::Value,
    semantics: Option<&CitySemantics>,
    out: &mut Vec<(&'a serde_json::Value, MeshSurfaceKind)>,
) {
    let Some(arr) = boundaries.as_array() else {
        return;
    };
    let sem_values = semantics.and_then(|s| s.values.as_array());
    match geom_type {
        "MultiSurface" | "CompositeSurface" => {
            for (i, face) in arr.iter().enumerate() {
                let tag = sem_values.and_then(|v| v.get(i));
                out.push((face, face_kind(semantics, tag)));
            }
        }
        "Solid" => {
            for (si, shell) in arr.iter().enumerate() {
                let Some(faces) = shell.as_array() else {
                    continue;
                };
                let sem_faces = sem_values
                    .and_then(|v| v.get(si))
                    .and_then(|v| v.as_array());
                for (fi, face) in faces.iter().enumerate() {
                    let tag = sem_faces.and_then(|v| v.get(fi));
                    out.push((face, face_kind(semantics, tag)));
                }
            }
        }
        _ => {}
    }
}

fn face_kind(
    semantics: Option<&CitySemantics>,
    index: Option<&serde_json::Value>,
) -> MeshSurfaceKind {
    index
        .and_then(|idx| idx.as_u64())
        .and_then(|u| usize::try_from(u).ok())
        .and_then(|idx| semantics.and_then(|s| s.surfaces.get(idx)))
        .map_or(MeshSurfaceKind::Wall, |s| {
            surface_kind_from_tag(&s.surf_type)
        })
}

fn surface_kind_from_tag(tag: &str) -> MeshSurfaceKind {
    match tag {
        "RoofSurface" => MeshSurfaceKind::Roof,
        "GroundSurface" => MeshSurfaceKind::Ground,
        "WallSurface" => MeshSurfaceKind::Wall,
        _ => MeshSurfaceKind::Other,
    }
}
