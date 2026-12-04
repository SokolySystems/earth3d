//! Architectural bridge towers and anchorages across Gothic, Beaux-Arts, Lattice, and Cantilever styles.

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
    let base_y = -4.0 - origin_alt;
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
                append_gothic_tower(br, &sample, base_y, top_y, hw, rgba, fid, mesh)
            }
            BridgeStyle::BeauxArtsSuspension => {
                append_beaux_arts_tower(&sample, base_y, top_y, hw, rgba, fid, mesh)
            }
            BridgeStyle::LatticeSuspension | BridgeStyle::CableStayed => {
                append_lattice_tower(&sample, base_y, top_y, hw, rgba, fid, mesh);
            }
            BridgeStyle::CantileverTruss => {
                append_cantilever_pylon(&sample, base_y, top_y, hw, rgba, fid, mesh)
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
    sample: &DeckSample,
    base_y: f32,
    top_y: f32,
    hw: f32,
    rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let cx = Vec3::new(sample.pos.x, 0.0, sample.pos.z);
    let deck_y = sample.pos.y;
    let plinth_h = deck_y.min(br.approach_elev_m.max(9.0));
    push_prism(
        mesh,
        cx + Vec3::Y * base_y,
        cx + Vec3::Y * (plinth_h + 1.5),
        11.2,
        hw * 2.15,
        rgba,
        fid,
    );

    for leg_off in [-hw * 0.88, 0.0, hw * 0.88] {
        let p = cx + sample.right * leg_off;
        let w = if leg_off == 0.0 { 4.8 } else { 5.4 };
        push_prism(
            mesh,
            p + Vec3::Y * (plinth_h - 1.0),
            p + Vec3::Y * (top_y - 2.0),
            w,
            12.5,
            rgba,
            fid,
        );
    }
    let spring_y = deck_y + (top_y - deck_y) * 0.34;
    let apex_y = top_y - 9.5;
    for bay in [(-hw * 0.84, -2.2_f32), (2.2_f32, hw * 0.84)] {
        let mid_off = 0.5 * (bay.0 + bay.1);
        let span = 0.5 * (bay.1 - bay.0);
        for side in [-1.0_f32, 1.0_f32] {
            let p_l = cx + sample.right * bay.0 + Vec3::Y * spring_y;
            let p_c = cx
                + sample.right * (mid_off - side * span * 0.38)
                + Vec3::Y * (spring_y + (apex_y - spring_y) * 0.72);
            let p_apex = cx + sample.right * mid_off + Vec3::Y * apex_y;
            let p_c2 = cx
                + sample.right * (mid_off + side * span * 0.38)
                + Vec3::Y * (spring_y + (apex_y - spring_y) * 0.72);
            let p_r = cx + sample.right * bay.1 + Vec3::Y * spring_y;
            push_prism(mesh, p_l, p_c, 3.2, 10.5, rgba, fid);
            push_prism(mesh, p_c, p_apex, 3.2, 10.5, rgba, fid);
            push_prism(mesh, p_apex, p_c2, 3.2, 10.5, rgba, fid);
            push_prism(mesh, p_c2, p_r, 3.2, 10.5, rgba, fid);
        }
    }
    let att_bot = apex_y - 1.5;
    push_prism(
        mesh,
        cx - sample.right * hw + Vec3::Y * att_bot,
        cx + sample.right * hw + Vec3::Y * att_bot,
        5.5,
        11.2,
        rgba,
        fid,
    );
    push_prism(
        mesh,
        cx - sample.right * (hw * 1.04) + Vec3::Y * top_y,
        cx + sample.right * (hw * 1.04) + Vec3::Y * top_y,
        6.2,
        13.4,
        rgba,
        fid,
    );
}

fn append_beaux_arts_tower(
    sample: &DeckSample,
    base_y: f32,
    top_y: f32,
    hw: f32,
    rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let cx = Vec3::new(sample.pos.x, 0.0, sample.pos.z);
    let deck_y = sample.pos.y;
    push_prism(
        mesh,
        cx + Vec3::Y * base_y,
        cx + Vec3::Y * 7.5,
        8.5,
        hw * 2.1,
        [132, 128, 122, BRIDGE_STRUCT_ALPHA],
        fid,
    );
    for leg in [-hw * 0.90, -hw * 0.34, hw * 0.34, hw * 0.90] {
        let p = cx + sample.right * leg;
        push_prism(
            mesh,
            p + Vec3::Y * 6.5,
            p + Vec3::Y * (top_y - 4.0),
            3.4,
            4.2,
            rgba,
            fid,
        );
        push_prism(
            mesh,
            p + Vec3::Y * (top_y - 4.0),
            p + Vec3::Y * (top_y + 2.5),
            2.2,
            2.2,
            rgba,
            fid,
        );
    }
    for frac in [0.0, 0.38, 0.70, 0.93] {
        let y = deck_y + (top_y - deck_y) * frac;
        push_prism(
            mesh,
            cx - sample.right * (hw * 0.94) + Vec3::Y * y,
            cx + sample.right * (hw * 0.94) + Vec3::Y * y,
            3.0,
            3.6,
            rgba,
            fid,
        );
    }
}

