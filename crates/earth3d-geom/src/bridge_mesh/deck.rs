//! Roadway slabs of tower-and-cable and truss bridges: the main deck and, on stacked bridges, a
//! lower roadway hung inside the same structure.

use earth3d_core::{BridgeSpec, MeshSurfaceKind};
use glam::Vec3;

use super::shape::push_quad;
use super::{BRIDGE_DECK_ALPHA, BRIDGE_STRUCT_ALPHA, DeckSample};
use crate::mesh::BuildingMesh;

/// One slab: offset below the main deck surface and half width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DeckLevel {
    pub drop_m: f32,
    pub half_w: f32,
}

/// Roadway levels of `br`, main deck first.
pub(super) fn deck_levels(br: &BridgeSpec) -> Vec<DeckLevel> {
    let main = DeckLevel {
        drop_m: 0.0,
        half_w: br.deck_width_m * 0.5,
    };
    let mut levels = vec![main];
    levels.extend(br.lower_decks.iter().map(|lower| DeckLevel {
        drop_m: lower.drop_m,
        half_w: lower.width_m.min(br.deck_width_m) * 0.5,
    }));
    // A spec that only counts its levels hangs the second one inside the stiffening girder.
    if br.lower_decks.is_empty() && br.deck_levels >= 2 {
        levels.push(DeckLevel {
            drop_m: br.deck_thickness_m * 0.62,
            ..main
        });
    }
    levels
}

/// Lowest deck surface below the main deck, so stiffening trusses can enclose every level.
pub(super) fn deepest_drop_m(br: &BridgeSpec) -> f32 {
    deck_levels(br).iter().map(|l| l.drop_m).fold(0.0, f32::max)
}

/// Every level runs the whole structure: a lower roadway entering the ground under the approaches
/// is hidden by the terrain there, as its cutting hides the real one.
pub(super) fn append_roadway_decks(
    br: &BridgeSpec,
    samples: &[DeckSample],
    trim_rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let thick = if br.deck_levels >= 2 { 1.4 } else { 1.8 };
    let bot_rgba = [
        trim_rgba[0].saturating_sub(32),
        trim_rgba[1].saturating_sub(32),
        trim_rgba[2].saturating_sub(32),
        BRIDGE_STRUCT_ALPHA,
    ];
    for level in deck_levels(br) {
        for pair in samples.windows(2) {
            let [a, b] = pair else { continue };
            let up = Vec3::Y * -level.drop_m;
            let ds = (b.s_m - a.s_m).max(1.0);
            push_slab_segment(
                mesh,
                (a, b),
                up,
                (level.half_w, thick, ds),
                (trim_rgba, bot_rgba),
                fid,
            );
        }
    }
}

pub(super) fn push_slab_segment(
    mesh: &mut BuildingMesh,
    (a, b): (&DeckSample, &DeckSample),
    up: Vec3,
    (hw, thick, ds): (f32, f32, f32),
    (trim_rgba, bot_rgba): ([u8; 4], [u8; 4]),
    fid: u32,
) {
    let deck_rgba = [54, 58, 64, BRIDGE_DECK_ALPHA];
    let down = Vec3::new(0.0, -thick, 0.0);
    let a_l = a.pos + up - a.right * hw;
    let a_r = a.pos + up + a.right * hw;
    let b_l = b.pos + up - b.right * hw;
    let b_r = b.pos + up + b.right * hw;
    push_quad(
        mesh,
        [a_l, a_r, b_r, b_l],
        [[0.0, -hw], [0.0, hw], [ds, hw], [ds, -hw]],
        deck_rgba,
        MeshSurfaceKind::Other,
        fid,
    );
    push_quad(
        mesh,
        [a_r + down, a_l + down, b_l + down, b_r + down],
        [[0.0, 0.0], [1.0, 0.0], [1.0, ds], [0.0, ds]],
        bot_rgba,
        MeshSurfaceKind::Wall,
        fid,
    );
    for (pa, pb) in [(a_l, b_l), (a_r, b_r)] {
        push_quad(
            mesh,
            [pa, pb, pb + down, pa + down],
            [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            trim_rgba,
            MeshSurfaceKind::Wall,
            fid,
        );
    }
}
