//! Bridge-aligned architectural towers and anchorages across Gothic, Beaux-Arts, Lattice, and Cantilever styles.

use earth3d_core::{BridgeSpec, BridgeStyle, MeshSurfaceKind, geodetic_to_enu};
use glam::Vec3;

use super::{BRIDGE_STRUCT_ALPHA, DeckSample, to_yup};
use crate::mesh::BuildingMesh;

pub(super) struct TowerLoc {
    pub s_m: f32,
    pub sample: DeckSample,
    pub top_y: f32,
}

pub(super) fn append_bridge_towers(
    br: &BridgeSpec,
    samples: &[DeckSample],
    origin: (f64, f64, f64),
    rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) -> Vec<TowerLoc> {
    let total_len = samples.last().map_or(1.0, |s| s.s_m).max(1.0);
    let origin_alt = origin.2 as f32;
    let top_y = br.tower_height_m - origin_alt;
    let base_y = -4.5 - origin_alt;
    let hw = (br.tower_width_m * 0.44).max(br.deck_width_m * 0.48);
    let anchors: Vec<DeckSample> = if !br.tower_coords.is_empty() {
        br.tower_coords
            .iter()
            .filter_map(|p| {
                nearest_to_pos(
                    samples,
                    to_yup(geodetic_to_enu(p.lon, p.lat, origin.2, origin)),
                )
            })
            .collect()
    } else {
        br.tower_fractions
            .iter()
            .filter_map(|&f| nearest_sample(samples, total_len * f.clamp(0.08, 0.92)))
            .collect()
    };

    let mut locs = Vec::with_capacity(anchors.len());
    for sample in anchors {
        match br.style {
            BridgeStyle::GothicSuspension => {
                append_gothic_tower(br, &sample, base_y, top_y, hw, rgba, fid, mesh);
            }
            BridgeStyle::BeauxArtsSuspension => {
                append_beaux_arts_tower(&sample, base_y, top_y, hw, rgba, fid, mesh);
            }
            BridgeStyle::LatticeSuspension | BridgeStyle::CableStayed => {
                append_lattice_tower(&sample, base_y, top_y, hw, rgba, fid, mesh);
            }
            BridgeStyle::CantileverTruss => {
                append_cantilever_pylon(&sample, base_y, top_y, hw, rgba, fid, mesh);
            }
            BridgeStyle::SteelArch | BridgeStyle::Viaduct => {}
        }
        locs.push(TowerLoc {
            s_m: sample.s_m,
            sample,
            top_y,
        });
    }
    locs
}

