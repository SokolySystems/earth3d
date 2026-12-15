//! The `buildings` MVT layer: footprints with extrusion and appearance attributes.

use earth3d_core::BuildingRecord;

use super::project::{MercBox, clip_polygon_to_tile, project_ring};
use crate::mvt::{AttributeValue, EncodedFeature, FeatureGeometry};

pub(super) struct ProjectedBuilding<'a> {
    pub rec: &'a BuildingRecord,
    pub bbox: MercBox,
    feat_id: u64,
    exterior: Vec<[f64; 2]>,
    interiors: Vec<Vec<[f64; 2]>>,
}

impl ProjectedBuilding<'_> {
    /// The part of the footprint inside tile `(zoom, x, y)`, if any.
    pub(super) fn encode_for_tile(&self, tile: (u8, u32, u32)) -> Option<EncodedFeature> {
        let clipped = clip_polygon_to_tile(&self.exterior, &self.interiors, tile);
        (!clipped.is_empty()).then(|| EncodedFeature {
            id: self.feat_id,
            attributes: building_attributes(self.rec),
            geometry: FeatureGeometry::Polygons(clipped),
        })
    }
}

/// Shortest building written at `zoom`, so low zooms carry only the skyline.
pub(super) fn zoom_min_height(zoom: u8, max_zoom: u8) -> f32 {
    if zoom >= max_zoom.saturating_sub(2) {
        0.0
    } else if zoom == max_zoom.saturating_sub(3) {
        15.0
    } else if zoom == max_zoom.saturating_sub(4) {
        35.0
    } else {
        70.0
    }
}

fn building_attributes(rec: &BuildingRecord) -> Vec<(String, AttributeValue)> {
    let roof_hex = format!(
        "#{:02x}{:02x}{:02x}",
        rec.roof_rgb[0], rec.roof_rgb[1], rec.roof_rgb[2]
    );
    let f_rgb = rec
        .facade_rgb
        .unwrap_or_else(|| earth3d_core::style::default_facade_rgb(rec.facade_style_id));
    let facade_hex = format!("#{:02x}{:02x}{:02x}", f_rgb[0], f_rgb[1], f_rgb[2]);
    let s = |k: &str, v: String| (k.to_string(), AttributeValue::String(v));
    let f = |k: &str, v: f32| (k.to_string(), AttributeValue::Double(f64::from(v)));
    let i = |k: &str, v: i64| (k.to_string(), AttributeValue::Int(v));
    vec![
        s("id", rec.id.clone()),
        i("tier", i64::from(rec.tier as u8)),
        f("height", rec.height_m),
        f("min_height", rec.min_height_m),
        f("base_elev", rec.ground_elev_m),
        f("skirt_m", rec.skirt_depth_m),
        s("roof_shape", rec.roof_shape.as_tag().to_string()),
        f("roof_height", rec.roof_height_m),
        s("roof_rgb", roof_hex),
        s("facade_rgb", facade_hex),
        s("window_v1", crate::windows::profile(rec)),
        i("style_id", i64::from(rec.facade_style_id)),
        f("floor_h", rec.floor_height_m),
        s("class", rec.class.as_tag().to_string()),
    ]
}

pub(super) fn project_building(
    rec: &BuildingRecord,
    feat_id: u64,
) -> Option<ProjectedBuilding<'_>> {
    let exterior = project_ring(&rec.footprint.exterior);
    if exterior.len() < 3 {
        return None;
    }
    let bbox = MercBox::of(&exterior)?;
    let interiors = rec
        .footprint
        .interiors
        .iter()
        .map(|h| project_ring(h))
        .filter(|h| h.len() >= 3)
        .collect();
    Some(ProjectedBuilding {
        rec,
        bbox,
        feat_id,
        exterior,
        interiors,
    })
}
