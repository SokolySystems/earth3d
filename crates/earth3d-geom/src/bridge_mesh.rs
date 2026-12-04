//! Structural 3D bridge mesh generator (roadway box girders, twin-leg towers, catenary cables, suspenders, and piers).

mod towers;

use earth3d_core::{
    BridgeSpec, BridgeStyle, BuildingRecord, LonLat, MeshSurfaceKind, geodetic_to_enu,
};
use glam::Vec3;

use crate::mesh::BuildingMesh;
use towers::{append_bridge_towers, append_suspension_cables, push_prism, push_quad};

/// Vertex alpha marker for paved bridge roadway asphalt surfaces (`COLOR_0.a == 8`).
pub const BRIDGE_DECK_ALPHA: u8 = 8;
/// Vertex alpha marker for structural stone/steel towers, trusses, cables, and piers (`COLOR_0.a == 9`).
pub const BRIDGE_STRUCT_ALPHA: u8 = 9;

#[derive(Clone, Copy)]
pub(super) struct DeckSample {
    pub pos: Vec3,
    pub right: Vec3,
    pub s_m: f32,
}

/// Generates a combined triangulated [`BuildingMesh`] in local Y-up ENU coordinates for all `bridges`.
#[must_use]
pub fn generate_bridges_mesh(bridges: &[BridgeSpec], origin: (f64, f64, f64)) -> BuildingMesh {
    let mut mesh = BuildingMesh::default();
    for (idx, bridge) in bridges.iter().enumerate() {
        let Ok(fid) = u32::try_from(idx) else {
            break;
        };
        append_single_bridge(bridge, origin, fid, &mut mesh);
    }
    mesh
}

/// Removes boxy municipal/OSM building records that overlap sculpted bridge tower sites.
pub fn suppress_buildings_overlapping_bridges(
    buildings: &mut Vec<BuildingRecord>,
    bridges: &[BridgeSpec],
) -> usize {
    let mut tower_sites: Vec<(LonLat, f64)> = Vec::new();
    for br in bridges {
        if br.tower_fractions.is_empty() || br.centerline.len() < 2 {
            continue;
        }
        let radius_m = f64::from(br.tower_width_m.max(26.0)) * 1.1;
        for &frac in &br.tower_fractions {
            tower_sites.push((interpolate_lonlat(&br.centerline, frac), radius_m));
        }
    }
    if tower_sites.is_empty() {
        return 0;
    }
    let before = buildings.len();
    buildings.retain(|rec| {
        let Some(c) = rec.footprint.centroid() else {
            return true;
        };
        !tower_sites
            .iter()
            .any(|&(tc, rad)| approx_dist_m(c, tc) <= rad)
    });
    before.saturating_sub(buildings.len())
}

fn append_single_bridge(
    br: &BridgeSpec,
    origin: (f64, f64, f64),
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let pts: Vec<Vec3> = br
        .centerline
        .iter()
        .map(|p| to_yup(geodetic_to_enu(p.lon, p.lat, origin.2, origin)))
        .collect();
    if pts.len() < 2 {
        return;
    }
    let samples = sample_centerline(&pts, br, origin.2 as f32);
    if samples.len() < 2 {
        return;
    }
    let struct_rgb = br.structure_rgb();
    append_deck_and_parapets(br, &samples, struct_rgb, fid, mesh);
    append_approach_piers(br, &samples, struct_rgb, origin.2 as f32, fid, mesh);

    if matches!(br.style, BridgeStyle::Suspension | BridgeStyle::CableStayed) {
        let tower_locs = append_bridge_towers(br, &samples, struct_rgb, origin.2 as f32, fid, mesh);
        append_suspension_cables(
            br,
            &samples,
            &tower_locs,
            struct_rgb,
            origin.2 as f32,
            fid,
            mesh,
        );
    }
}

