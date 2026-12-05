//! Regularly spaced hammerhead piers carrying the generic deck down to the terrain or seabed.

use super::Plan;
use super::deck::EMBANKMENT_MAX_M;
use crate::bridge_mesh::shape::{Frame, push_column, push_oriented_box, shade};
use crate::mesh::BuildingMesh;
use glam::Vec3;

const TARGET_SPAN_M: f32 = 38.0;
const TALL_SPAN_M: f32 = 52.0;
const CAP_H_M: f32 = 1.5;

/// Places piers between the abutments, skipping `skip` (a clear main span) when given.
pub(super) fn append_piers(
    plan: &Plan,
    skip: Option<(f32, f32)>,
    trim: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let rgba = shade(trim, 14);
    let tall = plan
        .samples
        .iter()
        .zip(&plan.ground)
        .any(|(s, g)| s.pos.y - g > 22.0);
    let spacing = if tall { TALL_SPAN_M } else { TARGET_SPAN_M };
    let spans = ((plan.total / spacing).ceil() as usize).max(1);
    for k in 1..spans {
        let s = plan.total * (k as f32) / (spans as f32);
        if skip.is_some_and(|(a, b)| s > a && s < b) {
            continue;
        }
        append_pier_at(plan, s, rgba, fid, mesh);
    }
}

/// One hammerhead pier under the deck at distance `s`; skipped where approach fill carries the girder.
pub(super) fn append_pier_at(
    plan: &Plan,
    s: f32,
    rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let deck = plan.sample_at(s);
    let ground = plan.footing_y(s);
    let bottom = deck.pos.y - plan.thick;
    if bottom - ground <= EMBANKMENT_MAX_M {
        return;
    }
    let fr = Frame {
        origin: deck.pos,
        right: deck.right,
        fwd: Vec3::Y.cross(deck.right).normalize_or_zero(),
    };
    let col_top = bottom - CAP_H_M;
    let h = col_top - ground + 1.2;
    let cx = 0.5 * (col_top + ground - 1.2);
    let columns: &[f32] = if plan.width >= 18.0 {
        &[-0.26, 0.26]
    } else {
        &[0.0]
    };
    let col_w = if columns.len() > 1 {
        2.2
    } else {
        (plan.width * 0.3).clamp(2.4, 4.5)
    };
    for &c in columns {
        push_column(
            mesh,
            fr.at(c * plan.width, cx, 0.0),
            (fr.right, Vec3::Y, fr.fwd),
            (col_w, h, 2.8),
            rgba,
            fid,
        );
    }
    push_oriented_box(
        mesh,
        fr.at(0.0, col_top + CAP_H_M * 0.5, 0.0),
        fr.right,
        Vec3::Y,
        fr.fwd,
        plan.width * 0.84,
        CAP_H_M,
        3.4,
        shade(rgba, -8),
        fid,
    );
    if !plan.is_wet(s) {
        return;
    }
    push_oriented_box(
        mesh,
        fr.at(0.0, ground + 0.4, 0.0),
        fr.right,
        Vec3::Y,
        fr.fwd,
        plan.width * 0.52 + col_w,
        1.6,
        4.4,
        shade(rgba, 18),
        fid,
    );
}
