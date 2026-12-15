//! Procedural 3D rooftop superstructures: mechanical penthouses and HVAC chillers everywhere,
//! plus timber water tanks where that building tradition exists (North American cities).

use earth3d_core::{
    BuildingRecord, FACADE_STYLE_COMMERCIAL_GLASS, FACADE_STYLE_LANDMARK_STONE,
    FACADE_STYLE_RESIDENTIAL_BRICK, RoofShape, style::RegionArchetype,
};
use glam::Vec3;

mod support;
use support::Deck;

use crate::bridge_mesh::towers::push_oriented_box;
use crate::mesh::BuildingMesh;

/// Appends equipment supported by a tall flat roof. For surveyed buildings
/// the feature's triangles must already be at the end of the mesh.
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
    let Some(deck) = Deck::new(rec, origin, flat_top_y, feature_id, mesh) else {
        return;
    };
    let [cx, cz] = center_xz.unwrap_or(deck.center);
    let [span_x, span_z] = deck.span;
    let flat_top_y = deck.base_y;
    let min_span = span_x.min(span_z);
    if min_span < 16.5 {
        return;
    }
    // A feature's tile-local index varies with batching and zoom.
    let seed = hash_id(&rec.id);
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

    let cap = rec.height_m >= 65.0;
    let margin = if cap { 0.35 } else { 0.0 };
    let main_size = [pw + margin, pd + margin];
    let main = deck.offset([cx, cz], [ox, oz], main_size);
    if let Some([ox, oz]) = main {
        append_penthouse_and_cap(
            cx + ox,
            flat_top_y,
            cz + oz,
            pw,
            ph,
            pd,
            wall_rgb,
            cap,
            feature_id,
            mesh,
        );
    }
    if min_span >= 18.0 {
        append_secondary(
            &deck,
            [cx, cz],
            main.unwrap_or([ox, oz]),
            main.map(|_| main_size),
            water_tank_allowed(rec, seed),
            feature_id,
            mesh,
        );
    }
}

fn append_secondary(
    deck: &Deck,
    [cx, cz]: [f32; 2],
    [ox, oz]: [f32; 2],
    main: Option<[f32; 2]>,
    tank: bool,
    feature_id: u32,
    mesh: &mut BuildingMesh,
) {
    let flat_top_y = deck.base_y;
    let size = if tank { [2.9, 2.9] } else { [3.4, 2.4] };
    // Leave room between the two housings even on a narrow roof.
    let shift = |delta: f32, width: f32, other: f32| {
        let gap = if main.is_some() {
            (width + other) * 0.5 + 0.25
        } else {
            0.0
        };
        delta - delta.signum() * (delta.abs() * 2.25).max(gap)
    };
    let main_size = main.unwrap_or_default();
    let dx = shift(ox, main_size[0], size[0]);
    let dz = shift(oz, main_size[1], size[1]);
    let (x, z) = (cx + dx, cz + dz);
    if !deck.supports([x, z], size) {
        return;
    }
    if tank {
        append_water_tank(x, flat_top_y, z, feature_id, mesh);
    } else {
        push_oriented_box(
            mesh,
            Vec3::new(x, flat_top_y + 1.1, z),
            Vec3::X,
            Vec3::Y,
            Vec3::Z,
            size[0],
            2.2,
            size[1],
            [122, 128, 134, 4],
            feature_id,
        );
    }
}

/// Rooftop timber water tanks are a North American urban tradition (gravity-fed supply on
/// masonry mid-rises); elsewhere the same roofs get HVAC equipment instead.
fn water_tank_allowed(rec: &BuildingRecord, seed: u32) -> bool {
    let in_tank_region = rec.footprint.centroid().is_some_and(|c| {
        RegionArchetype::from_lon_lat(c.lon, c.lat) == RegionArchetype::NorthAmericaUrban
    });
    in_tank_region
        && (rec.facade_style_id == FACADE_STYLE_RESIDENTIAL_BRICK
            || rec.facade_style_id == FACADE_STYLE_LANDMARK_STONE)
        && rec.height_m <= 105.0
        && seed.is_multiple_of(3)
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

fn hash_id(id: &str) -> u32 {
    let mut h = 2_166_136_261_u32;
    for &b in id.as_bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16_777_619);
    }
    h
}

#[cfg(test)]
mod tests;
