//! 3D Tunnel portal headwalls, dark recessed bores, sunken approach ramps, and ventilation shafts.

use earth3d_core::{MeshSurfaceKind, TunnelPortalSpec, TunnelStyle, geodetic_to_enu};
use glam::Vec3;

use crate::bridge_mesh::BRIDGE_DECK_ALPHA;
use crate::bridge_mesh::towers::{push_oriented_box, push_quad};
use crate::mesh::BuildingMesh;

/// Vertex alpha marker for dark recessed tunnel bore interiors (`COLOR_0.a == 12`).
pub const TUNNEL_BORE_ALPHA: u8 = 12;

/// Vertex alpha marker for structural concrete/stone tunnel portals (`COLOR_0.a == 9`).
const TUNNEL_STRUCT_ALPHA: u8 = 9;

/// Generates a combined triangulated [`BuildingMesh`] in local Y-up ENU coordinates for `tunnels`.
#[must_use]
pub fn generate_tunnels_mesh(
    tunnels: &[TunnelPortalSpec],
    origin: (f64, f64, f64),
) -> BuildingMesh {
    let mut mesh = BuildingMesh::default();
    for (idx, t) in tunnels.iter().enumerate() {
        let Ok(fid) = u32::try_from(idx) else {
            break;
        };
        append_single_tunnel(t, origin, fid, &mut mesh);
    }
    mesh
}

fn append_single_tunnel(
    tp: &TunnelPortalSpec,
    origin: (f64, f64, f64),
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let enu = geodetic_to_enu(tp.portal_coord.lon, tp.portal_coord.lat, origin.2, origin);
    let base_y = tp.ground_elev_m - (origin.2 as f32);
    let portal_pos = Vec3::new(enu[0] as f32, base_y, -(enu[1] as f32));

    let rad = tp.heading_deg.to_radians();
    // Compass azimuth clockwise from north -> XZ forward direction (north is -Z, east is +X).
    let fwd = Vec3::new(rad.sin(), 0.0, -rad.cos()).normalize_or_zero();
    let right = fwd.cross(Vec3::Y).normalize_or_zero();

    let stone_rgb = match tp.style {
        TunnelStyle::RiverTunnelPortal => [156, 150, 140, TUNNEL_STRUCT_ALPHA],
        TunnelStyle::UrbanUnderpass => [138, 136, 130, TUNNEL_STRUCT_ALPHA],
    };
    let dark_bore = [10, 12, 16, TUNNEL_BORE_ALPHA];
    let hw = tp.width_m * 0.5;
    let h = tp.height_m.max(5.5);

    append_portal_headwall(
        portal_pos,
        right,
        fwd,
        tp.width_m,
        hw,
        h,
        tp.bore_count,
        stone_rgb,
        dark_bore,
        fid,
        mesh,
    );
    append_sunken_approach(
        portal_pos,
        right,
        fwd,
        hw,
        h,
        tp.approach_len_m,
        stone_rgb,
        fid,
        mesh,
    );
    if let Some(vt) = tp.vent_tower_coord {
        append_vent_tower(vt, tp.vent_tower_height_m, origin, fid, mesh);
    }
}

