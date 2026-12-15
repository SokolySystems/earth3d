//! Region-agnostic browser viewer hints (`manifest.json` → `viewer`): origin, terrain extent,
//! imagery layers and camera presets.

mod presets;

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::building::{BuildingRecord, GeoBbox, LonLat};
use crate::coverage::{ImageryScope, imagery_sources_for_bbox};
use crate::water::WaterPolygon;

pub use presets::auto_camera_presets;

/// One XYZ imagery layer for the viewer's ground texture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageryLayer {
    /// Stable identifier.
    pub id: String,
    /// Tile URL with `{z}`, `{x}`, `{y}` placeholders.
    pub url_template: String,
    /// Lowest served zoom.
    pub min_zoom: u8,
    /// Highest served zoom.
    pub max_zoom: u8,
    /// Coverage `[w, s, e, n]`, or `null` when global.
    pub bounds: Option<[f64; 4]>,
    /// Required attribution text.
    pub attribution: String,
}

fn unit_error_scale() -> f64 {
    1.0
}

/// One mirrored city-model layer the viewer draws in place of generated geometry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CityModelLayerHint {
    /// Registry id of the city model.
    pub source: String,
    /// What the layer shows (`buildings`, `bridges`, `trees`, `ground`, `mesh`).
    pub role: String,
    /// `mirror` when the tiles are published with the region, `upstream` when the tileset
    /// only indexes tiles on the publisher's server, `rehost` when it indexes the store's own
    /// copy of the publisher's tiles over `bounds`.
    pub delivery: String,
    /// Path of the layer's `tileset.json`, relative to the manifest.
    pub tileset: String,
    /// The publisher's own tileset the layer was taken from.
    pub upstream: String,
    /// Region the layer is limited to, `[w, s, e, n]`.
    pub bounds: [f64; 4],
    /// Divisor of the viewer's screen-error budget for this layer; above 1 where the
    /// publisher's stated geometric errors understate how coarse its tiles look.
    #[serde(default = "unit_error_scale")]
    pub error_scale: f64,
    /// Required attribution text.
    pub attribution: String,
    /// Terms the owner publishes the model under.
    pub license: String,
    /// Content tiles over the region.
    pub tile_count: usize,
    /// Bytes published with the region for the layer.
    pub size_bytes: u64,
    /// Lowest and highest height of the layer over the region, where it was measured. The
    /// viewer bounds tile volumes with it, because publishers' own can be kilometres off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_range_m: Option<[f64; 2]>,
    /// The build retains a compatible generated scene. Only visible mesh geometry
    /// may replace it. Absent on packages that require the mesh as their sole ground.
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub generated_fallback: bool,
}

/// Named camera viewpoint; `target` and `camera` are `[lon, lat, height_m]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraPreset {
    /// URL-safe identifier (`?view=<id>`).
    pub id: String,
    /// Display label.
    pub label: String,
    /// Look-at point `[lon, lat, h_m]`.
    pub target: [f64; 3],
    /// Eye position `[lon, lat, h_m]`.
    pub camera: [f64; 3],
}

/// Everything a generic viewer needs to frame a region without hard-coded city constants.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewerHints {
    /// Scene ENU origin `[lon, lat]`.
    pub origin: [f64; 2],
    /// Terrain / ground extent `[w, s, e, n]` (build bounds padded so the horizon is not bare).
    pub terrain_bounds: [f64; 4],
    /// Imagery layers ordered base → detail; empty means draw a procedural ground.
    pub imagery: Vec<ImageryLayer>,
    /// Camera presets; the first is the default view.
    pub presets: Vec<CameraPreset>,
    /// Mirrored city-model layers; empty where no published model is used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub city_model: Vec<CityModelLayerHint>,
}

/// Fraction of the build span added on each side of the terrain extent.
const TERRAIN_PAD_FRACTION: f64 = 0.25;

/// Pads `bbox` by a quarter of its span per side, clamped to Web Mercator.
#[must_use]
pub fn padded_terrain_bounds(bbox: GeoBbox) -> [f64; 4] {
    let dx = (bbox.max_lon - bbox.min_lon) * TERRAIN_PAD_FRACTION;
    let dy = (bbox.max_lat - bbox.min_lat) * TERRAIN_PAD_FRACTION;
    [
        (bbox.min_lon - dx).max(-180.0),
        (bbox.min_lat - dy).max(-85.0),
        (bbox.max_lon + dx).min(180.0),
        (bbox.max_lat + dy).min(85.0),
    ]
}

/// Imagery layers registered for `bbox`, base → detail.
#[must_use]
pub fn imagery_layers_for_bbox(bbox: GeoBbox) -> Vec<ImageryLayer> {
    imagery_sources_for_bbox(&bbox)
        .into_iter()
        .map(|src| ImageryLayer {
            id: src.id.to_string(),
            url_template: src.url_template.to_string(),
            min_zoom: src.min_zoom,
            max_zoom: src.max_zoom,
            bounds: match src.scope {
                ImageryScope::Global => None,
                ImageryScope::Country(_) | ImageryScope::Region(..) => src
                    .coverage_for(&bbox)
                    .map(|c| [c.min_lon, c.min_lat, c.max_lon, c.max_lat]),
            },
            attribution: src.attribution.to_string(),
        })
        .collect()
}

/// A named linear landmark (e.g. a bridge) that presets may frame.
#[derive(Clone, Debug, PartialEq)]
pub struct LandmarkLine {
    /// Display name from the source data, if any.
    pub name: Option<String>,
    /// Centreline.
    pub points: Vec<LonLat>,
}

/// Non-building features presets may frame; every field may be empty.
#[derive(Clone, Copy, Debug, Default)]
pub struct PresetFeatures<'a> {
    /// Bridge centrelines (pieces sharing a name are treated as one bridge).
    pub bridges: &'a [LandmarkLine],
    /// Water bodies; the largest one inside the region gets a waterfront view.
    pub waters: &'a [WaterPolygon],
    /// Drivable street centrelines for the street-level view.
    pub streets: &'a [StreetLine],
}

/// A street centreline offered to the street-level preset.
#[derive(Clone, Debug, PartialEq)]
pub struct StreetLine {
    /// Arterial-class street (preferred over local streets).
    pub major: bool,
    /// Centreline; segments split at intersections are chained back together by direction.
    pub points: Vec<LonLat>,
}

/// Builds [`ViewerHints`] for any region by one data-driven rule set.
#[must_use]
pub fn build_viewer_hints(
    bbox: GeoBbox,
    buildings: &[BuildingRecord],
    features: PresetFeatures<'_>,
) -> ViewerHints {
    let c = bbox.center();
    ViewerHints {
        origin: [c.lon, c.lat],
        terrain_bounds: padded_terrain_bounds(bbox),
        imagery: imagery_layers_for_bbox(bbox),
        presets: auto_camera_presets(bbox, buildings, features),
        city_model: Vec::new(),
    }
}

#[cfg(test)]
mod tests;
