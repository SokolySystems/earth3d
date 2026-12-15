//! Local-ENU 3D building mesh generator (Y-up glTF convention: `[east, up, -north]`).

use earth3d_core::{
    BuildingRecord, FACADE_STYLE_LANDMARK_STONE, LonLat, MeshSurfaceKind, RoofShape,
    geodetic_to_enu, style::default_facade_rgb,
};
use glam::Vec3;

mod skyline;

use crate::roof::{Skillion, append_roof_geometry};
use crate::roof_details::append_rooftop_superstructures;

/// Vertex alpha marker for sunlit Art Deco / Landmark sloped crowns and spires (`COLOR_0.a == 11`).
pub const SPIRE_ACCENT_ALPHA: u8 = 11;

type Lod2VertKey = ([i32; 3], [i8; 3], [u8; 4]);

/// Combined triangulated 3D mesh for one spatial tile in local glTF Y-up ENU coordinates.
#[derive(Clone, Debug, Default)]
pub struct BuildingMesh {
    /// Vertex positions `[east_m, up_m, -north_m]`.
    pub positions: Vec<[f32; 3]>,
    /// Outward unit normals.
    pub normals: Vec<[f32; 3]>,
    /// Vertex RGBA colors (`[R, G, B, A]`).
    pub colors: Vec<[u8; 4]>,
    /// Metric texture UVs for procedural floor tiling.
    pub uvs: Vec<[f32; 2]>,
    /// Triangle vertex indices.
    pub indices: Vec<u32>,
    /// Feature index per vertex (`_FEATURE_ID_0`).
    pub feature_ids: Vec<u32>,
    /// Semantic surface label per triangle.
    pub surface_kinds: Vec<MeshSurfaceKind>,
}

/// Generates a [`BuildingMesh`] in local Y-up ENU meters around `origin = (lon, lat, alt_m)`.
#[must_use]
pub fn generate_tile_mesh(buildings: &[&BuildingRecord], origin: (f64, f64, f64)) -> BuildingMesh {
    generate_mesh(buildings, origin, MeshDetail::Full)
}

/// Which geometry to include in a building tile.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MeshDetail {
    /// Preserve separate terrain skirts and procedural roof equipment.
    Full,
    /// Preserve the footprint, eaves and roof, with one continuous outer wall.
    Skyline,
}

/// Generates a tile at a specified detail, retaining the input feature order.
#[must_use]
pub fn generate_mesh(
    buildings: &[&BuildingRecord],
    origin: (f64, f64, f64),
    detail: MeshDetail,
) -> BuildingMesh {
    let mut mesh = BuildingMesh::default();
    for (feat_idx, rec) in buildings.iter().enumerate() {
        let Ok(fid) = u32::try_from(feat_idx) else {
            break;
        };
        if let Some(lod2) = &rec.explicit_lod2 {
            append_explicit_lod2(rec, lod2, origin, fid, detail, &mut mesh);
            continue;
        }
        append_procedural_building(rec, origin, fid, detail, &mut mesh);
    }
    mesh
}