fn append_deck_and_parapets(
    br: &BridgeSpec,
    samples: &[DeckSample],
    struct_rgb: [u8; 3],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let hw = br.deck_width_m * 0.5;
    let thick = br.deck_thickness_m.max(2.0);
    let deck_rgba = [54, 58, 64, BRIDGE_DECK_ALPHA];
    let trim_rgba = [
        struct_rgb[0],
        struct_rgb[1],
        struct_rgb[2],
        BRIDGE_STRUCT_ALPHA,
    ];
    let bot_rgba = [
        struct_rgb[0].saturating_sub(28),
        struct_rgb[1].saturating_sub(28),
        struct_rgb[2].saturating_sub(28),
        BRIDGE_STRUCT_ALPHA,
    ];

    for pair in samples.windows(2) {
        let [a, b] = pair else { continue };
        let ds = (b.s_m - a.s_m).max(1.0);
        let a_l = a.pos - a.right * hw;
        let a_r = a.pos + a.right * hw;
        let b_l = b.pos - b.right * hw;
        let b_r = b.pos + b.right * hw;
        let down = Vec3::new(0.0, -thick, 0.0);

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
        push_quad(
            mesh,
            [a_l + down, a_l, b_l, b_l + down],
            [[0.0, 0.0], [0.0, thick], [ds, thick], [ds, 0.0]],
            trim_rgba,
            MeshSurfaceKind::Wall,
            fid,
        );
        push_quad(
            mesh,
            [a_r, a_r + down, b_r + down, b_r],
            [[0.0, thick], [0.0, 0.0], [ds, 0.0], [ds, thick]],
            trim_rgba,
            MeshSurfaceKind::Wall,
            fid,
        );

        let parapet_h = Vec3::Y * 1.45;
        let off = hw - 0.55;
        for sgn in [-1.0_f32, 1.0_f32] {
            let p0 = a.pos + a.right * (sgn * off) + parapet_h * 0.5;
            let p1 = b.pos + b.right * (sgn * off) + parapet_h * 0.5;
            push_prism(mesh, p0, p1, 0.65, 1.45, trim_rgba, fid);
        }
    }
}

fn append_approach_piers(
    br: &BridgeSpec,
    samples: &[DeckSample],
    struct_rgb: [u8; 3],
    origin_alt: f32,
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let total_len = samples.last().map_or(1.0, |s| s.s_m).max(1.0);
    let base_y = -4.0 - origin_alt;
    let pier_rgba = [
        struct_rgb[0].saturating_sub(14),
        struct_rgb[1].saturating_sub(14),
        struct_rgb[2].saturating_sub(14),
        BRIDGE_STRUCT_ALPHA,
    ];
    let hw = (br.deck_width_m * 0.36).max(4.0);
    let mut next_pier = 55.0_f32;
    for s in samples {
        if s.s_m < next_pier || s.s_m > total_len - 35.0 {
            continue;
        }
        next_pier += 65.0;
        let frac = s.s_m / total_len;
        let near_tower = br
            .tower_fractions
            .iter()
            .any(|&tf| (frac - tf).abs() < 0.09);
        let in_channel = br
            .tower_fractions
            .first()
            .zip(br.tower_fractions.get(1))
            .is_some_and(|(&f0, &f1)| frac > f0 + 0.05 && frac < f1 - 0.05);
        if near_tower || in_channel {
            continue;
        }
        let deck_bot = s.pos.y - br.deck_thickness_m * 0.9;
        if deck_bot <= base_y + 1.5 {
            continue;
        }
        for sgn in [-1.0_f32, 1.0_f32] {
            let c = Vec3::new(s.pos.x, 0.0, s.pos.z) + s.right * (sgn * hw);
            push_prism(
                mesh,
                Vec3::new(c.x, base_y, c.z),
                Vec3::new(c.x, deck_bot, c.z),
                2.4,
                2.4,
                pier_rgba,
                fid,
            );
        }
    }
}

fn sample_centerline(pts: &[Vec3], br: &BridgeSpec, origin_alt: f32) -> Vec<DeckSample> {
    let mut total = 0.0_f32;
    let mut cum = vec![0.0_f32];
    for win in pts.windows(2) {
        if let [a, b] = win {
            let seg = Vec3::new(b.x - a.x, 0.0, b.z - a.z).length();
            total += seg;
            cum.push(total);
        }
    }
    if total < 10.0 {
        return Vec::new();
    }
    let steps = (total / 16.0).ceil().clamp(16.0, 240.0) as usize;
    let mut raw_pos = Vec::with_capacity(steps.wrapping_add(1));
    for i in 0..=steps {
        let s = total * (i as f32 / steps as f32);
        let mut p = interp_polyline(pts, &cum, s);
        let t = (s / total).clamp(0.0, 1.0);
        let arch = 4.0 * t * (1.0 - t);
        let y_m = br.approach_elev_m + (br.deck_clearance_m - br.approach_elev_m) * arch;
        p.y = y_m - origin_alt;
        raw_pos.push((p, s));
    }
    raw_pos
        .iter()
        .enumerate()
        .map(|(i, &(pos, s_m))| {
            let prev = raw_pos.get(i.saturating_sub(1)).map_or(pos, |v| v.0);
            let next = raw_pos.get(i.wrapping_add(1)).map_or(pos, |v| v.0);
            let tangent = Vec3::new(next.x - prev.x, 0.0, next.z - prev.z).normalize_or_zero();
            let fwd = if tangent == Vec3::ZERO {
                Vec3::X
            } else {
                tangent
            };
            let right = fwd.cross(Vec3::Y).normalize_or_zero();
            DeckSample { pos, right, s_m }
        })
        .collect()
}