#[allow(clippy::too_many_arguments)]
fn append_gothic_tower(
    br: &BridgeSpec,
    s: &DeckSample,
    base_y: f32,
    top_y: f32,
    hw: f32,
    rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let fwd = Vec3::Y.cross(s.right).normalize_or_zero();
    let deck_y = s.pos.y;
    let plinth_h = deck_y.min(br.approach_elev_m.max(9.0));
    let base_box =
        |m: &mut BuildingMesh, off_r: f32, y0: f32, y1: f32, sr: f32, sf: f32, col: [u8; 4]| {
            let c = Vec3::new(s.pos.x, 0.5 * (y0 + y1), s.pos.z) + s.right * off_r;
            push_oriented_box(
                m,
                c,
                s.right,
                Vec3::Y,
                fwd,
                sr,
                (y1 - y0).abs(),
                sf,
                col,
                fid,
            );
        };
    base_box(mesh, 0.0, base_y, plinth_h + 1.5, hw * 2.28, 16.5, rgba);
    for leg in [-hw * 0.88, 0.0, hw * 0.88] {
        let w = if leg == 0.0 { 4.8 } else { 5.4 };
        base_box(mesh, leg, plinth_h - 1.0, top_y - 2.5, w, 14.2, rgba);
        base_box(mesh, leg, plinth_h, top_y - 4.5, w * 0.65, 16.0, rgba);
    }
    let spring_y = deck_y + (top_y - deck_y) * 0.34;
    let apex_y = top_y - 9.0;
    for bay in [(-hw * 0.84, -2.2_f32), (2.2_f32, hw * 0.84)] {
        let mid_r = 0.5 * (bay.0 + bay.1);
        let span_r = 0.5 * (bay.1 - bay.0);
        let p_l = Vec3::new(s.pos.x, spring_y, s.pos.z) + s.right * bay.0;
        let p_c1 = Vec3::new(s.pos.x, spring_y + (apex_y - spring_y) * 0.72, s.pos.z)
            + s.right * (mid_r - span_r * 0.38);
        let p_ap = Vec3::new(s.pos.x, apex_y, s.pos.z) + s.right * mid_r;
        let p_c2 = Vec3::new(s.pos.x, spring_y + (apex_y - spring_y) * 0.72, s.pos.z)
            + s.right * (mid_r + span_r * 0.38);
        let p_r = Vec3::new(s.pos.x, spring_y, s.pos.z) + s.right * bay.1;
        for (a, b) in [(p_l, p_c1), (p_c1, p_ap), (p_ap, p_c2), (p_c2, p_r)] {
            push_prism(mesh, a, b, 11.2, 3.4, rgba, fid);
        }
    }
    base_box(mesh, 0.0, apex_y - 1.5, top_y - 3.2, hw * 2.02, 13.8, rgba);
    base_box(mesh, 0.0, top_y - 3.2, top_y, hw * 2.16, 15.6, rgba);
}

fn append_beaux_arts_tower(
    s: &DeckSample,
    base_y: f32,
    top_y: f32,
    hw: f32,
    rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let fwd = Vec3::Y.cross(s.right).normalize_or_zero();
    let cx = Vec3::new(s.pos.x, 0.0, s.pos.z);
    let stone = [132, 128, 122, BRIDGE_STRUCT_ALPHA];
    let mut box_at = |off_r: f32, y0: f32, y1: f32, sr: f32, sf: f32, col: [u8; 4]| {
        let c = cx + Vec3::Y * (0.5 * (y0 + y1)) + s.right * off_r;
        push_oriented_box(
            mesh,
            c,
            s.right,
            Vec3::Y,
            fwd,
            sr,
            (y1 - y0).abs(),
            sf,
            col,
            fid,
        );
    };
    box_at(0.0, base_y, 7.5, hw * 2.35, 13.5, stone);
    for leg in [-hw * 0.90, -hw * 0.34, hw * 0.34, hw * 0.90] {
        box_at(leg, 6.5, top_y - 6.0, 3.2, 4.6, rgba);
        box_at(leg, top_y - 6.0, top_y + 2.8, 2.2, 2.6, rgba);
    }
    for frac in [0.0, 0.36, 0.68, 0.89] {
        let y = s.pos.y + (top_y - 6.0 - s.pos.y) * frac;
        box_at(0.0, y - 1.4, y + 1.4, hw * 1.94, 4.0, rgba);
    }
    box_at(0.0, top_y - 6.0, top_y - 2.6, hw * 2.08, 5.8, rgba);
    for bay in [(-hw * 0.90, -hw * 0.34), (hw * 0.34, hw * 0.90)] {
        let y_lo = s.pos.y + 3.0;
        let y_hi = top_y - 11.0;
        let la = cx + s.right * bay.0 + Vec3::Y * y_lo;
        let ra = cx + s.right * bay.1 + Vec3::Y * y_lo;
        let lb = cx + s.right * bay.0 + Vec3::Y * y_hi;
        let rb = cx + s.right * bay.1 + Vec3::Y * y_hi;
        push_prism(mesh, la, rb, 1.4, 1.4, rgba, fid);
        push_prism(mesh, ra, lb, 1.4, 1.4, rgba, fid);
    }
}