fn append_explicit_lod2(
    rec: &BuildingRecord,
    lod2: &earth3d_core::Lod2Mesh,
    origin: (f64, f64, f64),
    feature_id: u32,
    detail: MeshDetail,
    mesh: &mut BuildingMesh,
) {
    let base_facade = rec
        .facade_rgb
        .unwrap_or_else(|| default_facade_rgb(rec.facade_style_id));
    let facade = vary_rgb(base_facade, feature_id);
    let wall_alpha = u8::try_from(rec.facade_style_id.clamp(1, 6)).unwrap_or(1);
    let base_y_local = rec.ground_elev_m - (origin.2 as f32);
    let mut vert_cache: std::collections::HashMap<Lod2VertKey, u32> =
        std::collections::HashMap::new();
    let mut flat_top_y = f32::NEG_INFINITY;

    for (tri, &kind) in lod2.triangles.iter().zip(lod2.surface_kinds.iter()) {
        if kind == MeshSurfaceKind::Ground {
            continue;
        }
        let (Some(&v0), Some(&v1), Some(&v2)) = (
            lod2.vertices.get(tri[0] as usize),
            lod2.vertices.get(tri[1] as usize),
            lod2.vertices.get(tri[2] as usize),
        ) else {
            continue;
        };
        let p0 = to_gltf_yup(geodetic_to_enu(v0[0], v0[1], v0[2], origin));
        let mut p1 = to_gltf_yup(geodetic_to_enu(v1[0], v1[1], v1[2], origin));
        let mut p2 = to_gltf_yup(geodetic_to_enu(v2[0], v2[1], v2[2], origin));
        let mut normal = (p1 - p0).cross(p2 - p0).normalize_or_zero();
        if kind == MeshSurfaceKind::Roof && normal.y < 0.0 {
            std::mem::swap(&mut p1, &mut p2);
            normal = -normal;
        }
        let n_arr = if normal == Vec3::ZERO {
            [0.0, 1.0, 0.0]
        } else {
            [normal.x, normal.y, normal.z]
        };
        if kind == MeshSurfaceKind::Roof {
            flat_top_y = flat_top_y.max(p0.y).max(p1.y).max(p2.y);
        }
        let is_wall = kind == MeshSurfaceKind::Wall || normal.y.abs() < 0.52;
        let (rgba, tangent) = lod2_surface_style(rec, facade, wall_alpha, kind, normal, is_wall);
        push_lod2_tri(
            &mut vert_cache,
            mesh,
            [p0, p1, p2],
            n_arr,
            rgba,
            is_wall,
            tangent,
            base_y_local,
            feature_id,
            kind,
        );
    }
    if detail == MeshDetail::Full && flat_top_y > base_y_local + 20.0 {
        append_rooftop_superstructures(rec, origin, flat_top_y, None, feature_id, mesh);
    }
}

fn lod2_surface_style(
    rec: &BuildingRecord,
    facade: [u8; 3],
    wall_alpha: u8,
    kind: MeshSurfaceKind,
    normal: Vec3,
    is_wall: bool,
) -> ([u8; 4], Vec3) {
    let is_spire = kind == MeshSurfaceKind::Roof
        && rec.height_m >= 90.0
        && rec.facade_style_id == FACADE_STYLE_LANDMARK_STONE
        && normal.y > 0.25
        && normal.y < 0.82;
    let (rgb, alpha) = match kind {
        MeshSurfaceKind::Roof if is_spire => ([168, 176, 174], SPIRE_ACCENT_ALPHA),
        MeshSurfaceKind::Roof => (rec.roof_rgb, 0_u8),
        MeshSurfaceKind::Skirt => ([68, 66, 64], 7_u8),
        MeshSurfaceKind::Wall | MeshSurfaceKind::Other | MeshSurfaceKind::Ground => {
            (facade, wall_alpha)
        }
    };
    let tangent = if is_wall {
        let t = Vec3::Y.cross(normal).normalize_or_zero();
        if t == Vec3::ZERO { Vec3::X } else { t }
    } else {
        Vec3::X
    };
    ([rgb[0], rgb[1], rgb[2], alpha], tangent)
}

#[allow(clippy::too_many_arguments)]
fn push_lod2_tri(
    vert_cache: &mut std::collections::HashMap<Lod2VertKey, u32>,
    mesh: &mut BuildingMesh,
    pts: [Vec3; 3],
    n_arr: [f32; 3],
    rgba: [u8; 4],
    is_wall: bool,
    tangent: Vec3,
    base_y_local: f32,
    feature_id: u32,
    kind: MeshSurfaceKind,
) {
    let mut tri_idx = [0_u32; 3];
    for (slot, p) in tri_idx.iter_mut().zip(pts) {
        let uv = if is_wall {
            [p.dot(tangent), (p.y - base_y_local).max(0.0)]
        } else {
            [p.x, p.z]
        };
        let Some(vi) = push_or_reuse_lod2_vertex(vert_cache, mesh, p, n_arr, rgba, uv, feature_id)
        else {
            return;
        };
        *slot = vi;
    }
    mesh.indices.extend_from_slice(&tri_idx);
    mesh.surface_kinds.push(kind);
}

