//! Deck slab with asphalt, raised sidewalks, parapets, girder fascia, soffit, and approach fill walls.

use glam::Vec3;

use super::Plan;
use crate::bridge_mesh::deck::{deck_levels, push_slab_segment};
use crate::bridge_mesh::shape::{push_quad, push_rail, shade};
use crate::bridge_mesh::{BRIDGE_DECK_ALPHA, BRIDGE_STRUCT_ALPHA, DeckSample};
use crate::mesh::BuildingMesh;
use earth3d_core::{BridgeSpec, MeshSurfaceKind};

const KERB_M: f32 = 0.18;
const PARAPET_W_M: f32 = 0.35;
const PARAPET_H_M: f32 = 0.95;
/// Slab depth of a roadway hung below the main deck.
const LOWER_SLAB_M: f32 = 1.2;
/// Approach fill is walled solid up to this height under the girder; taller spans get piers.
pub(crate) const EMBANKMENT_MAX_M: f32 = 4.5;
/// A merged slab may deviate this far from its straight chord and bend this little in plan.
const CHORD_TOL_M: f32 = 0.12;
const GROUND_TOL_M: f32 = 0.3;
const RIGHT_COS_MIN: f32 = 0.9997;
const MAX_RUN_M: f32 = 140.0;

/// Roadways hung below the main deck, drawn wherever they stand clear of the terrain.
pub(super) fn append_lower_decks(
    br: &BridgeSpec,
    plan: &Plan,
    trim: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let soffit = shade(trim, 22);
    for level in deck_levels(br).into_iter().skip(1) {
        let up = Vec3::Y * -level.drop_m;
        let half_w = level.half_w.min(plan.width * 0.5);
        for (i, pair) in plan.samples.windows(2).enumerate() {
            let [a, b] = pair else { continue };
            let ground = |k: usize| plan.ground.get(k).copied().unwrap_or(f32::NEG_INFINITY);
            let buried = |s: &DeckSample, g: f32| s.pos.y - level.drop_m - LOWER_SLAB_M < g + 0.3;
            if buried(a, ground(i)) || buried(b, ground(i + 1)) {
                continue;
            }
            let ds = (b.s_m - a.s_m).max(1.0);
            push_slab_segment(
                mesh,
                (a, b),
                up,
                (half_w, LOWER_SLAB_M, ds),
                (trim, soffit),
                fid,
            );
        }
    }
}

pub(super) fn append_deck(plan: &Plan, trim: [u8; 4], fid: u32, mesh: &mut BuildingMesh) {
    let asphalt = [54, 58, 64, BRIDGE_DECK_ALPHA];
    let soffit = shade(trim, 22);
    let n = plan.samples.len();
    let mut i = 0;
    while i + 1 < n {
        let j = run_end(plan, i);
        let (Some(a), Some(b)) = (plan.samples.get(i), plan.samples.get(j)) else {
            break;
        };
        let (ga, gb) = (
            plan.ground.get(i).copied().unwrap_or(0.0),
            plan.ground.get(j).copied().unwrap_or(0.0),
        );
        append_run(plan, (a, ga), (b, gb), (asphalt, soffit, trim), fid, mesh);
        i = j;
    }
}

/// Longest straight stretch from `start` that one slab can cover: intermediate deck and terrain
/// samples lie on the chord and the approach-fill state is the same, so no detail is lost.
fn run_end(plan: &Plan, start: usize) -> usize {
    let n = plan.samples.len();
    let mut end = start + 1;
    let fill = fill_needed(plan, start);
    let Some(a) = plan.samples.get(start) else {
        return end;
    };
    while end + 1 < n && fill_needed(plan, end) == fill {
        let Some(b) = plan.samples.get(end + 1) else {
            break;
        };
        if b.s_m - a.s_m > MAX_RUN_M || !chord_holds(plan, start, end + 1, fill) {
            break;
        }
        end = end.wrapping_add(1);
    }
    end
}

/// `fill` states whether the run carries an approach fill wall, which follows the terrain and so
/// must also stay on the terrain chord.
fn chord_holds(plan: &Plan, i: usize, k: usize, fill: bool) -> bool {
    let (Some(a), Some(b)) = (plan.samples.get(i), plan.samples.get(k)) else {
        return false;
    };
    let (Some(&ga), Some(&gb)) = (plan.ground.get(i), plan.ground.get(k)) else {
        return false;
    };
    let chord = b.pos - a.pos;
    let len2 = chord.length_squared().max(1e-6);
    let inner = plan.samples.get(i + 1..k).unwrap_or(&[]);
    let ground = plan.ground.get(i + 1..k).unwrap_or(&[]);
    b.right.dot(a.right) >= RIGHT_COS_MIN
        && inner.iter().zip(ground).all(|(m, &g)| {
            let t = ((m.pos - a.pos).dot(chord) / len2).clamp(0.0, 1.0);
            (a.pos + chord * t).distance(m.pos) <= CHORD_TOL_M
                && m.right.dot(a.right) >= RIGHT_COS_MIN
                && (!fill || (ga + (gb - ga) * t - g).abs() <= GROUND_TOL_M)
        })
}

