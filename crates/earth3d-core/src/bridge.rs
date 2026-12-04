//! Structural 3D bridge specification (`no_std` + `alloc`) for suspension, cable-stayed, arch, and viaduct spans.

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::building::{GeoBbox, LonLat};

/// Structural bridge typology rendered in OGC 3D Tiles and `PMTiles` metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeStyle {
    /// Twin-tower suspension span with parabolic main cables and vertical suspenders.
    Suspension,
    /// Pylon span with radial stayed cables supporting the deck.
    CableStayed,
    /// Steel or masonry arch span under the main deck.
    Arch,
    /// Elevated highway or rail viaduct supported by rhythmic concrete/steel piers.
    Viaduct,
}

/// Primary architectural surface material for a bridge's towers, trusses, and abutments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeMaterial {
    /// Warm granite / Gothic stone masonry (e.g. Brooklyn Bridge).
    GothicStone,
    /// Painted structural steelwork (e.g. Manhattan Bridge, Golden Gate).
    PaintedSteel,
    /// Reinforced concrete deck, pylons, and piers.
    Concrete,
}

/// Structural parameters defining a navigable 3D bridge aligned in WGS84.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BridgeSpec {
    /// Stable bridge identifier (e.g. `"nyc-brooklyn-bridge"`).
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Structural typology.
    pub style: BridgeStyle,
    /// Dominant structural material.
    pub material: BridgeMaterial,
    /// Ordered WGS84 centerline polyline from start abutment to end abutment.
    pub centerline: Vec<LonLat>,
    /// Total roadway/walkway deck width in meters.
    pub deck_width_m: f32,
    /// Structural girder/truss depth in meters.
    pub deck_thickness_m: f32,
    /// Mid-span navigation clearance height (roadway elevation) in meters above datum.
    pub deck_clearance_m: f32,
    /// Approach abutment deck elevation in meters above datum.
    pub approach_elev_m: f32,
    /// Normalized distances along `centerline` (`0.0..=1.0`) where main towers sit.
    pub tower_fractions: Vec<f32>,
    /// Peak height of main towers in meters above datum.
    pub tower_height_m: f32,
    /// Transverse width of each tower across the deck in meters.
    pub tower_width_m: f32,
    /// Minimum mid-span elevation of main suspension cables in meters above datum.
    pub cable_sag_m: f32,
}

impl BridgeSpec {
    /// Computes the WGS84 bounding box covering the bridge centerline.
    #[must_use]
    pub fn bbox(&self) -> Option<GeoBbox> {
        let first = self.centerline.first()?;
        let (mut min_lon, mut max_lon) = (first.lon, first.lon);
        let (mut min_lat, mut max_lat) = (first.lat, first.lat);
        for pt in &self.centerline {
            min_lon = min_lon.min(pt.lon);
            max_lon = max_lon.max(pt.lon);
            min_lat = min_lat.min(pt.lat);
            max_lat = max_lat.max(pt.lat);
        }
        GeoBbox::new(min_lon, min_lat, max_lon, max_lat)
    }

    /// Returns an `[R, G, B]` accent tint for the bridge's towers, trusses, and parapets.
    #[must_use]
    pub const fn structure_rgb(&self) -> [u8; 3] {
        match self.material {
            BridgeMaterial::GothicStone => [146, 136, 118],
            BridgeMaterial::PaintedSteel => [98, 116, 132],
            BridgeMaterial::Concrete => [140, 138, 132],
        }
    }
}