fn push_or_reuse_lod2_vertex(
    cache: &mut std::collections::HashMap<Lod2VertKey, u32>,
    mesh: &mut BuildingMesh,
    p: Vec3,
    n_arr: [f32; 3],
    rgba: [u8; 4],
    uv: [f32; 2],
    feature_id: u32,
) -> Option<u32> {
    let key = (
        [
            (p.x * 100.0).round() as i32,
            (p.y * 100.0).round() as i32,
            (p.z * 100.0).round() as i32,
        ],
        [
            (n_arr[0] * 127.0).round().clamp(-127.0, 127.0) as i8,
            (n_arr[1] * 127.0).round().clamp(-127.0, 127.0) as i8,
            (n_arr[2] * 127.0).round().clamp(-127.0, 127.0) as i8,
        ],
        rgba,
    );
    if let Some(&existing) = cache.get(&key) {
        return Some(existing);
    }
    let idx = u32::try_from(mesh.positions.len()).ok()?;
    mesh.positions.push([p.x, p.y, p.z]);
    mesh.normals.push(n_arr);
    mesh.colors.push(rgba);
    mesh.uvs.push(uv);
    mesh.feature_ids.push(feature_id);
    cache.insert(key, idx);
    Some(idx)
}

fn vary_rgb(rgb: [u8; 3], seed: u32) -> [u8; 3] {
    let h = seed.wrapping_mul(2_654_435_761);
    let dr = i16::try_from((h >> 24) % 29).unwrap_or(14) - 14;
    let dg = i16::try_from(((h >> 16) & 0xff) % 29).unwrap_or(14) - 14;
    let db = i16::try_from(((h >> 8) & 0xff) % 29).unwrap_or(14) - 14;
    let shift =
        |c: u8, d: i16| -> u8 { u8::try_from((i16::from(c) + d).clamp(22, 238)).unwrap_or(c) };
    [shift(rgb[0], dr), shift(rgb[1], dg), shift(rgb[2], db)]
}

fn procedural_roof_alpha(rec: &BuildingRecord) -> u8 {
    if rec.height_m >= 90.0
        && rec.facade_style_id == FACADE_STYLE_LANDMARK_STONE
        && rec.roof_height_m > 1.5
    {
        SPIRE_ACCENT_ALPHA
    } else {
        0
    }
}

fn append_procedural_building(
    rec: &BuildingRecord,
    origin: (f64, f64, f64),
    feature_id: u32,
    detail: MeshDetail,
    mesh: &mut BuildingMesh,
) {
    let mut ext_en = project_open_ring(&rec.footprint.exterior, origin);
    if detail == MeshDetail::Skyline {
        skyline::simplify(rec, &mut ext_en);
    }
    if ext_en.len() < 3 {
        return;
    }
    let holes_en: Vec<Vec<[f32; 2]>> = rec
        .footprint
        .interiors
        .iter()
        .map(|h| project_open_ring(h, origin))
        .filter(|h| h.len() >= 3)
        .collect();

    let ground_y = rec.ground_elev_m - (origin.2 as f32);
    let base_y = ground_y + rec.min_height_m;
    let top_y = ground_y + rec.height_m;
    let eave_y = (top_y - rec.roof_height_m).max(base_y + 0.5);
    let facade_rgb = vary_rgb(
        rec.facade_rgb
            .unwrap_or_else(|| default_facade_rgb(rec.facade_style_id)),
        feature_id,
    );
    let wall_rgba = [
        facade_rgb[0],
        facade_rgb[1],
        facade_rgb[2],
        u8::try_from(rec.facade_style_id.clamp(1, 6)).unwrap_or(1),
    ];
    let roof_rgba = [
        rec.roof_rgb[0],
        rec.roof_rgb[1],
        rec.roof_rgb[2],
        procedural_roof_alpha(rec),
    ];

    append_skirt_and_walls(
        rec, &ext_en, &holes_en, ground_y, base_y, eave_y, wall_rgba, feature_id, detail, mesh,
    );
    let start = mesh.indices.len();
    append_roof_geometry(
        &ext_en,
        &holes_en,
        eave_y,
        top_y,
        rec.roof_shape,
        rec.roof_direction_deg,
        roof_rgba,
        feature_id,
        mesh,
    );
    if detail == MeshDetail::Full && mesh.indices.len() > start {
        append_rooftop_superstructures(rec, origin, eave_y, None, feature_id, mesh);
    }
}

