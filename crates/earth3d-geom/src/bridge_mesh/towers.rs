//! Sculpted bridge tower portals, catenary suspension cables, vertical suspenders, and fanned stays.

use earth3d_core::{BridgeMaterial, BridgeSpec, MeshSurfaceKind};
use glam::Vec3;

use super::{BRIDGE_STRUCT_ALPHA, DeckSample};
use crate::mesh::BuildingMesh;

pub(super) struct TowerLoc {
    pub s_m: f32,
    pub sample: DeckSample,
    pub top_y: f32,
}

pub(super) fn append_bridge_towers(
    br: &BridgeSpec,
    samples: &[DeckSample],
    struct_rgb: [u8; 3],
    origin_alt: f32,
    fid: u32,
    mesh: &mut BuildingMesh,
) -> Vec<TowerLoc> {
    let total_len = samples.last().map_or(1.0, |s| s.s_m).max(1.0);
    let top_y = br.tower_height_m - origin_alt;
    let base_y = -4.0 - origin_alt;
    let tower_rgba = [
        struct_rgb[0],
        struct_rgb[1],
        struct_rgb[2],
        BRIDGE_STRUCT_ALPHA,
    ];
    let hw = (br.tower_width_m * 0.42).max(br.deck_width_m * 0.48);
    let is_stone = br.material == BridgeMaterial::GothicStone;
    let mut locs = Vec::new();

    for &frac in &br.tower_fractions {
        let target_s = total_len * frac.clamp(0.1, 0.9);
        let Some(sample) = nearest_sample(samples, target_s) else {
            continue;
        };
        let cx = Vec3::new(sample.pos.x, 0.0, sample.pos.z);
        let pier_w = if is_stone { 9.5 } else { 6.5 };
        let leg_w = if is_stone { 5.4 } else { 3.6 };

        push_prism(
            mesh,
            cx + Vec3::Y * base_y,
            cx + Vec3::Y * (br.approach_elev_m - origin_alt),
            pier_w,
            hw * 2.25,
            tower_rgba,
            fid,
        );
        for leg_offset in [-hw * 0.88, 0.0, hw * 0.88] {
            if !is_stone && leg_offset == 0.0 {
                continue;
            }
            let p = cx + sample.right * leg_offset;
            push_prism(
                mesh,
                p + Vec3::Y * base_y,
                p + Vec3::Y * top_y,
                leg_w,
                leg_w * 0.88,
                tower_rgba,
                fid,
            );
        }
        let deck_y = sample.pos.y;
        let mid_beam_y = deck_y + (top_y - deck_y) * 0.56;
        for beam_y in [deck_y - 2.2, mid_beam_y, top_y - 2.8] {
            let l = cx - sample.right * (hw * 0.92) + Vec3::Y * beam_y;
            let r = cx + sample.right * (hw * 0.92) + Vec3::Y * beam_y;
            push_prism(
                mesh,
                l,
                r,
                leg_w * 0.85,
                if is_stone { 5.2 } else { 3.4 },
                tower_rgba,
                fid,
            );
        }
        locs.push(TowerLoc {
            s_m: sample.s_m,
            sample,
            top_y,
        });
    }
    locs
}

