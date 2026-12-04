//! Multi-typology 3D bridge mesh generator (`GothicSuspension`, `BeauxArtsSuspension`, `LatticeSuspension`, `CantileverTruss`, `SteelArch`, `Viaduct`).

mod cables;
pub(crate) mod towers;
mod truss;

use earth3d_core::{
    BridgeSpec, BridgeStyle, BuildingRecord, LonLat, MeshSurfaceKind, geodetic_to_enu,
};
use glam::Vec3;

use crate::mesh::BuildingMesh;
use cables::append_suspension_cables;
use towers::{append_anchorages, append_bridge_towers, push_oriented_box, push_prism, push_quad};
use truss::{append_arch_ribs, append_cantilever_truss, append_open_deck_truss};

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

/// Removes boxy municipal/OSM building records that overlap sculpted bridge tower or anchorage sites.
pub fn suppress_buildings_overlapping_bridges(
    buildings: &mut Vec<BuildingRecord>,
    bridges: &[BridgeSpec],
) -> usize {
    let mut clear_sites: Vec<(LonLat, f64)> = Vec::new();
    for br in bridges {
        let radius_m = f64::from(br.tower_width_m.max(26.0)) * 1.15;
        if !br.tower_coords.is_empty() {
            for &tc in &br.tower_coords {
                clear_sites.push((tc, radius_m));
            }
        } else if br.centerline.len() >= 2 {
            for &frac in &br.tower_fractions {
                clear_sites.push((interpolate_lonlat(&br.centerline, frac), radius_m));
            }
        }
        for &ac in &br.anchorage_coords {
            clear_sites.push((ac, f64::from(br.deck_width_m.max(24.0)) * 0.95));
        }
    }
    if clear_sites.is_empty() {
        return 0;
    }
    let before = buildings.len();
    buildings.retain(|rec| {
        let Some(c) = rec.footprint.centroid() else {
            return true;
        };
        !clear_sites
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
    let trim_rgba = [
        struct_rgb[0],
        struct_rgb[1],
        struct_rgb[2],
        BRIDGE_STRUCT_ALPHA,
    ];

    append_roadway_decks(br, &samples, trim_rgba, fid, mesh);
    if br.has_central_promenade {
        append_promenade(&samples, fid, mesh);
    }

    let tower_locs = append_bridge_towers(br, &samples, origin, trim_rgba, fid, mesh);
    append_anchorages(br, &samples, origin, fid, mesh);
    append_approach_piers(
        br,
        &samples,
        &tower_locs,
        trim_rgba,
        origin.2 as f32,
        fid,
        mesh,
    );

    match br.style {
        BridgeStyle::GothicSuspension
        | BridgeStyle::BeauxArtsSuspension
        | BridgeStyle::LatticeSuspension
        | BridgeStyle::CableStayed => {
            append_open_deck_truss(br, &samples, trim_rgba, fid, mesh);
            append_suspension_cables(br, &samples, &tower_locs, struct_rgb, origin, fid, mesh);
        }
        BridgeStyle::CantileverTruss => {
            append_open_deck_truss(br, &samples, trim_rgba, fid, mesh);
            append_cantilever_truss(br, &samples, &tower_locs, trim_rgba, fid, mesh);
        }
        BridgeStyle::SteelArch => {
            append_arch_ribs(br, &samples, trim_rgba, origin.2 as f32, fid, mesh);
        }
        BridgeStyle::Viaduct => {
            append_viaduct_fascia(br, &samples, trim_rgba, fid, mesh);
        }
    }
}

fn append_roadway_decks(
    br: &BridgeSpec,
    samples: &[DeckSample],
    trim_rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let hw = br.deck_width_m * 0.5;
    let thick = if br.deck_levels >= 2 { 1.4 } else { 1.8 };
    let deck_rgba = [54, 58, 64, BRIDGE_DECK_ALPHA];
    let bot_rgba = [
        trim_rgba[0].saturating_sub(32),
        trim_rgba[1].saturating_sub(32),
        trim_rgba[2].saturating_sub(32),
        BRIDGE_STRUCT_ALPHA,
    ];
    let levels: &[f32] = if br.deck_levels >= 2 {
        &[0.0, -(br.deck_thickness_m * 0.62)]
    } else {
        &[0.0]
    };

    for &y_off in levels {
        let up = Vec3::Y * y_off;
        let down = Vec3::new(0.0, -thick, 0.0);
        for pair in samples.windows(2) {
            let [a, b] = pair else { continue };
            let ds = (b.s_m - a.s_m).max(1.0);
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
        }
    }
}

fn append_promenade(samples: &[DeckSample], fid: u32, mesh: &mut BuildingMesh) {
    let timber = [148, 126, 98, BRIDGE_STRUCT_ALPHA];
    for pair in samples.windows(2) {
        let [a, b] = pair else { continue };
        push_prism(
            mesh,
            a.pos + Vec3::Y * 2.1,
            b.pos + Vec3::Y * 2.1,
            4.4,
            0.7,
            timber,
            fid,
        );
    }
}

fn append_viaduct_fascia(
    br: &BridgeSpec,
    samples: &[DeckSample],
    trim_rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let off = br.deck_width_m * 0.5 - 0.5;
    for pair in samples.windows(2) {
        let [a, b] = pair else { continue };
        for sgn in [-1.0_f32, 1.0_f32] {
            let p0 = a.pos + a.right * (sgn * off) - Vec3::Y * 0.4;
            let p1 = b.pos + b.right * (sgn * off) - Vec3::Y * 0.4;
            push_prism(mesh, p0, p1, 0.8, 2.2, trim_rgba, fid);
        }
    }
}

fn append_approach_piers(
    br: &BridgeSpec,
    samples: &[DeckSample],
    towers: &[towers::TowerLoc],
    trim_rgba: [u8; 4],
    origin_alt: f32,
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let total_len = samples.last().map_or(1.0, |s| s.s_m).max(1.0);
    let base_y = -4.0 - origin_alt;
    let pier_rgba = [
        trim_rgba[0].saturating_sub(14),
        trim_rgba[1].saturating_sub(14),
        trim_rgba[2].saturating_sub(14),
        BRIDGE_STRUCT_ALPHA,
    ];
    let hw = (br.deck_width_m * 0.36).max(4.0);
    let t0_s = towers.first().map(|t| t.s_m);
    let t1_s = towers.last().map(|t| t.s_m);
    let mut next_pier = 55.0_f32;
    for s in samples {
        if s.s_m < next_pier || s.s_m > total_len - 35.0 {
            continue;
        }
        next_pier += 62.0;
        let near_tower = towers.iter().any(|t| (t.s_m - s.s_m).abs() < 55.0);
        let in_channel = matches!((t0_s, t1_s), (Some(a), Some(b)) if b > a + 90.0 && s.s_m > a + 35.0 && s.s_m < b - 35.0);
        if near_tower || in_channel {
            continue;
        }
        let deck_bot = s.pos.y - br.deck_thickness_m * 0.85;
        if deck_bot <= base_y + 1.5 {
            continue;
        }
        let fwd = Vec3::Y.cross(s.right).normalize_or_zero();
        for sgn in [-1.0_f32, 1.0_f32] {
            let c = Vec3::new(s.pos.x, 0.5 * (base_y + deck_bot), s.pos.z) + s.right * (sgn * hw);
            push_oriented_box(
                mesh,
                c,
                s.right,
                Vec3::Y,
                fwd,
                2.6,
                (deck_bot - base_y).abs(),
                2.6,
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
            total += Vec3::new(b.x - a.x, 0.0, b.z - a.z).length();
            cum.push(total);
        }
    }
    if total < 10.0 {
        return Vec::new();
    }
    let steps = if br.style == BridgeStyle::Viaduct {
        (total / 36.0).ceil().clamp(6.0, 28.0) as usize
    } else {
        (total / 24.0).ceil().clamp(24.0, 110.0) as usize
    };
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

pub(super) fn to_yup(enu: [f64; 3]) -> Vec3 {
    Vec3::new(enu[0] as f32, enu[2] as f32, -(enu[1] as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use earth3d_core::BridgeMaterial;

    #[test]
    fn generates_valid_brooklyn_and_queensboro_bridges() {
        let bk = BridgeSpec {
            id: "test-bk".to_string(),
            name: "Brooklyn Bridge".to_string(),
            style: BridgeStyle::GothicSuspension,
            material: BridgeMaterial::GothicStone,
            centerline: vec![
                LonLat {
                    lon: -74.0038,
                    lat: 40.7113,
                },
                LonLat {
                    lon: -73.9969,
                    lat: 40.7061,
                },
                LonLat {
                    lon: -73.9898,
                    lat: 40.7006,
                },
            ],
            tower_coords: vec![
                LonLat {
                    lon: -73.9988,
                    lat: 40.7075,
                },
                LonLat {
                    lon: -73.9945,
                    lat: 40.7042,
                },
            ],
            anchorage_coords: vec![],
            deck_width_m: 26.0,
            deck_thickness_m: 5.2,
            deck_clearance_m: 41.0,
            approach_elev_m: 14.0,
            deck_levels: 1,
            has_central_promenade: true,
            cable_count: 4,
            tower_fractions: vec![0.34, 0.66],
            tower_height_m: 84.3,
            tower_width_m: 42.5,
            cable_sag_m: 45.0,
            structure_rgb_override: None,
        };
        let mesh = generate_bridges_mesh(&[bk], (-74.005, 40.714, 0.0));
        assert!(!mesh.positions.is_empty());
        assert!(!mesh.indices.is_empty());
        let max_y = mesh.positions.iter().map(|p| p[1]).fold(0.0_f32, f32::max);
        assert!(max_y >= 80.0, "expected tower >= 80m, got {max_y}");
        assert!(mesh.colors.iter().any(|c| c[3] == BRIDGE_DECK_ALPHA));
        assert!(mesh.colors.iter().any(|c| c[3] == BRIDGE_STRUCT_ALPHA));
    }
}
