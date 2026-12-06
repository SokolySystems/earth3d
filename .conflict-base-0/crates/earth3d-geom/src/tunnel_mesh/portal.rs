//! Portal headwall with arched bores, wing walls, the paved floor of the approach cutting, and a
//! short backing behind the face.

use earth3d_core::TunnelPortalSpec;
use glam::Vec3;

use super::{TUNNEL_BORE_ALPHA, TUNNEL_STRUCT_ALPHA};
use crate::bridge_mesh::BRIDGE_DECK_ALPHA;
use crate::bridge_mesh::shape::{
    ArchBay, ArchKind, Frame, push_extrusion, push_oriented_box, push_quad, push_side_slab, shade,
};
use crate::mesh::BuildingMesh;
use earth3d_core::MeshSurfaceKind;

const HEADWALL_DEPTH_M: f32 = 3.2;
const PIER_M: f32 = 2.2;
/// Bore panels sit behind the face so the stone reveal reads as depth.
const BORE_RECESS_M: f32 = 0.5;
const BORE_DEPTH_M: f32 = 3.6;
/// Wall crest above the surrounding ground.
const PARAPET_M: f32 = 1.0;
/// Masonry between the bore crown and the top of the headwall.
const SPANDREL_M: f32 = 1.2;
const COPING_M: f32 = 0.3;
const ROAD_LIFT_M: f32 = 0.22;
/// Longest wing-wall run; longer cuts would slice through surface streets.
const MAX_APPROACH_M: f32 = 60.0;
const MIN_APPROACH_M: f32 = 10.0;
/// Backing behind the headwall stays at parapet height and as wide as the face so it never
/// spreads over neighbouring blocks.
const BACKING_RUN_M: f32 = 6.0;
/// Steepest ramp down into a cutting.
pub(super) const MAX_APPROACH_GRADE: f32 = 0.16;

/// Heights of one portal in tile-local metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PortalLevels {
    /// Road surface grade where the approach meets the street.
    pub outer_y: f32,
    /// Ground level around and behind the headwall.
    pub grade_y: f32,
    /// Approach floor at the mouth.
    pub mouth_y: f32,
    /// Top of the headwall masonry (the coping sits on it).
    pub top_y: f32,
}

/// The approach descends in its cutting until the bore crown plus spandrel stays under the
/// parapet, but never steeper than [`MAX_APPROACH_GRADE`]: on a short approach the headwall
/// stands above the ground by whatever depth the ramp could not reach. Where the hillside already
/// rises far enough the road stays at the street's grade.
pub(super) fn portal_levels(ground_y: f32, rise: f32, bore_h: f32, len: f32) -> PortalLevels {
    let grade_y = ground_y + rise.max(0.0);
    let needed = ground_y - (grade_y + PARAPET_M - SPANDREL_M - bore_h);
    let mouth_y = ground_y - needed.clamp(0.0, MAX_APPROACH_GRADE * len.max(0.0));
    PortalLevels {
        outer_y: ground_y,
        grade_y,
        mouth_y,
        top_y: (mouth_y + bore_h + SPANDREL_M).max(grade_y + PARAPET_M),
    }
}

/// One cross-section of the approach cutting.
#[derive(Clone, Copy, Debug)]
pub(super) struct Station {
    /// Centreline point on the ground plane.
    pub pos: Vec3,
    /// Across the cutting, lengthened at a bend so both walls stay parallel to their stretches.
    pub right: Vec3,
    pub floor_y: f32,
    /// Top of the retaining walls.
    pub top_y: f32,
    /// Distance from the street end along the centreline.
    pub s_m: f32,
}

impl Station {
    fn at(&self, r: f32, y: f32) -> Vec3 {
        self.pos + self.right * r + Vec3::Y * y
    }
}

/// Centreline of the open cut from the mouth outward: `path` where the spec routes one (its
/// first point is the mouth), else straight back along the portal axis.
fn approach_line(tp: &TunnelPortalSpec, fr: &Frame, path: &[Vec3]) -> Vec<Vec3> {
    let mouth = fr.at(0.0, 0.0, 0.0);
    let mut line = vec![mouth];
    line.extend(path.iter().skip(1).map(|p| Vec3::new(p.x, 0.0, p.z)));
    line.dedup_by(|b, a| a.distance(*b) < 0.05);
    if line.len() < 2 {
        let len = tp.approach_len_m.clamp(MIN_APPROACH_M, MAX_APPROACH_M);
        line.push(fr.at(0.0, 0.0, -len));
    }
    line
}