fn append_lattice_tower(
    sample: &DeckSample,
    base_y: f32,
    top_y: f32,
    hw: f32,
    rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let cx = Vec3::new(sample.pos.x, 0.0, sample.pos.z);
    let fwd = Vec3::Y.cross(sample.right).normalize_or_zero();
    push_prism(
        mesh,
        cx + Vec3::Y * base_y,
        cx + Vec3::Y * 5.5,
        9.0,
        hw * 2.1,
        [126, 124, 120, BRIDGE_STRUCT_ALPHA],
        fid,
    );
    for side in [-1.0_f32, 1.0_f32] {
        let sx = sample.right * (side * hw * 0.88);
        for fb in [-3.2_f32, 3.2_f32] {
            let p = cx + sx + fwd * fb;
            push_prism(
                mesh,
                p + Vec3::Y * 4.5,
                p + Vec3::Y * top_y,
                2.2,
                2.2,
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
        push_prism(
            mesh,
            cx - sample.right * (hw * 0.88) + Vec3::Y * yb,
            cx + sample.right * (hw * 0.88) + Vec3::Y * yb,
            1.9,
            5.2,
            rgba,
            fid,
        );
        if (yb - sample.pos.y).abs() > 14.0 || ya > sample.pos.y + 8.0 {
            let l_bot = cx - sample.right * (hw * 0.86) + Vec3::Y * ya;
            let r_bot = cx + sample.right * (hw * 0.86) + Vec3::Y * ya;
            let l_top = cx - sample.right * (hw * 0.86) + Vec3::Y * yb;
            let r_top = cx + sample.right * (hw * 0.86) + Vec3::Y * yb;
            push_prism(mesh, l_bot, r_top, 1.3, 1.3, rgba, fid);
            push_prism(mesh, r_bot, l_top, 1.3, 1.3, rgba, fid);
        }
    }
}

fn append_cantilever_pylon(
    sample: &DeckSample,
    base_y: f32,
    top_y: f32,
    hw: f32,
    rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let cx = Vec3::new(sample.pos.x, 0.0, sample.pos.z);
    let pier_rgb = [132, 128, 122, BRIDGE_STRUCT_ALPHA];
    push_prism(
        mesh,
        cx + Vec3::Y * base_y,
        cx + Vec3::Y * (sample.pos.y - 2.0),
        8.5,
        hw * 2.0,
        pier_rgb,
        fid,
    );
    for side in [-hw * 0.92, hw * 0.92] {
        let p = cx + sample.right * side;
        push_prism(
            mesh,
            p + Vec3::Y * (sample.pos.y - 2.0),
            p + Vec3::Y * top_y,
            2.8,
            3.4,
            rgba,
            fid,
        );
        push_prism(
            mesh,
            p + Vec3::Y * top_y,
            p + Vec3::Y * (top_y + 4.5),
            1.6,
            1.6,
            rgba,
            fid,
        );
    }
    push_prism(
        mesh,
        cx - sample.right * (hw * 0.92) + Vec3::Y * (top_y - 3.0),
        cx + sample.right * (hw * 0.92) + Vec3::Y * (top_y - 3.0),
        2.4,
        2.8,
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
    let stone = [142, 134, 122, BRIDGE_STRUCT_ALPHA];
    let origin_alt = origin.2 as f32;
    let hw = (br.deck_width_m * 0.65).max(16.0);
    for &ac in &br.anchorage_coords {
        let Some(s) = nearest_to_pos(
            samples,
            to_yup(geodetic_to_enu(ac.lon, ac.lat, origin.2, origin)),
        ) else {
            continue;
        };
        let cx = Vec3::new(s.pos.x, 0.0, s.pos.z);
        push_prism(
            mesh,
            cx + Vec3::Y * (-4.0 - origin_alt),
            cx + Vec3::Y * (s.pos.y + 4.5),
            24.0,
            hw * 2.0,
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

fn nearest_to_pos(samples: &[DeckSample], p: Vec3) -> Option<DeckSample> {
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
