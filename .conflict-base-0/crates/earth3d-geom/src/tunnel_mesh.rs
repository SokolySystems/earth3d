//! 3D tunnel portals: arched headwalls over dark bores, tapered wing walls, an earth berm, and vent towers.

mod clearance;
mod portal;

#[cfg(test)]
mod tests;

pub use clearance::suppress_buildings_overlapping_tunnel_approaches;
use earth3d_core::{TunnelPortalSpec, TunnelStyle, geodetic_to_enu};
use glam::Vec3;

use crate::bridge_mesh::shape::{Frame, push_oriented_box, shade};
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
    let ground_y = tp.ground_elev_m - (origin.2 as f32);
    let rad = tp.heading_deg.to_radians();
    // Compass azimuth clockwise from north -> XZ forward direction (north is -Z, east is +X).
    let fwd = Vec3::new(rad.sin(), 0.0, -rad.cos()).normalize_or_zero();
    let frame = Frame {
        origin: Vec3::new(enu[0] as f32, 0.0, -(enu[1] as f32)),
        right: fwd.cross(Vec3::Y).normalize_or_zero(),
        fwd,
    };
    let stone = match tp.style {
        TunnelStyle::RiverTunnelPortal => [138, 128, 114, TUNNEL_STRUCT_ALPHA],
        TunnelStyle::UrbanUnderpass => [122, 122, 118, TUNNEL_STRUCT_ALPHA],
    };
    let path: Vec<Vec3> = tp
        .approach_path
        .iter()
        .map(|c| {
            let e = geodetic_to_enu(c.lon, c.lat, origin.2, origin);
            Vec3::new(e[0] as f32, 0.0, -(e[1] as f32))
        })
        .collect();
    portal::append_portal(tp, &frame, &path, ground_y, stone, fid, mesh);
    if let Some(vt) = tp.vent_tower_coord {
        append_vent_tower(vt, tp.vent_tower_height_m, origin, fid, mesh);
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
    let stone = [140, 132, 118, TUNNEL_STRUCT_ALPHA];
    let trim = shade(stone, 18);
    let louver = shade(stone, 46);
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
    for frac in [0.34_f32, 0.62, 0.86] {
        push_oriented_box(
            mesh,
            c + Vec3::Y * (h * (frac - 0.5)),
            Vec3::X,
            Vec3::Y,
            Vec3::Z,
            26.6,
            h * 0.07,
            26.6,
            louver,
            fid,
        );
    }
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
