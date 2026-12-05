//! Slender main catenary cables anchored at stone anchorages, vertical suspender ropes, and Brooklyn fanned stays.

use earth3d_core::{BridgeSpec, BridgeStyle, geodetic_to_enu};
use glam::Vec3;

use super::shape::push_prism;
use super::towers::{TowerLoc, nearest_to_pos};
use super::{BRIDGE_STRUCT_ALPHA, DeckSample, to_yup};
use crate::mesh::BuildingMesh;

pub(super) fn append_suspension_cables(
    br: &BridgeSpec,
    samples: &[DeckSample],
    towers: &[TowerLoc],
    struct_rgb: [u8; 3],
    origin: (f64, f64, f64),
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let (Some(t0), Some(t1)) = (towers.first(), towers.last()) else {
        return;
    };
    if samples.len() < 3 || (t1.s_m - t0.s_m).abs() < 20.0 {
        return;
    }
    let origin_alt = origin.2 as f32;
    let total_len = samples.last().map_or(1.0, |s| s.s_m).max(1.0);
    let (s_start, s_end) = anchor_span_bounds(br, samples, origin, total_len);
    let cable_rgb = if br.style == BridgeStyle::MasonrySuspension {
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
    let offsets: &[f32] = if br.cable_count >= 4 {
        &[-hw, -hw * 0.42, hw * 0.42, hw]
    } else {
        &[-hw, hw]
    };

    for &lat_off in offsets {
        let mut pts: Vec<(usize, Vec3)> = Vec::new();
        for (idx, s) in samples.iter().enumerate() {
            if s.s_m + 15.0 < s_start || s.s_m - 15.0 > s_end {
                continue;
            }
            let sc = s.s_m.clamp(s_start, s_end);
            let y = cable_elevation(sc, s_start, s_end, t0, t1, sag_y, s.pos.y);
            pts.push((idx, Vec3::new(s.pos.x, y, s.pos.z) + s.right * lat_off));
        }
        for win in pts.windows(2) {
            let [(_, a), (_, b)] = win else { continue };
            push_prism(mesh, *a, *b, 0.44, 0.44, cable_rgba, fid);
        }
        for &(idx, cp) in &pts {
            if let Some(s) = samples.get(idx)
                && cp.y > s.pos.y + 1.5
            {
                let dp = s.pos + s.right * lat_off;
                push_prism(mesh, dp, cp, 0.12, 0.12, cable_rgba, fid);
            }
        }
    }

    if br.style == BridgeStyle::MasonrySuspension {
        append_diagonal_stays(samples, towers, hw, cable_rgba, fid, mesh);
    }
}

fn anchor_span_bounds(
    br: &BridgeSpec,
    samples: &[DeckSample],
    origin: (f64, f64, f64),
    total_len: f32,
) -> (f32, f32) {
    if br.anchorage_coords.len() < 2 {
        return (0.0, total_len);
    }
    let s0 = br
        .anchorage_coords
        .first()
        .and_then(|a| {
            nearest_to_pos(
                samples,
                to_yup(geodetic_to_enu(a.lon, a.lat, origin.2, origin)),
            )
        })
        .map_or(0.0, |s| s.s_m);
    let s1 = br
        .anchorage_coords
        .last()
        .and_then(|a| {
            nearest_to_pos(
                samples,
                to_yup(geodetic_to_enu(a.lon, a.lat, origin.2, origin)),
            )
        })
        .map_or(total_len, |s| s.s_m);
    if (s1 - s0).abs() < 40.0 {
        (0.0, total_len)
    } else {
        (s0.min(s1), s0.max(s1))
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
    s_start: f32,
    s_end: f32,
    t0: &TowerLoc,
    t1: &TowerLoc,
    sag_y: f32,
    deck_y: f32,
) -> f32 {
    if s <= t0.s_m {
        let u = ((s - s_start) / (t0.s_m - s_start).max(1.0)).clamp(0.0, 1.0);
        (deck_y + 1.5) + (t0.top_y - deck_y - 1.5) * (u * u)
    } else if s >= t1.s_m {
        let u = ((s_end - s) / (s_end - t1.s_m).max(1.0)).clamp(0.0, 1.0);
        (deck_y + 1.5) + (t1.top_y - deck_y - 1.5) * (u * u)
    } else {
        let u = ((s - t0.s_m) / (t1.s_m - t0.s_m).max(1.0)).clamp(0.0, 1.0);
        let top = t0.top_y + (t1.top_y - t0.top_y) * u;
        let arch = 4.0 * u * (1.0 - u);
        top - (top - sag_y) * arch
    }
}
