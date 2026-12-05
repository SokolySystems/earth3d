//! Tapered four-leg steel lattice tower with X-braced panels above a clear roadway portal.

use glam::Vec3;

use super::TowerCtx;
use crate::bridge_mesh::shape::{push_oriented_box, push_prism, shade};
use crate::mesh::BuildingMesh;

const LEG_MARGIN_M: f32 = 2.2;
const LEG_SECTION_M: f32 = 2.3;
const LEG_SPREAD_M: f32 = 3.8;
const MEMBER_M: f32 = 1.1;
const DECK_HEADROOM_M: f32 = 9.5;
const TIERS: usize = 4;

pub(super) fn append(cx: &TowerCtx, mesh: &mut BuildingMesh) {
    let fr = cx.frame();
    let steel = cx.rgba;
    let leg_base = cx.br.deck_width_m * 0.5 + LEG_MARGIN_M;
    let leg_top = leg_base * 0.84;
    let y_foot = 5.8_f32.max(cx.base_y + 6.0);

    let pier_h = (y_foot - cx.base_y).max(1.0);
    push_oriented_box(
        mesh,
        fr.at(0.0, cx.base_y + pier_h * 0.5, 0.0),
        fr.right,
        Vec3::Y,
        fr.fwd,
        (leg_base + 3.0) * 2.0,
        pier_h,
        11.0,
        shade([126, 122, 116, cx.rgba[3]], 14),
        cx.fid,
    );

    let leg_r = |y: f32| {
        let u = ((y - y_foot) / (cx.top_y - y_foot).max(1.0)).clamp(0.0, 1.0);
        leg_base + (leg_top - leg_base) * u
    };
    for sr in [-1.0_f32, 1.0] {
        for sf in [-1.0_f32, 1.0] {
            let a = fr.at(sr * leg_r(y_foot), y_foot, sf * LEG_SPREAD_M);
            let b = fr.at(sr * leg_r(cx.top_y), cx.top_y, sf * LEG_SPREAD_M);
            push_prism(mesh, a, b, LEG_SECTION_M, LEG_SECTION_M, steel, cx.fid);
        }
    }

    append_bracing(cx, y_foot, leg_base, mesh);
}

fn append_bracing(cx: &TowerCtx, y_foot: f32, leg_base: f32, mesh: &mut BuildingMesh) {
    let fr = cx.frame();
    let steel = cx.rgba;
    let leg_top = leg_base * 0.84;
    let leg_r = |y: f32| {
        let u = ((y - y_foot) / (cx.top_y - y_foot).max(1.0)).clamp(0.0, 1.0);
        leg_base + (leg_top - leg_base) * u
    };
    let y_low = (cx.s.pos.y + DECK_HEADROOM_M).max(y_foot + 6.0);
    let dy = (cx.top_y - 2.0 - y_low) / (TIERS as f32);
    let brace = shade(steel, -10);
    for t in 0..=TIERS {
        let y = y_low + dy * (t as f32);
        let r = leg_r(y);
        for sf in [-1.0_f32, 1.0] {
            let (l, rt) = (
                fr.at(-r, y, sf * LEG_SPREAD_M),
                fr.at(r, y, sf * LEG_SPREAD_M),
            );
            push_prism(mesh, l, rt, MEMBER_M * 1.3, MEMBER_M * 1.3, steel, cx.fid);
        }
        for sr in [-1.0_f32, 1.0] {
            let (a, b) = (
                fr.at(sr * r, y, -LEG_SPREAD_M),
                fr.at(sr * r, y, LEG_SPREAD_M),
            );
            push_prism(mesh, a, b, MEMBER_M, MEMBER_M, steel, cx.fid);
        }
        if t == TIERS {
            continue;
        }
        let (y1, r1) = (y + dy, leg_r(y + dy));
        let member = |mesh: &mut BuildingMesh, p: Vec3, q: Vec3| {
            push_prism(mesh, p, q, MEMBER_M, MEMBER_M, brace, cx.fid);
        };
        for sf in [-1.0_f32, 1.0] {
            let f = sf * LEG_SPREAD_M;
            member(mesh, fr.at(-r, y, f), fr.at(r1, y1, f));
            member(mesh, fr.at(r, y, f), fr.at(-r1, y1, f));
        }
        for sr in [-1.0_f32, 1.0] {
            let (ra, rb) = (sr * r, sr * r1);
            member(
                mesh,
                fr.at(ra, y, -LEG_SPREAD_M),
                fr.at(rb, y1, LEG_SPREAD_M),
            );
            member(
                mesh,
                fr.at(ra, y, LEG_SPREAD_M),
                fr.at(rb, y1, -LEG_SPREAD_M),
            );
        }
    }
    push_oriented_box(
        mesh,
        fr.at(0.0, cx.top_y + 1.0, 0.0),
        fr.right,
        Vec3::Y,
        fr.fwd,
        leg_top * 2.0 + 3.0,
        2.0,
        LEG_SPREAD_M * 2.0 + 3.0,
        shade(steel, 6),
        cx.fid,
    );
}
