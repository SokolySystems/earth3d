//! Slender main catenary cables, vertical suspender ropes, and Brooklyn Bridge fanned diagonal stays.

use earth3d_core::{BridgeSpec, BridgeStyle};
use glam::Vec3;

use super::BRIDGE_STRUCT_ALPHA;
use super::DeckSample;
use super::towers::{TowerLoc, push_prism};
use crate::mesh::BuildingMesh;

pub(super) fn append_suspension_cables(
    br: &BridgeSpec,
    samples: &[DeckSample],
    towers: &[TowerLoc],
    struct_rgb: [u8; 3],
    origin_alt: f32,
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let (Some(t0), Some(t1)) = (towers.first(), towers.last()) else {
        return;
    };
    if samples.len() < 3 || (t1.s_m - t0.s_m).abs() < 20.0 {
        return;
    }
    let cable_rgb = if br.style == BridgeStyle::GothicSuspension {
        [156, 152, 144]
    } else {
        struct_rgb
    };
    let cable_rgba = [
        cable_rgb[0],
        cable_rgb[1],
        cable_rgb[2],
        BRIDGE_STRUCT_ALPHA,
    ];
    let hw = br.deck_width_m * 0.47;
    let sag_y = br.cable_sag_m - origin_alt;
    let total_len = samples.last().map_or(1.0, |s| s.s_m).max(1.0);
    let four = br.cable_count >= 4;
    let offsets: &[f32] = if four {
        &[-hw, -hw * 0.42, hw * 0.42, hw]
    } else {
        &[-hw, hw]
    };

    for &lat_off in offsets {
        let pts: Vec<Vec3> = samples
            .iter()
            .map(|s| {
                let y = cable_elevation(s.s_m, total_len, t0, t1, sag_y, s.pos.y);
                Vec3::new(s.pos.x, y, s.pos.z) + s.right * lat_off
            })
            .collect();
        for win in pts.windows(2) {
            let [a, b] = win else { continue };
            push_prism(mesh, *a, *b, 0.44, 0.44, cable_rgba, fid);
        }
        for (idx, s) in samples.iter().enumerate() {
            if let Some(&cp) = pts.get(idx)
                && cp.y > s.pos.y + 1.5
            {
                let dp = s.pos + s.right * lat_off;
                push_prism(mesh, dp, cp, 0.12, 0.12, cable_rgba, fid);
            }
        }
    }

    if br.style == BridgeStyle::GothicSuspension {
        append_diagonal_stays(samples, towers, hw, cable_rgba, fid, mesh);
    }
}

fn append_diagonal_stays(
    samples: &[DeckSample],
    towers: &[TowerLoc],
    hw: f32,
    cable_rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    for tw in towers {
        let top_base = Vec3::new(tw.sample.pos.x, tw.top_y - 4.0, tw.sample.pos.z);
        for (idx, s) in samples.iter().enumerate() {
            if idx % 2 != 0 {
                continue;
            }
            let dist = (s.s_m - tw.s_m).abs();
            if !(22.0..=185.0).contains(&dist) {
                continue;
            }
            for sgn in [-hw, hw] {
                let anchor_top = top_base + tw.sample.right * sgn;
                let deck_pt = s.pos + s.right * sgn;
                push_prism(mesh, anchor_top, deck_pt, 0.11, 0.11, cable_rgba, fid);
            }
        }
    }
}

fn cable_elevation(
    s: f32,
    total_len: f32,
    t0: &TowerLoc,
    t1: &TowerLoc,
    sag_y: f32,
    deck_y: f32,
) -> f32 {
    if s <= t0.s_m {
        let u = (s / t0.s_m.max(1.0)).clamp(0.0, 1.0);
        deck_y + (t0.top_y - deck_y) * (u * u)
    } else if s >= t1.s_m {
        let u = ((total_len - s) / (total_len - t1.s_m).max(1.0)).clamp(0.0, 1.0);
        deck_y + (t1.top_y - deck_y) * (u * u)
    } else {
        let u = ((s - t0.s_m) / (t1.s_m - t0.s_m).max(1.0)).clamp(0.0, 1.0);
        let top = t0.top_y + (t1.top_y - t0.top_y) * u;
        let arch = 4.0 * u * (1.0 - u);
        top - (top - sag_y) * arch
    }
}