pub(super) fn append_suspension_cables(
    br: &BridgeSpec,
    samples: &[DeckSample],
    towers: &[TowerLoc],
    struct_rgb: [u8; 3],
    origin_alt: f32,
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let (Some(t0), Some(t1)) = (towers.first(), towers.get(1)) else {
        return;
    };
    if samples.len() < 3 {
        return;
    }
    let cable_rgb = if br.material == BridgeMaterial::GothicStone {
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
    let hw = br.deck_width_m * 0.44;
    let sag_y = br.cable_sag_m - origin_alt;
    let total_len = samples.last().map_or(1.0, |s| s.s_m).max(1.0);
    let offsets: &[f32] = if br.material == BridgeMaterial::GothicStone {
        &[-hw, 0.0, hw]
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
            push_prism(mesh, *a, *b, 0.72, 0.72, cable_rgba, fid);
        }
        for (idx, s) in samples.iter().enumerate() {
            if let Some(&cp) = pts.get(idx)
                && cp.y > s.pos.y + 1.5
            {
                let dp = s.pos + s.right * lat_off;
                push_prism(mesh, dp, cp, 0.24, 0.24, cable_rgba, fid);
            }
        }
    }

    if br.material == BridgeMaterial::GothicStone {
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
        let top_base = Vec3::new(tw.sample.pos.x, tw.top_y - 3.0, tw.sample.pos.z);
        for (idx, s) in samples.iter().enumerate() {
            if idx % 2 != 0 {
                continue;
            }
            let dist = (s.s_m - tw.s_m).abs();
            if !(24.0..=180.0).contains(&dist) {
                continue;
            }
            for sgn in [-hw, hw] {
                let anchor_top = top_base + tw.sample.right * sgn;
                let deck_pt = s.pos + s.right * sgn;
                push_prism(mesh, anchor_top, deck_pt, 0.20, 0.20, cable_rgba, fid);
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

fn nearest_sample(samples: &[DeckSample], target_s: f32) -> Option<DeckSample> {
    let mut best = *samples.first()?;
    let mut best_err = (best.s_m - target_s).abs();
    for &s in samples {
        let err = (s.s_m - target_s).abs();
        if err < best_err {
            best = s;
            best_err = err;
        }
    }
    Some(best)
}

pub(super) fn push_prism(
    mesh: &mut BuildingMesh,
    a: Vec3,
    b: Vec3,
    wx: f32,
    wz: f32,
    rgba: [u8; 4],
    fid: u32,
) {
    let axis = b - a;
    if axis.length_squared() < 1e-4 {
        return;
    }
    let dir = axis.normalize();
    let ref_up = if dir.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
    let u_ax = dir.cross(ref_up).normalize() * (wx * 0.5);
    let v_ax = dir.cross(u_ax.normalize()).normalize() * (wz * 0.5);

    let corners_a = [
        a - u_ax - v_ax,
        a + u_ax - v_ax,
        a + u_ax + v_ax,
        a - u_ax + v_ax,
    ];
    let corners_b = [
        b - u_ax - v_ax,
        b + u_ax - v_ax,
        b + u_ax + v_ax,
        b - u_ax + v_ax,
    ];
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

    for i in 0_usize..4 {
        let next = if i == 3 { 0 } else { i.wrapping_add(1) };
        if let (Some(&a0), Some(&a1), Some(&b1), Some(&b0)) = (
            corners_a.get(i),
            corners_a.get(next),
            corners_b.get(next),
            corners_b.get(i),
        ) {
            push_quad(mesh, [a0, a1, b1, b0], uv, rgba, MeshSurfaceKind::Wall, fid);
        }
    }
    push_quad(mesh, corners_b, uv, rgba, MeshSurfaceKind::Wall, fid);
    let rev_a = [corners_a[3], corners_a[2], corners_a[1], corners_a[0]];
    push_quad(mesh, rev_a, uv, rgba, MeshSurfaceKind::Wall, fid);
}

pub(super) fn push_quad(
    mesh: &mut BuildingMesh,
    q: [Vec3; 4],
    uvs: [[f32; 2]; 4],
    rgba: [u8; 4],
    kind: MeshSurfaceKind,
    fid: u32,
) {
    let normal = (q[1] - q[0]).cross(q[2] - q[0]).normalize_or_zero();
    let n_arr = if normal == Vec3::ZERO {
        [0.0, 1.0, 0.0]
    } else {
        [normal.x, normal.y, normal.z]
    };
    let Ok(base) = u32::try_from(mesh.positions.len()) else {
        return;
    };
    for (p, uv) in q.into_iter().zip(uvs) {
        mesh.positions.push([p.x, p.y, p.z]);
        mesh.normals.push(n_arr);
        mesh.colors.push(rgba);
        mesh.uvs.push(uv);
        mesh.feature_ids.push(fid);
    }
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    mesh.surface_kinds.push(kind);
    mesh.surface_kinds.push(kind);
}