fn interp_polyline(pts: &[Vec3], cum: &[f32], s: f32) -> Vec3 {
    for (idx, win) in cum.windows(2).enumerate() {
        let [s0, s1] = win else { continue };
        if s <= *s1 || idx.wrapping_add(2) == cum.len() {
            let len = (*s1 - *s0).max(1e-4);
            let t = ((s - *s0) / len).clamp(0.0, 1.0);
            if let (Some(&a), Some(&b)) = (pts.get(idx), pts.get(idx.wrapping_add(1))) {
                return a.lerp(b, t);
            }
        }
    }
    pts.last().copied().unwrap_or(Vec3::ZERO)
}

fn interpolate_lonlat(pts: &[LonLat], frac: f32) -> LonLat {
    let Some(&first) = pts.first() else {
        return LonLat { lon: 0.0, lat: 0.0 };
    };
    if pts.len() < 2 {
        return first;
    }
    let f = frac.clamp(0.0, 1.0) as f64 * (pts.len() - 1) as f64;
    let idx = (f.floor() as usize).min(pts.len().saturating_sub(2));
    let t = f - idx as f64;
    let (Some(&a), Some(&b)) = (pts.get(idx), pts.get(idx.wrapping_add(1))) else {
        return first;
    };
    LonLat {
        lon: a.lon + (b.lon - a.lon) * t,
        lat: a.lat + (b.lat - a.lat) * t,
    }
}

fn approx_dist_m(a: LonLat, b: LonLat) -> f64 {
    let mid_lat = (a.lat + b.lat) * 0.5;
    let dx = (a.lon - b.lon) * 111_320.0 * mid_lat.to_radians().cos().abs().max(0.1);
    let dy = (a.lat - b.lat) * 110_574.0;
    dx.hypot(dy)
}

fn to_yup(enu: [f64; 3]) -> Vec3 {
    Vec3::new(enu[0] as f32, enu[2] as f32, -(enu[1] as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use earth3d_core::BridgeMaterial;

    #[test]
    fn generates_valid_brooklyn_bridge_mesh_with_clearance() {
        let br = BridgeSpec {
            id: "test-bk".to_string(),
            name: "Brooklyn Bridge".to_string(),
            style: BridgeStyle::Suspension,
            material: BridgeMaterial::GothicStone,
            centerline: vec![
                LonLat {
                    lon: -74.0046,
                    lat: 40.7116,
                },
                LonLat {
                    lon: -73.9969,
                    lat: 40.7061,
                },
                LonLat {
                    lon: -73.9896,
                    lat: 40.7010,
                },
            ],
            deck_width_m: 26.0,
            deck_thickness_m: 5.2,
            deck_clearance_m: 41.0,
            approach_elev_m: 14.0,
            tower_fractions: vec![0.34, 0.66],
            tower_height_m: 84.0,
            tower_width_m: 34.0,
            cable_sag_m: 45.0,
        };
        let mesh = generate_bridges_mesh(&[br], (-74.005, 40.714, 0.0));
        assert!(!mesh.positions.is_empty());
        assert!(!mesh.indices.is_empty());
        assert_eq!(mesh.positions.len(), mesh.normals.len());
        let max_y = mesh.positions.iter().map(|p| p[1]).fold(0.0_f32, f32::max);
        assert!(max_y >= 80.0, "expected tower >= 80m, got {max_y}");
        assert!(mesh.colors.iter().any(|c| c[3] == BRIDGE_DECK_ALPHA));
        assert!(mesh.colors.iter().any(|c| c[3] == BRIDGE_STRUCT_ALPHA));
    }
}