fn append_lattice_tower(
    s: &DeckSample,
    base_y: f32,
    top_y: f32,
    hw: f32,
    rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let fwd = Vec3::Y.cross(s.right).normalize_or_zero();
    let cx = Vec3::new(s.pos.x, 0.0, s.pos.z);
    let stone = [126, 124, 120, BRIDGE_STRUCT_ALPHA];
    push_oriented_box(
        mesh,
        cx + Vec3::Y * (0.5 * (base_y + 5.8)),
        s.right,
        Vec3::Y,
        fwd,
        hw * 2.20,
        (5.8 - base_y).abs(),
        11.0,
        stone,
        fid,
    );
    for side in [-1.0_f32, 1.0_f32] {
        let sx = s.right * (side * hw * 0.88);
        for fb in [-3.4_f32, 3.4_f32] {
            let p = cx + sx + fwd * fb + Vec3::Y * (0.5 * (4.5 + top_y));
            push_oriented_box(
                mesh,
                p,
                s.right,
                Vec3::Y,
                fwd,
                2.3,
                top_y - 4.5,
                2.3,
                rgba,
                fid,
            );
        }
    }
    let tiers = 5_usize;
    let y0 = 10.0_f32;
    let dy = (top_y - y0) / (tiers as f32);
    for t in 0..tiers {
        let ya = y0 + dy * (t as f32);
        let yb = ya + dy;
        push_oriented_box(
            mesh,
            cx + Vec3::Y * yb,
            s.right,
            Vec3::Y,
            fwd,
            hw * 1.80,
            2.1,
            6.2,
            rgba,
            fid,
        );
        if (yb - s.pos.y).abs() > 14.0 || ya > s.pos.y + 8.0 {
            let l_bot = cx - s.right * (hw * 0.86) + Vec3::Y * ya;
            let r_bot = cx + s.right * (hw * 0.86) + Vec3::Y * ya;
            let l_top = cx - s.right * (hw * 0.86) + Vec3::Y * yb;
            let r_top = cx + s.right * (hw * 0.86) + Vec3::Y * yb;
            push_prism(mesh, l_bot, r_top, 1.3, 1.3, rgba, fid);
            push_prism(mesh, r_bot, l_top, 1.3, 1.3, rgba, fid);
        }
    }
}

fn append_cantilever_pylon(
    s: &DeckSample,
    base_y: f32,
    top_y: f32,
    hw: f32,
    rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let fwd = Vec3::Y.cross(s.right).normalize_or_zero();
    let cx = Vec3::new(s.pos.x, 0.0, s.pos.z);
    let pier_rgb = [132, 128, 122, BRIDGE_STRUCT_ALPHA];
    let py_hi = s.pos.y - 2.0;
    push_oriented_box(
        mesh,
        cx + Vec3::Y * (0.5 * (base_y + py_hi)),
        s.right,
        Vec3::Y,
        fwd,
        hw * 2.1,
        (py_hi - base_y).abs(),
        9.2,
        pier_rgb,
        fid,
    );
    for side in [-hw * 0.92, hw * 0.92] {
        let p = cx + s.right * side;
        push_oriented_box(
            mesh,
            p + Vec3::Y * (0.5 * (py_hi + top_y)),
            s.right,
            Vec3::Y,
            fwd,
            2.9,
            (top_y - py_hi).abs(),
            3.6,
            rgba,
            fid,
        );
        push_oriented_box(
            mesh,
            p + Vec3::Y * (top_y + 2.4),
            s.right,
            Vec3::Y,
            fwd,
            1.7,
            4.8,
            1.7,
            rgba,
            fid,
        );
    }
    push_oriented_box(
        mesh,
        cx + Vec3::Y * (top_y - 3.0),
        s.right,
        Vec3::Y,
        fwd,
        hw * 1.9,
        2.6,
        3.0,
        rgba,
        fid,
    );
}

