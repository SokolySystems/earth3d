//! Shore anchorages: stepped masonry blocks with pilasters, blind arched niches, and a cornice.

use earth3d_core::{BridgeSpec, geodetic_to_enu};
use glam::Vec3;

use super::nearest_to_pos;
use crate::bridge_mesh::shape::{ArchBay, ArchKind, Frame, push_oriented_box, shade};
use crate::bridge_mesh::{BRIDGE_STRUCT_ALPHA, DeckSample, to_yup};
use crate::mesh::BuildingMesh;

const BLOCK_DEPTH_M: f32 = 30.0;
const NICHE_PROTRUSION_M: f32 = 0.14;
const PILASTER_PROTRUSION_M: f32 = 0.9;

pub(in crate::bridge_mesh) fn append_anchorages(
    br: &BridgeSpec,
    samples: &[DeckSample],
    origin: (f64, f64, f64),
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let origin_alt = origin.2 as f32;
    for &ac in &br.anchorage_coords {
        let Some(s) = nearest_to_pos(
            samples,
            to_yup(geodetic_to_enu(ac.lon, ac.lat, origin.2, origin)),
        ) else {
            continue;
        };
        append_one(br, &s, -4.0 - origin_alt, fid, mesh);
    }
}

fn append_one(br: &BridgeSpec, s: &DeckSample, base_y: f32, fid: u32, mesh: &mut BuildingMesh) {
    let stone = shade(
        {
            let c = br.structure_rgb();
            [c[0], c[1], c[2], BRIDGE_STRUCT_ALPHA]
        },
        4,
    );
    let fr = Frame {
        origin: s.pos,
        right: s.right,
        fwd: Vec3::Y.cross(s.right).normalize_or_zero(),
    };
    let half_w = (br.deck_width_m * 0.62).max(16.0) * 1.025;
    let top = s.pos.y + 4.8;
    let plinth_top = base_y + (top - base_y) * 0.24;
    let mut slab = |c_y: f32, h: f32, w: f32, d: f32, col: [u8; 4]| {
        push_oriented_box(
            mesh,
            fr.at(0.0, c_y, 0.0),
            fr.right,
            Vec3::Y,
            fr.fwd,
            w,
            h,
            d,
            col,
            fid,
        );
    };
    slab(
        0.5 * (base_y + top),
        (top - base_y).abs(),
        half_w * 2.0,
        BLOCK_DEPTH_M,
        stone,
    );
    slab(
        0.5 * (base_y + plinth_top),
        plinth_top - base_y,
        half_w * 2.0 + 1.8,
        BLOCK_DEPTH_M + 1.8,
        shade(stone, 12),
    );
    slab(
        top + 0.8,
        1.6,
        half_w * 2.0 + 2.4,
        BLOCK_DEPTH_M + 2.4,
        shade(stone, -16),
    );
    slab(
        top + 2.0,
        1.0,
        half_w * 2.0 + 0.8,
        BLOCK_DEPTH_M + 0.8,
        shade(stone, 6),
    );

    append_facade(&fr, half_w, plinth_top, top, stone, fid, mesh);
}

fn append_facade(
    fr: &Frame,
    half_w: f32,
    plinth_top: f32,
    top: f32,
    stone: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let half_d = BLOCK_DEPTH_M * 0.5;
    let pilasters = ((half_w / 3.6).round() as usize).clamp(3, 8);
    let pitch = half_w * 2.0 / (pilasters as f32);
    let niche_half = (pitch * 0.5 - 1.5).max(1.2);
    let floor_y = plinth_top + 1.2;
    let height = top - floor_y;
    for face in [-1.0_f32, 1.0] {
        let f_face = face * half_d;
        for i in 0..=pilasters {
            let r = -half_w + pitch * (i as f32);
            push_oriented_box(
                mesh,
                fr.at(
                    r,
                    0.5 * (plinth_top + top),
                    f_face + face * PILASTER_PROTRUSION_M * 0.5,
                ),
                fr.right,
                Vec3::Y,
                fr.fwd,
                1.5,
                top - plinth_top,
                PILASTER_PROTRUSION_M,
                shade(stone, -8),
                fid,
            );
        }
        for i in 0..pilasters {
            let centre = -half_w + pitch * (i as f32 + 0.5);
            let (a, b) = if face < 0.0 {
                (f_face - NICHE_PROTRUSION_M, f_face)
            } else {
                (f_face, f_face + NICHE_PROTRUSION_M)
            };
            ArchBay {
                cell: (centre - niche_half, centre + niche_half),
                centre,
                half_w: niche_half,
                jamb_floor: (floor_y, floor_y),
                spring_y: floor_y + height * 0.5,
                apex_y: floor_y + height * 0.5 + niche_half * 1.5,
                top_y: floor_y,
                kind: ArchKind::Round,
                depth: (a, b),
            }
            .push_opening(mesh, fr, floor_y, shade(stone, 52), fid);
        }
    }
}
