//! Procedural 3D rooftop superstructures: mechanical penthouses, HVAC chillers, and NYC water tanks.

use earth3d_core::{
    BuildingRecord, FACADE_STYLE_COMMERCIAL_GLASS, FACADE_STYLE_LANDMARK_STONE,
    FACADE_STYLE_RESIDENTIAL_BRICK, MeshSurfaceKind, RoofShape, geodetic_to_enu,
};
use glam::Vec3;

use crate::bridge_mesh::towers::push_oriented_box;
use crate::mesh::BuildingMesh;

/// Appends compact 3D rooftop penthouses, HVAC equipment, and water tanks on tall flat roofs.
#[allow(clippy::too_many_arguments)]
pub fn append_rooftop_superstructures(
    rec: &BuildingRecord,
    origin: (f64, f64, f64),
    flat_top_y: f32,
    center_xz: Option<[f32; 2]>,
    feature_id: u32,
    mesh: &mut BuildingMesh,
) {
    if rec.is_part || rec.roof_shape != RoofShape::Flat || rec.height_m < 32.0 {
        return;
    }
    let Some((cx, cz, span_x, span_z)) = compute_footprint_span(rec, origin, center_xz) else {
        return;
    };
    let min_span = span_x.min(span_z);
    if min_span < 16.5 {
        return;
    }
    let seed = hash_id(&rec.id, feature_id);
    let wall_rgb = match rec.facade_style_id {
        FACADE_STYLE_COMMERCIAL_GLASS => [146, 152, 160, 3],
        FACADE_STYLE_LANDMARK_STONE => [164, 156, 144, 6],
        FACADE_STYLE_RESIDENTIAL_BRICK => [142, 108, 92, 2],
        _ => [138, 136, 130, 3],
    };
    let pw = (span_x * 0.34).clamp(4.2, 13.0);
    let pd = (span_z * 0.34).clamp(4.2, 13.0);
    let ph = if rec.height_m >= 95.0 {
        5.2 + ((seed % 3) as f32) * 1.1
    } else {
        3.2 + ((seed % 3) as f32) * 0.6
    };
    let ox = if seed.is_multiple_of(2) { 0.12 } else { -0.12 } * (span_x - pw).max(0.0);
    let oz = if (seed >> 3).is_multiple_of(2) {
        0.12
    } else {
        -0.12
    } * (span_z - pd).max(0.0);

    append_penthouse_and_cap(
        cx + ox,
        flat_top_y,
        cz + oz,
        pw,
        ph,
        pd,
        wall_rgb,
        rec.height_m >= 65.0,
        feature_id,
        mesh,
    );

    if min_span >= 18.0 {
        let is_water_tank = (rec.facade_style_id == FACADE_STYLE_RESIDENTIAL_BRICK
            || rec.facade_style_id == FACADE_STYLE_LANDMARK_STONE)
            && rec.height_m <= 105.0
            && seed.is_multiple_of(3);
        if is_water_tank {
            append_water_tank(cx - ox * 1.4, flat_top_y, cz - oz * 1.4, feature_id, mesh);
        } else if rec.height_m >= 32.0 {
            push_oriented_box(
                mesh,
                Vec3::new(cx - ox * 1.25, flat_top_y + 1.1, cz - oz * 1.25),
                Vec3::X,
                Vec3::Y,
                Vec3::Z,
                3.4,
                2.2,
                2.4,
                [122, 128, 134, 4],
                feature_id,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn append_penthouse_and_cap(
    px: f32,
    flat_top_y: f32,
    pz: f32,
    pw: f32,
    ph: f32,
    pd: f32,
    wall_rgb: [u8; 4],
    include_cap: bool,
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    push_oriented_box(
        mesh,
        Vec3::new(px, flat_top_y + ph * 0.5, pz),
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        pw,
        ph,
        pd,
        wall_rgb,
        fid,
    );
    if !include_cap {
        return;
    }
    push_oriented_box(
        mesh,
        Vec3::new(px, flat_top_y + ph + 0.18, pz),
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        pw + 0.35,
        0.36,
        pd + 0.35,
        [98, 102, 108, 0],
        fid,
    );
}

fn append_water_tank(cx: f32, base_y: f32, cz: f32, fid: u32, mesh: &mut BuildingMesh) {
    let steel_rgba = [64, 68, 72, 4];
    let cedar_rgba = [132, 92, 60, 2];
    let cap_rgba = [78, 82, 86, 0];
    push_oriented_box(
        mesh,
        Vec3::new(cx, base_y + 1.1, cz),
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        2.1,
        2.2,
        2.1,
        steel_rgba,
        fid,
    );
    push_oriented_box(
        mesh,
        Vec3::new(cx, base_y + 3.5, cz),
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        2.9,
        2.7,
        2.9,
        cedar_rgba,
        fid,
    );
    let _ = MeshSurfaceKind::Roof;
    push_oriented_box(
        mesh,
        Vec3::new(cx, base_y + 5.1, cz),
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        2.1,
        0.55,
        2.1,
        cap_rgba,
        fid,
    );
}

fn compute_footprint_span(
    rec: &BuildingRecord,
    origin: (f64, f64, f64),
    center_xz: Option<[f32; 2]>,
) -> Option<(f32, f32, f32, f32)> {
    let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut min_z, mut max_z) = (f32::INFINITY, f32::NEG_INFINITY);
    if rec.footprint.exterior.len() < 3 {
        return None;
    }
    for pt in &rec.footprint.exterior {
        let enu = geodetic_to_enu(pt.lon, pt.lat, origin.2, origin);
        let x = enu[0] as f32;
        let z = -(enu[1] as f32);
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_z = min_z.min(z);
        max_z = max_z.max(z);
    }
    let sx = (max_x - min_x).max(0.0);
    let sz = (max_z - min_z).max(0.0);
    let (cx, cz) = match center_xz {
        Some([x, z]) => (x, z),
        None => (0.5 * (min_x + max_x), 0.5 * (min_z + max_z)),
    };
    Some((cx, cz, sx, sz))
}

fn hash_id(id: &str, seed: u32) -> u32 {
    let mut h = 2_166_136_261_u32 ^ seed;
    for &b in id.as_bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16_777_619);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use earth3d_core::{BuildingClass, FootprintPolygon, LonLat, SourceTier};

    #[test]
    fn emits_penthouse_and_tank_above_flat_roof() {
        let rec = BuildingRecord {
            id: "prewar-flat".to_string(),
            parent_id: None,
            is_part: false,
            has_parts: false,
            tier: SourceTier::Tier1MunicipalLod2,
            source: "test".to_string(),
            footprint: FootprintPolygon {
                exterior: vec![
                    LonLat {
                        lon: -73.9900,
                        lat: 40.7400,
                    },
                    LonLat {
                        lon: -73.9896,
                        lat: 40.7400,
                    },
                    LonLat {
                        lon: -73.9896,
                        lat: 40.7404,
                    },
                    LonLat {
                        lon: -73.9900,
                        lat: 40.7404,
                    },
                ],
                interiors: Vec::new(),
            },
            height_m: 48.0,
            min_height_m: 0.0,
            ground_elev_m: 10.0,
            skirt_depth_m: 2.0,
            num_floors: Some(14),
            floor_height_m: 3.4,
            roof_shape: RoofShape::Flat,
            roof_height_m: 0.0,
            roof_direction_deg: None,
            roof_rgb: [130, 125, 120],
            facade_rgb: None,
            facade_style_id: FACADE_STYLE_RESIDENTIAL_BRICK,
            class: BuildingClass::Residential,
            explicit_lod2: None,
        };
        let mut mesh = BuildingMesh::default();
        append_rooftop_superstructures(&rec, (-73.9898, 40.7402, 0.0), 58.0, None, 1, &mut mesh);
        assert!(!mesh.positions.is_empty());
        let max_y = mesh.positions.iter().map(|p| p[1]).fold(0.0_f32, f32::max);
        assert!(
            max_y > 61.0,
            "expected penthouse above 58m roof, got {max_y}"
        );
    }
}