pub(super) fn append_anchorages(
    br: &BridgeSpec,
    samples: &[DeckSample],
    origin: (f64, f64, f64),
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let stone = [146, 138, 126, BRIDGE_STRUCT_ALPHA];
    let origin_alt = origin.2 as f32;
    let base_y = -4.0 - origin_alt;
    let hw = (br.deck_width_m * 0.62).max(16.0);
    for &ac in &br.anchorage_coords {
        let Some(s) = nearest_to_pos(
            samples,
            to_yup(geodetic_to_enu(ac.lon, ac.lat, origin.2, origin)),
        ) else {
            continue;
        };
        let fwd = Vec3::Y.cross(s.right).normalize_or_zero();
        let top = s.pos.y + 4.8;
        let cy = 0.5 * (base_y + top);
        let center = Vec3::new(s.pos.x, cy, s.pos.z);
        push_oriented_box(
            mesh,
            center,
            s.right,
            Vec3::Y,
            fwd,
            hw * 2.05,
            (top - base_y).abs(),
            30.0,
            stone,
            fid,
        );
        push_oriented_box(
            mesh,
            Vec3::new(s.pos.x, top + 0.9, s.pos.z),
            s.right,
            Vec3::Y,
            fwd,
            hw * 2.15,
            1.8,
            32.0,
            stone,
            fid,
        );
    }
}

pub(super) fn nearest_sample(samples: &[DeckSample], target_s: f32) -> Option<DeckSample> {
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

pub(super) fn nearest_to_pos(samples: &[DeckSample], p: Vec3) -> Option<DeckSample> {
    let mut best = *samples.first()?;
    let dist_xz = |q: Vec3| (q.x - p.x).hypot(q.z - p.z);
    let mut best_d = dist_xz(best.pos);
    for &s in samples {
        let d = dist_xz(s.pos);
        if d < best_d {
            best = s;
            best_d = d;
        }
    }
    Some(best)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn push_oriented_box(
    mesh: &mut BuildingMesh,
    center: Vec3,
    right: Vec3,
    up: Vec3,
    fwd: Vec3,
    size_r: f32,
    size_u: f32,
    size_f: f32,
    rgba: [u8; 4],
    fid: u32,
) {
    let hr = right.normalize_or_zero() * (size_r * 0.5);
    let hu = up.normalize_or_zero() * (size_u * 0.5);
    let hf = fwd.normalize_or_zero() * (size_f * 0.5);
    let bot = [
        center - hr - hf - hu,
        center + hr - hf - hu,
        center + hr + hf - hu,
        center - hr + hf - hu,
    ];
    let top = [
        center - hr - hf + hu,
        center + hr - hf + hu,
        center + hr + hf + hu,
        center - hr + hf + hu,
    ];
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    for i in 0_usize..4 {
        let next = if i == 3 { 0 } else { i.wrapping_add(1) };
        if let (Some(&a0), Some(&a1), Some(&b1), Some(&b0)) =
            (bot.get(i), bot.get(next), top.get(next), top.get(i))
        {
            push_quad(mesh, [a0, a1, b1, b0], uv, rgba, MeshSurfaceKind::Wall, fid);
        }
    }
    push_quad(mesh, top, uv, rgba, MeshSurfaceKind::Roof, fid);
    push_quad(
        mesh,
        [bot[3], bot[2], bot[1], bot[0]],
        uv,
        rgba,
        MeshSurfaceKind::Wall,
        fid,
    );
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
    let len = axis.length();
    if len < 0.05 {
        return;
    }
    let dir = axis / len;
    let ref_up = if dir.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
    let r_ax = dir.cross(ref_up).normalize_or_zero();
    let f_ax = r_ax.cross(dir).normalize_or_zero();
    push_oriented_box(mesh, (a + b) * 0.5, r_ax, dir, f_ax, wx, len, wz, rgba, fid);
}

pub(crate) fn push_quad(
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
