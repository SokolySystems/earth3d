//! Portal headwall with arched bores, wing walls, approach roadway, and a short backing behind the face.

use earth3d_core::TunnelPortalSpec;
use glam::Vec3;

use super::{TUNNEL_BORE_ALPHA, TUNNEL_STRUCT_ALPHA};
use crate::bridge_mesh::BRIDGE_DECK_ALPHA;
use crate::bridge_mesh::shape::{
    ArchBay, ArchKind, Frame, push_oriented_box, push_quad, push_side_slab, shade,
};
use crate::mesh::BuildingMesh;
use earth3d_core::MeshSurfaceKind;

const HEADWALL_DEPTH_M: f32 = 3.2;
const PIER_M: f32 = 2.2;
/// Bore panels sit behind the face so the stone reveal reads as depth.
const BORE_RECESS_M: f32 = 0.5;
const BORE_DEPTH_M: f32 = 3.6;
/// Wall crest above the surrounding ground.
const PARAPET_M: f32 = 1.0;
const ROAD_LIFT_M: f32 = 0.22;
/// Longest wing-wall run; longer cuts would slice through surface streets.
const MAX_APPROACH_M: f32 = 60.0;
/// Backing behind the headwall stays at parapet height and as wide as the face so it never
/// spreads over neighbouring blocks.
const BACKING_RUN_M: f32 = 6.0;

pub(super) fn append_portal(
    tp: &TunnelPortalSpec,
    fr: &Frame,
    ground_y: f32,
    stone: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let hw = tp.width_m * 0.5;
    let h = tp.height_m.max(5.5);
    let bores = usize::from(tp.bore_count).clamp(1, 3);
    append_headwall(fr, ground_y, hw, h, bores, stone, fid, mesh);
    append_approach(
        fr,
        ground_y,
        hw,
        tp.ground_rise_m.max(0.0),
        tp.approach_len_m.clamp(10.0, MAX_APPROACH_M),
        stone,
        fid,
        mesh,
    );
    append_berm(fr, ground_y, hw, h, stone, fid, mesh);
}

#[allow(clippy::too_many_arguments)]
fn append_headwall(
    fr: &Frame,
    ground_y: f32,
    hw: f32,
    h: f32,
    bores: usize,
    stone: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let cell_w = hw * 2.0 / (bores as f32);
    let dark = [10, 12, 16, TUNNEL_BORE_ALPHA];
    for i in 0..bores {
        let centre = -hw + cell_w * (i as f32 + 0.5);
        let left = if i == 0 {
            -(hw + PIER_M)
        } else {
            centre - cell_w * 0.5
        };
        let right = if i + 1 == bores {
            hw + PIER_M
        } else {
            centre + cell_w * 0.5
        };
        let bay = ArchBay {
            cell: (left, right),
            centre,
            half_w: cell_w * 0.5 - PIER_M * 0.5,
            jamb_floor: (ground_y, ground_y),
            spring_y: ground_y + h * 0.62,
            apex_y: ground_y + h,
            top_y: ground_y + h + 2.0,
            kind: ArchKind::Round,
            depth: (0.0, HEADWALL_DEPTH_M),
        };
        bay.push(mesh, fr, stone, fid);
        let bore = ArchBay {
            depth: (BORE_RECESS_M, BORE_DEPTH_M),
            ..bay
        };
        bore.push_opening(mesh, fr, ground_y, dark, fid);
    }
    push_oriented_box(
        mesh,
        fr.at(0.0, ground_y + h + 2.6, HEADWALL_DEPTH_M * 0.5 - 0.3),
        fr.right,
        Vec3::Y,
        fr.fwd,
        hw * 2.0 + PIER_M * 2.0 + 1.6,
        1.2,
        HEADWALL_DEPTH_M + 1.0,
        shade(stone, -14),
        fid,
    );
}

#[allow(clippy::too_many_arguments)]
fn append_approach(
    fr: &Frame,
    ground_y: f32,
    hw: f32,
    rise: f32,
    len: f32,
    stone: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let road = [48, 52, 58, BRIDGE_DECK_ALPHA];
    let y = ground_y + ROAD_LIFT_M;
    push_quad(
        mesh,
        [
            fr.at(-hw, y, -len),
            fr.at(hw, y, -len),
            fr.at(hw, y, 0.0),
            fr.at(-hw, y, 0.0),
        ],
        [[0.0, -hw], [0.0, hw], [len, hw], [len, -hw]],
        road,
        MeshSurfaceKind::Other,
        fid,
    );
    // Retaining walls follow the hillside: a parapet high at the outer end, and `rise` taller at
    // the headwall where the road has sunk below the ground behind it.
    let wall_top = ground_y + rise + PARAPET_M;
    for sgn in [-1.0_f32, 1.0] {
        let (r0, r1) = (sgn * (hw + 0.1), sgn * (hw + 1.5));
        let quad = [
            (0.0, ground_y - 0.5),
            (-len, ground_y - 0.5),
            (-len, ground_y + PARAPET_M),
            (0.0, wall_top),
        ];
        push_side_slab(
            mesh,
            fr,
            quad,
            (r0.min(r1), r0.max(r1)),
            shade(stone, -6),
            fid,
        );
        let coping = [
            (0.0, wall_top),
            (-len, ground_y + PARAPET_M),
            (-len, ground_y + PARAPET_M + 0.3),
            (0.0, wall_top + 0.3),
        ];
        let (c0, c1) = (sgn * (hw - 0.1), sgn * (hw + 1.8));
        push_side_slab(
            mesh,
            fr,
            coping,
            (c0.min(c1), c0.max(c1)),
            shade(stone, -20),
            fid,
        );
    }
}

fn append_berm(
    fr: &Frame,
    ground_y: f32,
    hw: f32,
    h: f32,
    stone: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let earth = [
        stone[0].saturating_sub(40),
        stone[1].saturating_sub(24),
        stone[2].saturating_sub(40),
        TUNNEL_STRUCT_ALPHA,
    ];
    let quad = [
        (HEADWALL_DEPTH_M - 0.05, ground_y - 0.5),
        (HEADWALL_DEPTH_M + BACKING_RUN_M, ground_y - 0.5),
        (HEADWALL_DEPTH_M + BACKING_RUN_M, ground_y + 0.4),
        (HEADWALL_DEPTH_M - 0.05, ground_y + h + 1.9),
    ];
    push_side_slab(mesh, fr, quad, (-hw, hw), earth, fid);
}
