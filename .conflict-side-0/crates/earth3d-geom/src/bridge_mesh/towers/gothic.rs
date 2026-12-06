//! Gothic stone suspension tower with twin pointed-arch portals and a notched central pier.

use glam::Vec3;

use super::TowerCtx;
use crate::bridge_mesh::shape::{ArchBay, ArchKind, push_oriented_box, push_slab, shade};
use crate::mesh::BuildingMesh;

const BODY_DEPTH_M: f32 = 14.2;
/// Free height above the roadway under the central pier so the promenade passes through.
const PROMENADE_CLEARANCE_M: f32 = 6.5;

pub(super) fn append(cx: &TowerCtx, mesh: &mut BuildingMesh) {
    let fr = cx.frame();
    let deck_y = cx.s.pos.y;
    let half = cx.hw * 1.14;
    let stone = cx.rgba;
    let half_d = BODY_DEPTH_M * 0.5;
    let ped_top = deck_y.min(cx.br.approach_elev_m.max(9.0)) + 1.5;
    let floor_y = deck_y - 1.5;

    let ped_h = (ped_top - cx.base_y).max(1.0);
    push_oriented_box(
        mesh,
        fr.at(0.0, cx.base_y + ped_h * 0.5, 0.0),
        fr.right,
        Vec3::Y,
        fr.fwd,
        half * 2.0 + 3.0,
        ped_h,
        BODY_DEPTH_M + 2.6,
        shade(stone, 10),
        cx.fid,
    );
    if floor_y > ped_top {
        let quad = [
            (-half, ped_top),
            (half, ped_top),
            (half, floor_y),
            (-half, floor_y),
        ];
        push_slab(mesh, &fr, quad, (-half_d, half_d), stone, cx.fid);
    }

    append_bays_and_crown(cx, mesh);
}

fn append_bays_and_crown(cx: &TowerCtx, mesh: &mut BuildingMesh) {
    let fr = cx.frame();
    let deck_y = cx.s.pos.y;
    let half = cx.hw * 1.14;
    let stone = cx.rgba;
    let trim = shade(stone, -14);
    let half_d = BODY_DEPTH_M * 0.5;
    let floor_y = deck_y - 1.5;
    let crown_cap = cx.top_y - 3.2;
    let spring_y = deck_y + 12.5;
    let apex_y = (cx.top_y - 14.0).max(spring_y + 8.0);
    let notch_y = deck_y + PROMENADE_CLEARANCE_M;
    let centre = half * 0.40;
    for sign in [-1.0_f32, 1.0] {
        let bay = ArchBay {
            cell: if sign < 0.0 {
                (-half, 0.0)
            } else {
                (0.0, half)
            },
            centre: sign * centre,
            half_w: half * 0.28,
            jamb_floor: if sign < 0.0 {
                (floor_y, notch_y)
            } else {
                (notch_y, floor_y)
            },
            spring_y,
            apex_y,
            top_y: crown_cap,
            kind: ArchKind::Pointed,
            depth: (-half_d, half_d),
        };
        bay.push(mesh, &fr, stone, cx.fid);
    }

    push_oriented_box(
        mesh,
        fr.at(0.0, spring_y, 0.0),
        fr.right,
        Vec3::Y,
        fr.fwd,
        half * 2.0 + 1.2,
        1.0,
        BODY_DEPTH_M + 1.2,
        trim,
        cx.fid,
    );
    push_oriented_box(
        mesh,
        fr.at(0.0, crown_cap + 1.6, 0.0),
        fr.right,
        Vec3::Y,
        fr.fwd,
        half * 2.0 + 2.2,
        3.2,
        BODY_DEPTH_M + 2.4,
        trim,
        cx.fid,
    );
    for (sr, sf) in [(-1.0_f32, -1.0_f32), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
        push_oriented_box(
            mesh,
            fr.at(sr * (half - 0.4), cx.top_y + 2.4, sf * (half_d - 0.2)),
            fr.right,
            Vec3::Y,
            fr.fwd,
            2.6,
            5.6,
            2.6,
            trim,
            cx.fid,
        );
    }
}
