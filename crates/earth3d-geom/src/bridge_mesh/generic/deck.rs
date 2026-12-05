//! Deck slab with asphalt, raised sidewalks, parapets, girder fascia, soffit, and approach fill walls.

use glam::Vec3;

use super::Plan;
use crate::bridge_mesh::shape::{push_prism, push_quad, shade};
use crate::bridge_mesh::{BRIDGE_DECK_ALPHA, BRIDGE_STRUCT_ALPHA, DeckSample};
use crate::mesh::BuildingMesh;
use earth3d_core::MeshSurfaceKind;

const SIDEWALK_M: f32 = 1.5;
const KERB_M: f32 = 0.18;
const PARAPET_W_M: f32 = 0.35;
const PARAPET_H_M: f32 = 0.95;
/// Approach fill is walled solid up to this height under the girder; taller spans get piers.
pub(super) const EMBANKMENT_MAX_M: f32 = 4.5;

pub(super) fn append_deck(plan: &Plan, trim: [u8; 4], fid: u32, mesh: &mut BuildingMesh) {
    let asphalt = [54, 58, 64, BRIDGE_DECK_ALPHA];
    let soffit = shade(trim, 22);
    let hw = plan.width * 0.5;
    let ah = hw - SIDEWALK_M;
    for (idx, pair) in plan.samples.windows(2).enumerate() {
        let [a, b] = pair else { continue };
        let ds = (b.s_m - a.s_m).max(1.0);
        let edge = |s: &DeckSample, r: f32, dy: f32| s.pos + s.right * r + Vec3::Y * dy;
        let (ga, gb) = (
            plan.ground.get(idx).copied().unwrap_or(0.0),
            plan.ground.get(idx + 1).copied().unwrap_or(0.0),
        );
        push_quad(
            mesh,
            [
                edge(a, -ah, 0.0),
                edge(a, ah, 0.0),
                edge(b, ah, 0.0),
                edge(b, -ah, 0.0),
            ],
            [[0.0, -ah], [0.0, ah], [ds, ah], [ds, -ah]],
            asphalt,
            MeshSurfaceKind::Other,
            fid,
        );
        let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        for sgn in [-1.0_f32, 1.0] {
            append_edge(plan, (a, ga), (b, gb), sgn, trim, fid, mesh);
        }
        push_quad(
            mesh,
            [
                edge(a, -hw, -plan.thick),
                edge(a, hw, -plan.thick),
                edge(b, hw, -plan.thick),
                edge(b, -hw, -plan.thick),
            ],
            uv,
            soffit,
            MeshSurfaceKind::Wall,
            fid,
        );
    }
}

fn append_edge(
    plan: &Plan,
    (a, ga): (&DeckSample, f32),
    (b, gb): (&DeckSample, f32),
    sgn: f32,
    trim: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let walk = shade(trim, -22);
    let hw = plan.width * 0.5;
    let ah = hw - SIDEWALK_M;
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let edge = |s: &DeckSample, r: f32, dy: f32| s.pos + s.right * r + Vec3::Y * dy;
    let sidewalk = [
        edge(a, sgn * ah, KERB_M),
        edge(a, sgn * hw, KERB_M),
        edge(b, sgn * hw, KERB_M),
        edge(b, sgn * ah, KERB_M),
    ];
    push_quad(mesh, sidewalk, uv, walk, MeshSurfaceKind::Roof, fid);
    let kerb = [
        edge(a, sgn * ah, 0.0),
        edge(b, sgn * ah, 0.0),
        edge(b, sgn * ah, KERB_M),
        edge(a, sgn * ah, KERB_M),
    ];
    push_quad(mesh, kerb, uv, walk, MeshSurfaceKind::Wall, fid);
    let rail = |s: &DeckSample| {
        edge(
            s,
            sgn * (hw - PARAPET_W_M * 0.5),
            KERB_M + PARAPET_H_M * 0.5,
        )
    };
    push_prism(mesh, rail(a), rail(b), PARAPET_W_M, PARAPET_H_M, trim, fid);
    let fascia = [
        edge(a, sgn * hw, KERB_M),
        edge(b, sgn * hw, KERB_M),
        edge(b, sgn * hw, -plan.thick),
        edge(a, sgn * hw, -plan.thick),
    ];
    push_quad(mesh, fascia, uv, trim, MeshSurfaceKind::Wall, fid);
    append_fill_wall(plan, (a, ga), (b, gb), sgn * hw, trim, fid, mesh);
}

fn append_fill_wall(
    plan: &Plan,
    (a, ga): (&DeckSample, f32),
    (b, gb): (&DeckSample, f32),
    r: f32,
    trim: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let gap_a = a.pos.y - plan.thick - ga;
    let gap_b = b.pos.y - plan.thick - gb;
    let exposed = gap_a > 0.1 || gap_b > 0.1;
    if !exposed || gap_a > EMBANKMENT_MAX_M || gap_b > EMBANKMENT_MAX_M {
        return;
    }
    let pt = |s: &DeckSample, y: f32| s.pos + s.right * r + Vec3::Y * y;
    push_quad(
        mesh,
        [
            pt(a, -plan.thick),
            pt(b, -plan.thick),
            pt(b, gb - b.pos.y - 0.6),
            pt(a, ga - a.pos.y - 0.6),
        ],
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        [trim[0], trim[1], trim[2], BRIDGE_STRUCT_ALPHA],
        MeshSurfaceKind::Wall,
        fid,
    );
}
