//! Twin H-frame pylons with fan stay cables for long generic water crossings.

use glam::Vec3;

use super::Plan;
use crate::bridge_mesh::shape::{Frame, push_oriented_box, push_prism, shade};
use crate::mesh::BuildingMesh;

const LEG_R_M: f32 = 2.8;
const LEG_F_M: f32 = 3.6;
const CABLE_M: f32 = 0.32;
/// Shortest mast that still reads as a cable-stayed pylon over the deck.
const MIN_PYLON_ABOVE_DECK_M: f32 = 28.0;
const ANCHOR_START_M: f32 = 7.0;
const CABLE_RGBA: [u8; 4] = [200, 198, 192, crate::bridge_mesh::BRIDGE_STRUCT_ALPHA];

/// Pylon stations along the span: the mapped ones, else a pair bracketing the wet reach so towers
/// stand at the shorelines.
pub(super) fn pylon_stations(plan: &Plan) -> Vec<f32> {
    if !plan.pylon_s.is_empty() {
        let mut mapped = plan.pylon_s.clone();
        mapped.sort_by(f32::total_cmp);
        return mapped;
    }
    let samples = plan.samples.iter().map(|s| s.s_m);
    let wet: Vec<f32> = samples.filter(|&s| plan.is_wet(s)).collect();
    let first = wet.first().copied().unwrap_or(plan.total * 0.3);
    let last = wet.last().copied().unwrap_or(plan.total * 0.7);
    let t = plan.total;
    vec![
        first.clamp(t * 0.2, t * 0.42),
        last.clamp(t * 0.58, t * 0.8),
    ]
}

/// Draws every pylon and its stays; returns the clear main span so piers skip it.
pub(super) fn append_pylons_and_cables(
    plan: &Plan,
    trim: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) -> Option<(f32, f32)> {
    let stations = pylon_stations(plan);
    let (&first, &last) = (stations.first()?, stations.last()?);
    let main = if stations.len() > 1 {
        (last - first) / ((stations.len() - 1) as f32)
    } else {
        plan.total * 0.55
    };
    if main < 120.0 {
        return None;
    }
    let fallback = (main * 0.2).clamp(28.0, 130.0);
    for (i, &p) in stations.iter().enumerate() {
        let height = pylon_height_above_deck(plan, p).unwrap_or(fallback);
        append_pylon(plan, p, height, trim, fid, mesh);
        let next = stations.get(i + 1).map_or(plan.total, |n| *n);
        let prev = i
            .checked_sub(1)
            .and_then(|k| stations.get(k))
            .map_or(0.0, |v| *v);
        let (fwd_gap, back_gap) = (next - p, p - prev);
        let share = |gap: f32, is_neighbour: bool| if is_neighbour { gap * 0.45 } else { gap };
        append_fan(
            plan,
            p,
            1.0,
            share(fwd_gap, i + 1 < stations.len()),
            height,
            fid,
            mesh,
        );
        append_fan(plan, p, -1.0, share(back_gap, i > 0), height, fid, mesh);
    }
    Some((first, last))
}

/// Height of the pylon at `s` above the deck, from the spec's pylon top when one was ingested.
pub(super) fn pylon_height_above_deck(plan: &Plan, s: f32) -> Option<f32> {
    let deck_y = plan.sample_at(s).pos.y;
    plan.pylon_top_y
        .map(|top| (top - deck_y).max(MIN_PYLON_ABOVE_DECK_M))
}

fn frame_at(plan: &Plan, s: f32) -> (Frame, f32) {
    let d = plan.sample_at(s);
    let fr = Frame {
        origin: d.pos,
        right: d.right,
        fwd: Vec3::Y.cross(d.right).normalize_or_zero(),
    };
    (fr, d.pos.y)
}

fn append_pylon(
    plan: &Plan,
    s: f32,
    height: f32,
    trim: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let (fr, deck_y) = frame_at(plan, s);
    let leg_r = plan.width * 0.5 + 1.8;
    let base = plan.footing_y(s) - 1.2;
    let top = deck_y + height;
    let concrete = shade(trim, 6);
    for sgn in [-1.0_f32, 1.0] {
        push_oriented_box(
            mesh,
            fr.at(sgn * leg_r, 0.5 * (base + top), 0.0),
            fr.right,
            Vec3::Y,
            fr.fwd,
            LEG_R_M,
            top - base,
            LEG_F_M,
            concrete,
            fid,
        );
    }
    let beam = |mesh: &mut BuildingMesh, y: f32, h: f32, depth: f32| {
        push_oriented_box(
            mesh,
            fr.at(0.0, y, 0.0),
            fr.right,
            Vec3::Y,
            fr.fwd,
            leg_r * 2.0,
            h,
            depth,
            shade(concrete, -6),
            fid,
        );
    };
    beam(mesh, deck_y - plan.thick - 1.6, 3.2, LEG_F_M + 0.6);
    beam(mesh, deck_y + height * 0.72, 2.4, LEG_F_M);
    beam(mesh, top - 1.2, 2.4, LEG_F_M);
}

fn append_fan(
    plan: &Plan,
    p: f32,
    dir: f32,
    reach: f32,
    height: f32,
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let (fr, deck_y) = frame_at(plan, p);
    let reach = reach.min(if dir > 0.0 { plan.total - p } else { p }) - 6.0;
    if reach <= ANCHOR_START_M + 12.0 {
        return;
    }
    let count = ((reach / 11.0) as usize).clamp(4, 14);
    let leg_r = plan.width * 0.5 + 1.8;
    for j in 0..count {
        let u = (j as f32) / ((count - 1) as f32);
        let s = p + dir * (ANCHOR_START_M + u * (reach - ANCHOR_START_M));
        let at_deck = plan.sample_at(s);
        let y_top = deck_y + height * (0.62 + 0.34 * u);
        for sgn in [-1.0_f32, 1.0] {
            let high = fr.at(sgn * leg_r, y_top, 0.0);
            let low =
                at_deck.pos + at_deck.right * (sgn * (plan.width * 0.5 - 0.4)) + Vec3::Y * 0.3;
            push_prism(mesh, high, low, CABLE_M, CABLE_M, CABLE_RGBA, fid);
        }
    }
}