/// Cross-sections of the cutting along `line` (mouth first), returned street end first. The floor
/// and wall tops run evenly from the street levels to the mouth levels of `levels(total length)`.
pub(super) fn approach_stations(
    fr: &Frame,
    line: &[Vec3],
    levels: impl Fn(f32) -> PortalLevels,
) -> (Vec<Station>, PortalLevels) {
    let pts: Vec<Vec3> = line.iter().rev().copied().collect();
    let dirs: Vec<Vec3> = pts
        .windows(2)
        .map(|w| match w {
            [a, b] => (*b - *a).normalize_or_zero(),
            _ => Vec3::ZERO,
        })
        .collect();
    let total: f32 = pts
        .windows(2)
        .map(|w| match w {
            [a, b] => a.distance(*b),
            _ => 0.0,
        })
        .sum();
    let lv = levels(total);
    let mut s_m = 0.0;
    let last = pts.len().saturating_sub(1);
    let stations = pts
        .iter()
        .enumerate()
        .map(|(i, &pos)| {
            if let Some(prev) = i.checked_sub(1).and_then(|k| pts.get(k)) {
                s_m += prev.distance(pos);
            }
            let across = |d: Option<&Vec3>| d.map(|d| d.cross(Vec3::Y).normalize_or_zero());
            let right = match (
                i.checked_sub(1).and_then(|k| across(dirs.get(k))),
                across(dirs.get(i)),
            ) {
                _ if i == last => fr.right,
                (Some(a), Some(b)) => (a + b) / (1.0 + a.dot(b)).max(0.6),
                (a, b) => a.or(b).unwrap_or(fr.right),
            };
            let t = if total > 0.0 { s_m / total } else { 1.0 };
            Station {
                pos,
                right,
                floor_y: lv.outer_y + (lv.mouth_y - lv.outer_y) * t,
                top_y: lv.outer_y + PARAPET_M + (lv.top_y - lv.outer_y - PARAPET_M) * t,
                s_m,
            }
        })
        .collect();
    (stations, lv)
}

/// `path` is the routed approach centreline in tile-local metres, mouth first; empty for a
/// straight approach.
pub(super) fn append_portal(
    tp: &TunnelPortalSpec,
    fr: &Frame,
    path: &[Vec3],
    ground_y: f32,
    stone: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let hw = tp.width_m * 0.5;
    let h = tp.height_m.max(5.5);
    let line = approach_line(tp, fr, path);
    let (stations, lv) = approach_stations(fr, &line, |len| {
        portal_levels(ground_y, tp.ground_rise_m, h, len)
    });
    append_headwall(fr, &lv, hw, h, &bore_spans(tp), stone, fid, mesh);
    append_approach(&stations, hw, stone, fid, mesh);
    append_berm(fr, &lv, hw, stone, fid, mesh);
}