/// Whether segment `idx` needs a solid approach fill wall under its fascia.
fn fill_needed(plan: &Plan, idx: usize) -> bool {
    let (Some(a), Some(b)) = (plan.samples.get(idx), plan.samples.get(idx + 1)) else {
        return false;
    };
    let ga = plan.ground.get(idx).copied().unwrap_or(0.0);
    let gb = plan.ground.get(idx + 1).copied().unwrap_or(0.0);
    let (gap_a, gap_b) = (a.pos.y - plan.thick - ga, b.pos.y - plan.thick - gb);
    (gap_a > 0.1 || gap_b > 0.1) && gap_a <= EMBANKMENT_MAX_M && gap_b <= EMBANKMENT_MAX_M
}

fn append_run(
    plan: &Plan,
    (a, ga): (&DeckSample, f32),
    (b, gb): (&DeckSample, f32),
    (asphalt, soffit, trim): ([u8; 4], [u8; 4], [u8; 4]),
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let hw = plan.width * 0.5;
    let ah = hw - plan.walk;
    let ds = (b.s_m - a.s_m).max(1.0);
    let edge = |s: &DeckSample, r: f32, dy: f32| s.pos + s.right * r + Vec3::Y * dy;
    push_quad(
        mesh,
        [
            edge(a, -ah, 0.0),
            edge(a, ah, 0.0),
            edge(b, ah, 0.0),
            edge(b, -ah, 0.0),
        ],
        [[0.0, -ah], [0.0, ah], [ds, ah], [ds, -ah]],
        asphalt,
        MeshSurfaceKind::Other,
        fid,
    );
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    for sgn in [-1.0_f32, 1.0] {
        append_edge(plan, (a, ga), (b, gb), sgn, trim, fid, mesh);
    }
    push_quad(
        mesh,
        [
            edge(a, -hw, -plan.thick),
            edge(a, hw, -plan.thick),
            edge(b, hw, -plan.thick),
            edge(b, -hw, -plan.thick),
        ],
        uv,
        soffit,
        MeshSurfaceKind::Wall,
        fid,
    );
}

fn append_edge(
    plan: &Plan,
    (a, ga): (&DeckSample, f32),
    (b, gb): (&DeckSample, f32),
    sgn: f32,
    trim: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let walk = shade(trim, -22);
    let hw = plan.width * 0.5;
    let ah = hw - plan.walk;
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let edge = |s: &DeckSample, r: f32, dy: f32| s.pos + s.right * r + Vec3::Y * dy;
    let sidewalk = [
        edge(a, sgn * ah, KERB_M),
        edge(a, sgn * hw, KERB_M),
        edge(b, sgn * hw, KERB_M),
        edge(b, sgn * ah, KERB_M),
    ];
    if plan.walk > 0.0 {
        push_quad(mesh, sidewalk, uv, walk, MeshSurfaceKind::Roof, fid);
    }
    let rail = |s: &DeckSample| {
        edge(
            s,
            sgn * (hw - PARAPET_W_M * 0.5),
            KERB_M + PARAPET_H_M * 0.5,
        )
    };
    push_rail(
        mesh,
        (rail(a), rail(b)),
        (PARAPET_W_M, PARAPET_H_M),
        sgn,
        trim,
        fid,
    );
    let fascia = [
        edge(a, sgn * hw, KERB_M + PARAPET_H_M),
        edge(b, sgn * hw, KERB_M + PARAPET_H_M),
        edge(b, sgn * hw, -plan.thick),
        edge(a, sgn * hw, -plan.thick),
    ];
    push_quad(mesh, fascia, uv, trim, MeshSurfaceKind::Wall, fid);
    append_fill_wall(plan, (a, ga), (b, gb), sgn * hw, trim, fid, mesh);
}

fn append_fill_wall(
    plan: &Plan,
    (a, ga): (&DeckSample, f32),
    (b, gb): (&DeckSample, f32),
    r: f32,
    trim: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let gap_a = a.pos.y - plan.thick - ga;
    let gap_b = b.pos.y - plan.thick - gb;
    let exposed = gap_a > 0.1 || gap_b > 0.1;
    if !exposed || gap_a > EMBANKMENT_MAX_M || gap_b > EMBANKMENT_MAX_M {
        return;
    }
    let pt = |s: &DeckSample, y: f32| s.pos + s.right * r + Vec3::Y * y;
    push_quad(
        mesh,
        [
            pt(a, -plan.thick),
            pt(b, -plan.thick),
            pt(b, gb - b.pos.y - 0.6),
            pt(a, ga - a.pos.y - 0.6),
        ],
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        [trim[0], trim[1], trim[2], BRIDGE_STRUCT_ALPHA],
        MeshSurfaceKind::Wall,
        fid,
    );
}
