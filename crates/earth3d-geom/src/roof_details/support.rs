//! Roof area available to equipment in the mesh's horizontal XZ plane.

use earth3d_core::{BuildingRecord, MeshSurfaceKind, geodetic_to_enu};
use glam::Vec2;
use i_overlay::{
    core::{fill_rule::FillRule, overlay_rule::OverlayRule},
    float::overlay::FloatOverlay,
};

use crate::mesh::BuildingMesh;

type Ring = Vec<[f64; 2]>;

pub(super) struct Deck {
    pub center: [f32; 2],
    pub span: [f32; 2],
    pub base_y: f32,
    rings: Vec<Ring>,
    fill: FillRule,
}

impl Deck {
    pub fn new(
        rec: &BuildingRecord,
        origin: (f64, f64, f64),
        top: f32,
        id: u32,
        mesh: &BuildingMesh,
    ) -> Option<Self> {
        if !top.is_finite() {
            return None;
        }
        let (rings, base_y, fill) = if rec.explicit_lod2.is_some() {
            let (triangles, low) = top_faces(mesh, id, top)?;
            (triangles, low, FillRule::NonZero)
        } else {
            let footprint = &rec.footprint;
            let rings = std::iter::once(&footprint.exterior)
                .chain(&footprint.interiors)
                .map(|points| {
                    points
                        .iter()
                        .map(|p| {
                            let [x, north, _] = geodetic_to_enu(p.lon, p.lat, origin.2, origin);
                            [x, -north]
                        })
                        .collect()
                })
                .collect();
            (rings, top, FillRule::EvenOdd)
        };
        let mut lo = Vec2::splat(f32::INFINITY);
        let mut hi = Vec2::splat(f32::NEG_INFINITY);
        for &[x, z] in rings.iter().flatten() {
            let pt = Vec2::new(x as f32, z as f32);
            if !pt.is_finite() {
                return None;
            }
            lo = lo.min(pt);
            hi = hi.max(pt);
        }
        let span = hi - lo;
        if !span.is_finite() || span.min_element() <= 0.0 {
            return None;
        }
        Some(Self {
            center: (lo + span * 0.5).to_array(),
            span: span.to_array(),
            base_y,
            rings,
            fill,
        })
    }

    // A notch or shaft on one side need not rule out the opposite side.
    pub fn offset(&self, [x, z]: [f32; 2], [dx, dz]: [f32; 2], size: [f32; 2]) -> Option<[f32; 2]> {
        [[dx, dz], [-dx, dz], [dx, -dz], [-dx, -dz]]
            .into_iter()
            .find(|&[a, b]| self.supports([x + a, z + b], size))
    }

    // Checking just the corners misses holes and disconnected setbacks.
    pub fn supports(&self, [x, z]: [f32; 2], [w, d]: [f32; 2]) -> bool {
        if !x.is_finite() || !z.is_finite() {
            return false;
        }
        let point = |dx, dz| [f64::from(x + dx), f64::from(z + dz)];
        let (a, b) = (w * 0.5, d * 0.5);
        let rect = vec![point(-a, -b), point(a, -b), point(a, b), point(-a, b)];
        FloatOverlay::with_subj_and_clip(&rect, &self.rings)
            .overlay(OverlayRule::Difference, self.fill)
            .is_empty()
    }
}

// Small height variations arise even on a level surveyed deck when projected
// into local ENU. Seat the base at the lowest supported sample within 3 cm.
fn top_faces(mesh: &BuildingMesh, id: u32, top: f32) -> Option<(Vec<Ring>, f32)> {
    let mut faces = Vec::new();
    let mut low = top;
    for (&[a, b, c], &kind) in mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .zip(&mesh.surface_kinds)
        .rev()
    {
        if *mesh.feature_ids.get(a as usize)? != id {
            break;
        }
        if kind != MeshSurfaceKind::Roof {
            continue;
        }
        let xyz = [
            *mesh.positions.get(a as usize)?,
            *mesh.positions.get(b as usize)?,
            *mesh.positions.get(c as usize)?,
        ];
        if !xyz.iter().all(|p| (p[1] - top).abs() <= 0.03) {
            continue;
        }
        for p in xyz {
            low = low.min(p[1]);
        }
        faces.push(xyz.map(|[x, _, z]| [f64::from(x), f64::from(z)]).to_vec());
    }
    Some((faces, low))
}