/// Lateral `(left, right)` extent of each bore, left to right: the spec's own bores where it
/// carries them, else `bore_count` equal cells across the mouth.
pub(super) fn bore_spans(tp: &TunnelPortalSpec) -> Vec<(f32, f32)> {
    let hw = tp.width_m * 0.5;
    if !tp.bores.is_empty() {
        let mut spans: Vec<(f32, f32)> = tp
            .bores
            .iter()
            .map(|b| {
                (
                    (b.offset_m - b.width_m * 0.5).max(-hw),
                    (b.offset_m + b.width_m * 0.5).min(hw),
                )
            })
            .filter(|(l, r)| r - l > 1.0)
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !spans.is_empty() {
            return spans;
        }
    }
    let bores = usize::from(tp.bore_count).clamp(1, 3);
    let cell_w = hw * 2.0 / (bores as f32);
    (0..bores)
        .map(|i| {
            let centre = -hw + cell_w * (i as f32 + 0.5);
            let half = cell_w * 0.5 - PIER_M * 0.5;
            (centre - half, centre + half)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn append_headwall(
    fr: &Frame,
    lv: &PortalLevels,
    hw: f32,
    h: f32,
    spans: &[(f32, f32)],
    stone: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let dark = [10, 12, 16, TUNNEL_BORE_ALPHA];
    for (i, &(l, r)) in spans.iter().enumerate() {
        // Each bay's masonry runs to the middle of the pier it shares with its neighbour.
        let left = match i.checked_sub(1).and_then(|k| spans.get(k)) {
            Some(prev) => 0.5 * (prev.1 + l),
            None => -(hw + PIER_M),
        };
        let right = match spans.get(i + 1) {
            Some(next) => 0.5 * (r + next.0),
            None => hw + PIER_M,
        };
        let bay = ArchBay {
            cell: (left, right),
            centre: 0.5 * (l + r),
            half_w: 0.5 * (r - l),
            jamb_floor: (lv.mouth_y, lv.mouth_y),
            spring_y: lv.mouth_y + h * 0.62,
            apex_y: lv.mouth_y + h,
            top_y: lv.top_y,
            kind: ArchKind::Round,
            depth: (0.0, HEADWALL_DEPTH_M),
        };
        bay.push(mesh, fr, stone, fid);
        let bore = ArchBay {
            depth: (BORE_RECESS_M, BORE_DEPTH_M),
            ..bay
        };
        bore.push_opening(mesh, fr, lv.mouth_y, dark, fid);
    }
    push_oriented_box(
        mesh,
        fr.at(0.0, lv.top_y + COPING_M * 0.5, HEADWALL_DEPTH_M * 0.5 - 0.3),
        fr.right,
        Vec3::Y,
        fr.fwd,
        hw * 2.0 + PIER_M * 2.0 + 1.6,
        COPING_M,
        HEADWALL_DEPTH_M + 1.0,
        shade(stone, -14),
        fid,
    );
}

fn append_approach(
    stations: &[Station],
    hw: f32,
    stone: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let road = [48, 52, 58, BRIDGE_DECK_ALPHA];
    for pair in stations.windows(2) {
        let [a, b] = pair else { continue };
        let run = b.s_m - a.s_m;
        // Bare paving across the cutting: the carriageways themselves are the road ribbons, which
        // the viewer lowers onto this floor. One quad per straight stretch, street end first: the
        // viewer reads each stretch's two ends from its first and last uv.x.
        push_quad(
            mesh,
            [
                a.at(-hw, a.floor_y + ROAD_LIFT_M),
                a.at(hw, a.floor_y + ROAD_LIFT_M),
                b.at(hw, b.floor_y + ROAD_LIFT_M),
                b.at(-hw, b.floor_y + ROAD_LIFT_M),
            ],
            [[0.0, -hw], [0.0, hw], [run, hw], [run, -hw]],
            road,
            MeshSurfaceKind::Other,
            fid,
        );
        // Retaining walls run from the sinking floor up to a parapet over the ground beside them
        // at the street end, and meet the headwall top at the mouth.
        for sgn in [-1.0_f32, 1.0] {
            let wall = (sgn * (hw + 0.1), sgn * (hw + 1.5));
            let bottom = |st: &Station| st.floor_y - 0.5;
            let top = |st: &Station| st.top_y;
            push_wall(mesh, (a, b), wall, (&bottom, &top), shade(stone, -6), fid);
            let coping = (sgn * (hw - 0.1), sgn * (hw + 1.8));
            let cap = |st: &Station| st.top_y + COPING_M;
            push_wall(mesh, (a, b), coping, (&top, &cap), shade(stone, -20), fid);
        }
    }
}

/// Height of a wall edge at a station.
type HeightAt = dyn Fn(&Station) -> f32;

/// Prism between two stations spanning the lateral range `across` and the heights `(low, high)`
/// evaluated at each station.
fn push_wall(
    mesh: &mut BuildingMesh,
    (a, b): (&Station, &Station),
    across: (f32, f32),
    (low, high): (&HeightAt, &HeightAt),
    rgba: [u8; 4],
    fid: u32,
) {
    let (r0, r1) = (across.0.min(across.1), across.0.max(across.1));
    let corner = |st: &Station, y: f32| (st.at(r0, y), st.at(r1, y));
    let pts = [
        corner(b, low(b)),
        corner(a, low(a)),
        corner(a, high(a)),
        corner(b, high(b)),
    ];
    push_extrusion(mesh, pts, rgba, fid);
}

fn append_berm(
    fr: &Frame,
    lv: &PortalLevels,
    hw: f32,
    stone: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let earth = [
        stone[0].saturating_sub(40),
        stone[1].saturating_sub(24),
        stone[2].saturating_sub(40),
        TUNNEL_STRUCT_ALPHA,
    ];
    let quad = [
        (HEADWALL_DEPTH_M - 0.05, lv.mouth_y - 0.5),
        (HEADWALL_DEPTH_M + BACKING_RUN_M, lv.mouth_y - 0.5),
        (HEADWALL_DEPTH_M + BACKING_RUN_M, lv.grade_y + 0.4),
        (HEADWALL_DEPTH_M - 0.05, lv.top_y),
    ];
    push_side_slab(mesh, fr, quad, (-hw, hw), earth, fid);
}
