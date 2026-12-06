//! Deck-arch silhouette for generic bridges over deep gorges: twin parabolic ribs with spandrel posts.

use glam::Vec3;

use super::Plan;
use crate::bridge_mesh::shape::{push_oriented_box, push_prism, shade};
use crate::mesh::BuildingMesh;

/// Terrain must sit at least this far below the deck for the arch to span it.
const MIN_GAP_M: f32 = 10.0;
const MIN_ARCH_SPAN_M: f32 = 50.0;
const POST_SPACING_M: f32 = 14.0;
const RIB_M: f32 = 1.6;
const CROWN_CLEARANCE_M: f32 = 1.6;

/// Parabolic rib springing from the slopes at both ends of the gorge reach.
pub(super) struct ArchSpan {
    pub s_a: f32,
    pub s_b: f32,
    pub g_a: f32,
    pub g_b: f32,
    pub crown: f32,
}

impl ArchSpan {
    /// Finds the reach where the terrain falls away from the deck, or `None` if it is too short.
    pub(super) fn from_plan(plan: &Plan) -> Option<Self> {
        let gap = |s: f32| plan.sample_at(s).pos.y - plan.thick - plan.ground_at(s);
        let deep: Vec<f32> = plan
            .samples
            .iter()
            .map(|s| s.s_m)
            .filter(|&s| gap(s) > MIN_GAP_M)
            .collect();
        let (s_a, s_b) = (deep.first().copied()?, deep.last().copied()?);
        if s_b - s_a < MIN_ARCH_SPAN_M {
            return None;
        }
        Some(Self {
            s_a,
            s_b,
            g_a: plan.ground_at(s_a),
            g_b: plan.ground_at(s_b),
            crown: plan.sample_at(0.5 * (s_a + s_b)).pos.y - plan.thick - CROWN_CLEARANCE_M,
        })
    }

    /// Rib centreline height at distance `s`.
    pub(super) fn y(&self, s: f32) -> f32 {
        let u = ((s - self.s_a) / (self.s_b - self.s_a)).clamp(0.0, 1.0);
        let chord = self.g_a + (self.g_b - self.g_a) * u;
        chord + (self.crown - 0.5 * (self.g_a + self.g_b)) * 4.0 * u * (1.0 - u)
    }
}

/// Draws the arch over the gorge reach and returns it so piers skip that span.
pub(super) fn append_deck_arch(
    plan: &Plan,
    trim: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) -> Option<(f32, f32)> {
    let arch = ArchSpan::from_plan(plan)?;
    let (s_a, s_b) = (arch.s_a, arch.s_b);
    let rib_rgba = shade(trim, 10);
    let span = s_b - s_a;
    let rib_y = |s: f32| arch.y(s);
    let steps = ((span / 10.0).ceil() as usize).clamp(6, 80);
    let offset = plan.width * 0.38;
    for sgn in [-1.0_f32, 1.0] {
        let pts: Vec<Vec3> = (0..=steps)
            .map(|i| {
                let s = s_a + span * (i as f32) / (steps as f32);
                let d = plan.sample_at(s);
                Vec3::new(d.pos.x, rib_y(s), d.pos.z) + d.right * (sgn * offset)
            })
            .collect();
        for w in pts.windows(2) {
            if let [a, b] = w {
                push_prism(mesh, *a, *b, RIB_M, RIB_M * 1.3, rib_rgba, fid);
            }
        }
    }
    let posts = ((span / POST_SPACING_M).ceil() as usize).max(2);
    for k in 0..=posts {
        let s = s_a + span * (k as f32) / (posts as f32);
        let d = plan.sample_at(s);
        let y = rib_y(s);
        let top = d.pos.y - plan.thick;
        if top - y < 1.0 {
            continue;
        }
        let fwd = Vec3::Y.cross(d.right).normalize_or_zero();
        for sgn in [-1.0_f32, 1.0] {
            push_oriented_box(
                mesh,
                Vec3::new(d.pos.x, 0.5 * (y + top), d.pos.z) + d.right * (sgn * offset),
                d.right,
                Vec3::Y,
                fwd,
                1.3,
                top - y,
                1.8,
                trim,
                fid,
            );
        }
    }
    Some((s_a, s_b))
}
