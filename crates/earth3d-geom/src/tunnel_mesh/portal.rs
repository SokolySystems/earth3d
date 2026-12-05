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
/// Masonry between the bore crown and the top of the headwall.
const SPANDREL_M: f32 = 1.2;
const COPING_M: f32 = 0.3;
const ROAD_LIFT_M: f32 = 0.22;
/// Longest wing-wall run; longer cuts would slice through surface streets.
const MAX_APPROACH_M: f32 = 60.0;
/// Backing behind the headwall stays at parapet height and as wide as the face so it never
/// spreads over neighbouring blocks.
const BACKING_RUN_M: f32 = 6.0;
/// Steepest ramp down into a cutting.
pub(super) const MAX_APPROACH_GRADE: f32 = 0.12;

/// Heights of one portal in tile-local metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PortalLevels {
    /// Road surface grade where the approach meets the street.
    pub outer_y: f32,
    /// Ground level around and behind the headwall.
    pub grade_y: f32,
    /// Approach floor at the mouth.
    pub mouth_y: f32,
    /// Top of the headwall masonry (the coping sits on it).
    pub top_y: f32,
}

/// The approach descends in its cutting until the bore crown plus spandrel stays under the
/// parapet, but never steeper than [`MAX_APPROACH_GRADE`]: on a short approach the headwall
/// stands above the ground by whatever depth the ramp could not reach. Where the hillside already
/// rises far enough the road stays at the street's grade.
pub(super) fn portal_levels(ground_y: f32, rise: f32, bore_h: f32, len: f32) -> PortalLevels {
    let grade_y = ground_y + rise.max(0.0);
    let needed = ground_y - (grade_y + PARAPET_M - SPANDREL_M - bore_h);
    let mouth_y = ground_y - needed.clamp(0.0, MAX_APPROACH_GRADE * len.max(0.0));
    PortalLevels {
        outer_y: ground_y,
        grade_y,
        mouth_y,
        top_y: (mouth_y + bore_h + SPANDREL_M).max(grade_y + PARAPET_M),
    }
}

/// Length of the modelled open cut outside the mouth.
pub(super) fn approach_len_m(tp: &TunnelPortalSpec) -> f32 {
    tp.approach_len_m.clamp(10.0, MAX_APPROACH_M)
}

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
    let len = approach_len_m(tp);
    let lv = portal_levels(ground_y, tp.ground_rise_m, h, len);
    append_headwall(fr, &lv, hw, h, bores, stone, fid, mesh);
    append_approach(fr, &lv, hw, len, stone, fid, mesh);
    append_berm(fr, &lv, hw, stone, fid, mesh);
}

#[allow(clippy::too_many_arguments)]
fn append_headwall(
    fr: &Frame,
    lv: &PortalLevels,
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
            jamb_floor: (lv.mouth_y, lv.mouth_y),
            spring_y: lv.mouth_y + h * 0.62,
            apex_y: lv.mouth_y + h,
            top_y: lv.top_y,
            kind: ArchKind::Round,
            depth: (0.0, HEADWALL_DEPTH_M),
        };
        bay.push(mesh, fr, stone, fid);
        let bore = ArchBay {
            depth: (BORE_RECESS_M, BORE_DEPTH_M),
            ..bay
        };
        bore.push_opening(mesh, fr, lv.mouth_y, dark, fid);
    }
    push_oriented_box(
        mesh,
        fr.at(0.0, lv.top_y + COPING_M * 0.5, HEADWALL_DEPTH_M * 0.5 - 0.3),
        fr.right,
        Vec3::Y,
        fr.fwd,
        hw * 2.0 + PIER_M * 2.0 + 1.6,
        COPING_M,
        HEADWALL_DEPTH_M + 1.0,
        shade(stone, -14),
        fid,
    );
}

fn append_approach(
    fr: &Frame,
    lv: &PortalLevels,
    hw: f32,
    len: f32,
    stone: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let road = [48, 52, 58, BRIDGE_DECK_ALPHA];
    let (y0, y1) = (lv.outer_y + ROAD_LIFT_M, lv.mouth_y + ROAD_LIFT_M);
    // One quad: the viewer reads the outer end and the mouth from its first and last uv.x.
    push_quad(
        mesh,
        [
            fr.at(-hw, y0, -len),
            fr.at(hw, y0, -len),
            fr.at(hw, y1, 0.0),
            fr.at(-hw, y1, 0.0),
        ],
        [[0.0, -hw], [0.0, hw], [len, hw], [len, -hw]],
        road,
        MeshSurfaceKind::Other,
        fid,
    );
    // Retaining walls run from the sinking floor up to a parapet over the ground beside them at the
    // street end, and meet the headwall top at the mouth.
    let (outer_top, head_top) = (lv.outer_y + PARAPET_M, lv.top_y);
    for sgn in [-1.0_f32, 1.0] {
        let (r0, r1) = (sgn * (hw + 0.1), sgn * (hw + 1.5));
        let quad = [
            (0.0, lv.mouth_y - 0.5),
            (-len, lv.outer_y - 0.5),
            (-len, outer_top),
            (0.0, head_top),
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
            (0.0, head_top),
            (-len, outer_top),
            (-len, outer_top + COPING_M),
            (0.0, head_top + COPING_M),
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
    lv: &PortalLevels,
    hw: f32,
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
        (HEADWALL_DEPTH_M - 0.05, lv.mouth_y - 0.5),
        (HEADWALL_DEPTH_M + BACKING_RUN_M, lv.mouth_y - 0.5),
        (HEADWALL_DEPTH_M + BACKING_RUN_M, lv.grade_y + 0.4),
        (HEADWALL_DEPTH_M - 0.05, lv.top_y),
    ];
    push_side_slab(mesh, fr, quad, (-hw, hw), earth, fid);
}