#[allow(clippy::too_many_arguments)]
fn append_portal_headwall(
    portal_pos: Vec3,
    right: Vec3,
    fwd: Vec3,
    width_m: f32,
    hw: f32,
    h: f32,
    bore_count: u8,
    stone_rgb: [u8; 4],
    dark_bore: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    push_oriented_box(
        mesh,
        portal_pos + Vec3::Y * (h + 1.1) + fwd * 1.4,
        right,
        Vec3::Y,
        fwd,
        width_m + 4.4,
        2.2,
        3.2,
        stone_rgb,
        fid,
    );
    for side in [-1.0_f32, 1.0_f32] {
        push_oriented_box(
            mesh,
            portal_pos + Vec3::Y * (h * 0.5) + right * (side * (hw + 1.1)) + fwd * 1.4,
            right,
            Vec3::Y,
            fwd,
            2.2,
            h,
            3.2,
            stone_rgb,
            fid,
        );
    }
    push_oriented_box(
        mesh,
        portal_pos + Vec3::Y * (h * 0.48) + fwd * 7.5,
        right,
        Vec3::Y,
        fwd,
        width_m - 0.6,
        h * 0.94,
        13.0,
        dark_bore,
        fid,
    );
    if bore_count >= 2 {
        push_oriented_box(
            mesh,
            portal_pos + Vec3::Y * (h * 0.5) + fwd * 1.2,
            right,
            Vec3::Y,
            fwd,
            1.8,
            h,
            3.4,
            stone_rgb,
            fid,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn append_sunken_approach(
    portal_pos: Vec3,
    right: Vec3,
    fwd: Vec3,
    hw: f32,
    h: f32,
    approach_len_m: f32,
    wall_rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let len = approach_len_m.max(20.0);
    let ramp_y_start = -2.8_f32;
    let deck_rgba = [48, 52, 58, BRIDGE_DECK_ALPHA];
    let p_in = portal_pos + Vec3::Y * ramp_y_start;
    let p_out = portal_pos - fwd * len + Vec3::Y * 0.12;
    push_quad(
        mesh,
        [
            p_in - right * hw,
            p_in + right * hw,
            p_out + right * hw,
            p_out - right * hw,
        ],
        [[0.0, -hw], [0.0, hw], [len, hw], [len, -hw]],
        deck_rgba,
        MeshSurfaceKind::Other,
        fid,
    );

    // Flared retaining wing walls stepping down from portal cornice to street grade.
    let segs = 4_usize;
    for i in 0..segs {
        let f0 = (i as f32) / (segs as f32);
        let f1 = (i.wrapping_add(1) as f32) / (segs as f32);
        let fm = 0.5 * (f0 + f1);
        let wall_top = h * 0.72 * (1.0 - fm) + 0.6;
        let seg_len = len / (segs as f32);
        let c_mid = portal_pos - fwd * (fm * len) + Vec3::Y * (0.5 * (ramp_y_start + wall_top));
        let wh = (wall_top - ramp_y_start).max(1.0);
        for sgn in [-1.0_f32, 1.0_f32] {
            push_oriented_box(
                mesh,
                c_mid + right * (sgn * (hw + 0.85)),
                right,
                Vec3::Y,
                fwd,
                1.5,
                wh,
                seg_len,
                wall_rgba,
                fid,
            );
        }
    }
}

fn append_vent_tower(
    coord: earth3d_core::LonLat,
    height_m: f32,
    origin: (f64, f64, f64),
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let enu = geodetic_to_enu(coord.lon, coord.lat, origin.2, origin);
    let base_y = -2.0 - (origin.2 as f32);
    let h = height_m.max(22.0);
    let c = Vec3::new(enu[0] as f32, base_y + h * 0.5, -(enu[1] as f32));
    let stone = [164, 156, 142, TUNNEL_STRUCT_ALPHA];
    let trim = [132, 128, 122, TUNNEL_STRUCT_ALPHA];
    push_oriented_box(
        mesh,
        c,
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        26.0,
        h,
        26.0,
        stone,
        fid,
    );
    push_oriented_box(
        mesh,
        c + Vec3::Y * (h * 0.5 + 2.0),
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        21.0,
        4.0,
        21.0,
        trim,
        fid,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use earth3d_core::LonLat;

    #[test]
    fn generates_tunnel_portal_and_vent_tower_mesh() {
        let tp = TunnelPortalSpec {
            id: "carey".to_string(),
            name: "Hugh L. Carey Tunnel".to_string(),
            style: TunnelStyle::RiverTunnelPortal,
            portal_coord: LonLat {
                lon: -74.01516,
                lat: 40.70527,
            },
            heading_deg: 162.0,
            width_m: 26.0,
            height_m: 9.5,
            bore_count: 2,
            approach_len_m: 85.0,
            ground_elev_m: 3.0,
            vent_tower_coord: Some(LonLat {
                lon: -74.0128,
                lat: 40.6929,
            }),
            vent_tower_height_m: 36.0,
        };
        let mesh = generate_tunnels_mesh(&[tp], (-74.014, 40.705, 0.0));
        assert!(!mesh.positions.is_empty());
        assert!(
            mesh.colors.iter().any(|c| c[3] == TUNNEL_BORE_ALPHA),
            "expected dark tunnel bore alpha markers"
        );
        assert!(
            mesh.colors.iter().any(|c| c[3] == BRIDGE_DECK_ALPHA),
            "expected sunken asphalt roadway ramp"
        );
    }
}
