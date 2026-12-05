//! Open Warren steel side trusses, curved cantilever upper chords, and parabolic under-deck steel arches.

use earth3d_core::BridgeSpec;
use glam::Vec3;

use super::DeckSample;
use super::shape::push_prism;
use super::towers::TowerLoc;
use crate::mesh::BuildingMesh;

pub(super) fn append_open_deck_truss(
    br: &BridgeSpec,
    samples: &[DeckSample],
    trim_rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let off = br.deck_width_m * 0.49;
    // Stacked roadways hang inside the stiffening truss, so its bottom chord runs below the lowest.
    let h = br
        .deck_thickness_m
        .max(3.5)
        .max(super::deck::deepest_drop_m(br) + 1.6);
    let chord_w = 0.55;
    let web_w = 0.36;
    let top_off = if br.deck_levels >= 2 { 1.9 } else { 1.4 };

    for (idx, pair) in samples.windows(2).enumerate() {
        let [a, b] = pair else { continue };
        for sgn in [-1.0_f32, 1.0_f32] {
            let a_bot = a.pos + a.right * (sgn * off) - Vec3::Y * h;
            let b_bot = b.pos + b.right * (sgn * off) - Vec3::Y * h;
            let a_top = a.pos + a.right * (sgn * off) + Vec3::Y * top_off;
            let b_top = b.pos + b.right * (sgn * off) + Vec3::Y * top_off;

            push_prism(mesh, a_bot, b_bot, chord_w, chord_w, trim_rgba, fid);
            push_prism(mesh, a_top, b_top, chord_w, chord_w, trim_rgba, fid);
            push_prism(mesh, a_bot, a_top, web_w, web_w, trim_rgba, fid);
            if idx % 2 == 0 {
                push_prism(mesh, a_bot, b_top, web_w, web_w, trim_rgba, fid);
            } else {
                push_prism(mesh, a_top, b_bot, web_w, web_w, trim_rgba, fid);
            }
        }
        if br.deck_levels >= 2 && idx % 3 == 0 {
            let l_ov = a.pos - a.right * off + Vec3::Y * (top_off + 1.2);
            let r_ov = a.pos + a.right * off + Vec3::Y * (top_off + 1.2);
            push_prism(mesh, l_ov, r_ov, 0.45, 0.45, trim_rgba, fid);
        }
    }
}

pub(super) fn append_cantilever_truss(
    br: &BridgeSpec,
    samples: &[DeckSample],
    towers: &[TowerLoc],
    trim_rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    if towers.is_empty() || samples.len() < 4 {
        return;
    }
    let off = br.deck_width_m * 0.49;
    let top_ys: Vec<Vec3> = samples
        .iter()
        .map(|s| {
            let h_above = cantilever_upper_chord_y(s.s_m, s.pos.y, towers);
            Vec3::new(s.pos.x, h_above, s.pos.z)
        })
        .collect();

    for sgn in [-1.0_f32, 1.0_f32] {
        for (idx, pair) in samples.windows(2).enumerate() {
            let [a, b] = pair else { continue };
            let (Some(&ta), Some(&tb)) = (top_ys.get(idx), top_ys.get(idx.wrapping_add(1))) else {
                continue;
            };
            let ua = ta + a.right * (sgn * off);
            let ub = tb + b.right * (sgn * off);
            let da = a.pos + a.right * (sgn * off);
            let db = b.pos + b.right * (sgn * off);
            push_prism(mesh, ua, ub, 0.85, 0.85, trim_rgba, fid);
            push_prism(mesh, da, ua, 0.55, 0.55, trim_rgba, fid);
            if idx % 2 == 0 {
                push_prism(mesh, da, ub, 0.48, 0.48, trim_rgba, fid);
            } else {
                push_prism(mesh, ua, db, 0.48, 0.48, trim_rgba, fid);
            }
        }
    }
}

pub(super) fn append_arch_ribs(
    br: &BridgeSpec,
    samples: &[DeckSample],
    trim_rgba: [u8; 4],
    origin_alt: f32,
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let total_len = samples.last().map_or(1.0, |s| s.s_m).max(1.0);
    let hw = br.deck_width_m * 0.42;
    let spring_y = 6.0 - origin_alt;

    for sgn in [-1.0_f32, 1.0_f32] {
        let arch_pts: Vec<Vec3> = samples
            .iter()
            .map(|s| {
                let u = ((s.s_m / total_len) * 3.0).fract();
                let rise = 4.0 * u * (1.0 - u);
                let y = spring_y + (s.pos.y - 2.0 - spring_y) * rise;
                Vec3::new(s.pos.x, y, s.pos.z) + s.right * (sgn * hw)
            })
            .collect();
        for win in arch_pts.windows(2) {
            let [a, b] = win else { continue };
            push_prism(mesh, *a, *b, 0.85, 1.1, trim_rgba, fid);
        }
        for (idx, s) in samples.iter().enumerate() {
            if let Some(&ap) = arch_pts.get(idx)
                && s.pos.y > ap.y + 1.2
            {
                push_prism(
                    mesh,
                    ap,
                    s.pos + s.right * (sgn * hw),
                    0.45,
                    0.45,
                    trim_rgba,
                    fid,
                );
            }
        }
    }
}

fn cantilever_upper_chord_y(s_m: f32, deck_y: f32, towers: &[TowerLoc]) -> f32 {
    let mut best_y = deck_y + 11.0;
    for tw in towers {
        let span = 210.0_f32;
        let d = (s_m - tw.s_m).abs();
        if d < span {
            let t = 1.0 - d / span;
            let peak = deck_y + 11.0 + (tw.top_y - deck_y - 11.0) * (t * t);
            best_y = best_y.max(peak);
        }
    }
    best_y
}