#[allow(clippy::too_many_arguments)]
fn append_skirt_and_walls(
    rec: &BuildingRecord,
    ext_en: &[[f32; 2]],
    holes_en: &[Vec<[f32; 2]>],
    ground_y: f32,
    base_y: f32,
    eave_y: f32,
    wall_rgba: [u8; 4],
    feature_id: u32,
    detail: MeshDetail,
    mesh: &mut BuildingMesh,
) {
    let skirt = rec.min_height_m <= 0.1 && rec.skirt_depth_m > 0.1;
    if skirt && detail == MeshDetail::Full {
        append_wall_ring(
            ext_en,
            ground_y - rec.skirt_depth_m,
            |_| ground_y,
            [68, 66, 64, 7],
            MeshSurfaceKind::Skirt,
            feature_id,
            mesh,
        );
    }
    let peak = ground_y + rec.height_m;
    let slope = (rec.roof_shape == RoofShape::Skillion && peak > eave_y + 0.05)
        .then(|| Skillion::new(ext_en, rec.roof_direction_deg, eave_y, peak));
    let top = |p| slope.as_ref().map_or(eave_y, |plane| plane.height(p));
    append_wall_ring(
        ext_en,
        if skirt && detail == MeshDetail::Skyline {
            ground_y - rec.skirt_depth_m
        } else {
            base_y
        },
        top,
        wall_rgba,
        MeshSurfaceKind::Wall,
        feature_id,
        mesh,
    );
    for hole in holes_en {
        append_wall_ring(
            hole,
            base_y,
            top,
            wall_rgba,
            MeshSurfaceKind::Wall,
            feature_id,
            mesh,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn append_wall_ring(
    ring_en: &[[f32; 2]],
    y0: f32,
    top: impl Fn([f32; 2]) -> f32,
    rgba: [u8; 4],
    kind: MeshSurfaceKind,
    feature_id: u32,
    mesh: &mut BuildingMesh,
) {
    if ring_en.len() < 2 {
        return;
    }
    let ccw = ring_signed_area_en(ring_en) >= 0.0;
    for (idx, p0) in ring_en.iter().enumerate() {
        let next = if idx.wrapping_add(1) == ring_en.len() {
            0
        } else {
            idx.wrapping_add(1)
        };
        let Some(p1) = ring_en.get(next) else {
            continue;
        };
        let de = p1[0] - p0[0];
        let dn = p1[1] - p0[1];
        let seg_len = de.hypot(dn);
        if seg_len < 0.05 {
            continue;
        }
        let inv = 1.0 / seg_len;
        let out_n = if ccw {
            [dn * inv, 0.0, de * inv]
        } else {
            [-dn * inv, 0.0, -de * inv]
        };
        let Ok(base) = u32::try_from(mesh.positions.len()) else {
            return;
        };
        let a = top(*p0);
        let b = top(*p1);
        let quad = [
            ([p0[0], y0, -p0[1]], [0.0, 0.0]),
            ([p1[0], y0, -p1[1]], [seg_len, 0.0]),
            ([p1[0], b, -p1[1]], [seg_len, b - y0]),
            ([p0[0], a, -p0[1]], [0.0, a - y0]),
        ];
        for (pos, uv) in quad {
            mesh.positions.push(pos);
            mesh.normals.push(out_n);
            mesh.colors.push(rgba);
            mesh.uvs.push(uv);
            mesh.feature_ids.push(feature_id);
        }
        if ccw {
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        } else {
            mesh.indices
                .extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
        }
        mesh.surface_kinds.push(kind);
        mesh.surface_kinds.push(kind);
    }
}

fn project_open_ring(ring: &[LonLat], origin: (f64, f64, f64)) -> Vec<[f32; 2]> {
    let slice = if ring.len() >= 2
        && let (Some(a), Some(b)) = (ring.first(), ring.last())
        && (a.lon - b.lon).abs() < 1e-11
        && (a.lat - b.lat).abs() < 1e-11
    {
        ring.get(..ring.len().saturating_sub(1)).unwrap_or(ring)
    } else {
        ring
    };
    slice
        .iter()
        .map(|pt| {
            let enu = geodetic_to_enu(pt.lon, pt.lat, origin.2, origin);
            [enu[0] as f32, enu[1] as f32]
        })
        .collect()
}

fn ring_signed_area_en(ring: &[[f32; 2]]) -> f32 {
    let mut sum = 0.0_f32;
    for (idx, a) in ring.iter().enumerate() {
        let next = if idx.wrapping_add(1) == ring.len() {
            0
        } else {
            idx.wrapping_add(1)
        };
        let Some(b) = ring.get(next) else {
            continue;
        };
        sum += a[0] * b[1] - b[0] * a[1];
    }
    0.5 * sum
}

fn to_gltf_yup(enu: [f64; 3]) -> Vec3 {
    Vec3::new(enu[0] as f32, enu[2] as f32, -(enu[1] as f32))
}
