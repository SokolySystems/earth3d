//! Inferred appearance only. Keep surveyed heights and counts untouched.
//! The window_v1 hex byte can be appended to facade_rgb in a MapLibre
//! expression. Only the opaque earth3d shader interprets it as material data.

use earth3d_core::{BuildingClass, BuildingRecord, style::*};

pub(crate) fn profile(rec: &BuildingRecord) -> String {
    format!("{:02x}", code(rec))
}

pub(crate) fn code(rec: &BuildingRecord) -> u8 {
    let usable = rec.height_m - rec.min_height_m - rec.roof_height_m;
    if !usable.is_finite() || usable < 2.5 {
        return 0;
    }
    let family = match rec.class {
        BuildingClass::Airport | BuildingClass::Outbuilding | BuildingClass::Industrial => {
            return 0;
        }
        BuildingClass::Residential => 0,
        BuildingClass::Commercial => 1,
        BuildingClass::Civic | BuildingClass::Landmark => 2,
        BuildingClass::Skyscraper | BuildingClass::Unknown => match rec.facade_style_id {
            FACADE_STYLE_RESIDENTIAL_BRICK | FACADE_STYLE_SUBURBAN_SIDING => 0,
            FACADE_STYLE_COMMERCIAL_GLASS => 1,
            FACADE_STYLE_LANDMARK_STONE => 2,
            FACADE_STYLE_INDUSTRIAL => return 0,
            _ => 3,
        },
    };
    // A parent floor count on a short stepped part is often implausible.
    let typical = if rec.floor_height_m.is_finite() && (2.5..=5.0).contains(&rec.floor_height_m) {
        rec.floor_height_m
    } else {
        3.3
    };
    let known = rec
        .num_floors
        .filter(|&n| n > 0)
        .map(|n| usable / f32::from(n))
        .filter(|h| (2.5..=5.0).contains(h));
    let height = known.unwrap_or_else(|| usable / (usable / typical).round().clamp(1.0, 256.0));
    let pitch = match height {
        h if h < 2.9 => 0,
        h if h < 3.2 => 1,
        h if h < 3.5 => 2,
        h if h < 3.9 => 3,
        _ => 4,
    };
    let hash = rec.id.bytes().fold(2_166_136_261_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16_777_619)
    });
    // Four material families, five storey pitches and twelve occupancy seeds.
    // Zero and opaque white (unannotated geometry) never emit.
    1 + family * 60 + pitch * 12 + (hash % 12) as u8
}
