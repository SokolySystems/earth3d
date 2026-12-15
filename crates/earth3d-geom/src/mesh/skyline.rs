//! Ramer–Douglas–Peucker runs in metres relative to the same anchor as the
//! detailed mesh. Keep shared boundaries, courtyards and special roofs intact.
use super::*;
use geo::{Area, LineString, Polygon, Simplify, Validation};

pub(super) fn simplify(record: &BuildingRecord, ring: &mut Vec<[f32; 2]>) {
    if ring.len() <= 4
        || ring.len() > 2048
        || matches!(
            record.class,
            earth3d_core::BuildingClass::Landmark | earth3d_core::BuildingClass::Airport
        )
        || record.is_part
        || record.has_parts
        || record.roof_shape != RoofShape::Flat
        || !record.footprint.interiors.is_empty()
        || record.facade_style_id == FACADE_STYLE_LANDMARK_STONE
    {
        return;
    }
    let outline = LineString::from_iter(ring.iter().copied());
    let original = Polygon::new(outline, Vec::new());
    let reduced = original.simplify(1.0);
    let vertices = &reduced.exterior().0;
    let area = original.signed_area();
    if !area.is_finite()
        || area == 0.0
        || vertices.len() < 5
        || vertices.len() > ring.len()
        || vertices.first() != original.exterior().0.first()
        || (reduced.signed_area() - area).abs() > area.abs() * 0.05
        || !reduced.is_valid()
    {
        return;
    }
    *ring = vertices
        .iter()
        .take(vertices.len() - 1)
        .map(|p| [p.x, p.y])
        .collect();
}
