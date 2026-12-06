//! Bridge-aligned architectural towers across Gothic, Beaux-Arts, Lattice, and Cantilever styles.

mod anchorage;
mod gothic;
mod lattice;

use earth3d_core::{BridgeSpec, BridgeStyle, geodetic_to_enu};
use glam::Vec3;

use super::shape::Frame;
pub(crate) use super::shape::push_oriented_box;
use super::{BRIDGE_STRUCT_ALPHA, DeckSample, to_yup};
use crate::mesh::BuildingMesh;

pub(super) use anchorage::append_anchorages;

pub(super) struct TowerLoc {
    pub s_m: f32,
    pub sample: DeckSample,
    pub top_y: f32,
}

/// Inputs shared by every tower style.
pub(super) struct TowerCtx<'a> {
    pub br: &'a BridgeSpec,
    pub s: DeckSample,
    pub base_y: f32,
    pub top_y: f32,
    pub hw: f32,
    pub rgba: [u8; 4],
    pub fid: u32,
}

impl TowerCtx<'_> {
    pub(super) fn frame(&self) -> Frame {
        Frame {
            origin: self.s.pos,
            right: self.s.right,
            fwd: Vec3::Y.cross(self.s.right).normalize_or_zero(),
        }
    }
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
        let cx = TowerCtx {
            br,
            s: sample,
            base_y,
            top_y,
            hw,
            rgba,
            fid,
        };
        match br.style {
            BridgeStyle::MasonrySuspension => gothic::append(&cx, mesh),
            BridgeStyle::SteelSuspension | BridgeStyle::CableStayed => {
                lattice::append(&cx, mesh);
            }
            BridgeStyle::Truss => append_cantilever_pylon(&cx, mesh),
            BridgeStyle::Arch | BridgeStyle::Beam => {}
        }
        locs.push(TowerLoc {
            s_m: sample.s_m,
            sample,
            top_y,
        });
    }
    locs
}

fn append_cantilever_pylon(cx: &TowerCtx, mesh: &mut BuildingMesh) {
    let fr = cx.frame();
    let pier_rgb = [112, 108, 102, BRIDGE_STRUCT_ALPHA];
    let py_hi = cx.s.pos.y - 2.0;
    let hw = cx.hw;
    push_oriented_box(
        mesh,
        fr.at(0.0, 0.5 * (cx.base_y + py_hi), 0.0),
        fr.right,
        Vec3::Y,
        fr.fwd,
        hw * 2.1,
        (py_hi - cx.base_y).abs(),
        9.2,
        pier_rgb,
        cx.fid,
    );
    for side in [-hw * 0.92, hw * 0.92] {
        push_oriented_box(
            mesh,
            fr.at(side, 0.5 * (py_hi + cx.top_y), 0.0),
            fr.right,
            Vec3::Y,
            fr.fwd,
            2.9,
            (cx.top_y - py_hi).abs(),
            3.6,
            cx.rgba,
            cx.fid,
        );
        push_oriented_box(
            mesh,
            fr.at(side, cx.top_y + 2.4, 0.0),
            fr.right,
            Vec3::Y,
            fr.fwd,
            1.7,
            4.8,
            1.7,
            cx.rgba,
            cx.fid,
        );
    }
    push_oriented_box(
        mesh,
        fr.at(0.0, cx.top_y - 3.0, 0.0),
        fr.right,
        Vec3::Y,
        fr.fwd,
        hw * 1.9,
        2.6,
        3.0,
        cx.rgba,
        cx.fid,
    );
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
