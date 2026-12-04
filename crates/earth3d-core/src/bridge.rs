//! Structural 3D bridge specification (`no_std` + `alloc`) across multiple architectural typologies.

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::building::{GeoBbox, LonLat};

/// Structural bridge typology rendered in OGC 3D Tiles and `PMTiles` metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeStyle {
    /// Gothic stone arched-tower suspension span with diagonal stays (e.g. Brooklyn Bridge).
    #[serde(alias = "suspension")]
    GothicSuspension,
    /// Beaux-Arts steel 4-column arched portal suspension span (e.g. Manhattan Bridge).
    BeauxArtsSuspension,
    /// Open-lattice X-braced steel suspension span (e.g. Williamsburg & George Washington Bridges).
    LatticeSuspension,
    /// Multi-span cantilever through-truss with curved upper chords (e.g. Queensboro Bridge).
    CantileverTruss,
    /// Parabolic steel or stone under-deck arch span (e.g. High Bridge / Washington Bridge).
    #[serde(alias = "arch")]
    SteelArch,
    /// Pylon span with radial stayed cables supporting the deck.
    CableStayed,
    /// Elevated highway or rail viaduct supported by rhythmic concrete/steel piers.
    Viaduct,
}

/// Primary architectural surface material for a bridge's towers, trusses, and abutments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeMaterial {
    /// Warm granite / Gothic stone masonry (e.g. Brooklyn Bridge).
    GothicStone,
    /// Painted structural steelwork (e.g. Manhattan, Queensboro, GWB).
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
    /// Exact tower center coordinates along the bridge axis (optional; falls back to `tower_fractions`).
    #[serde(default)]
    pub tower_coords: Vec<LonLat>,
    /// Shore anchorage coordinates at each end (optional).
    #[serde(default)]
    pub anchorage_coords: Vec<LonLat>,
    /// Total roadway/walkway deck width in meters.
    pub deck_width_m: f32,
    /// Structural girder/truss depth in meters.
    pub deck_thickness_m: f32,
    /// Mid-span navigation clearance height (roadway elevation) in meters above datum.
    pub deck_clearance_m: f32,
    /// Approach abutment deck elevation in meters above datum.
    pub approach_elev_m: f32,
    /// Number of vertical roadway decks (`1` or `2`).
    #[serde(default = "default_deck_levels")]
    pub deck_levels: u8,
    /// Whether an elevated timber/pedestrian promenade runs down the deck centerline.
    #[serde(default)]
    pub has_central_promenade: bool,
    /// Number of parallel main suspension cables (`2` or `4`).
    #[serde(default = "default_cable_count")]
    pub cable_count: u8,
    /// Normalized distances along `centerline` (`0.0..=1.0`) where main towers sit (fallback).
    pub tower_fractions: Vec<f32>,
    /// Peak height of main towers in meters above datum.
    pub tower_height_m: f32,
    /// Transverse width of each tower across the deck in meters.
    pub tower_width_m: f32,
    /// Minimum mid-span elevation of main suspension cables in meters above datum.
    pub cable_sag_m: f32,
    /// Optional explicit `[R, G, B]` accent tint overriding material default.
    #[serde(default)]
    pub structure_rgb_override: Option<[u8; 3]>,
}

const fn default_deck_levels() -> u8 {
    1
}

const fn default_cable_count() -> u8 {
    4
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
        if let Some(rgb) = self.structure_rgb_override {
            return rgb;
        }
        match self.material {
            BridgeMaterial::GothicStone => [150, 138, 120],
            BridgeMaterial::PaintedSteel => [102, 120, 136],
            BridgeMaterial::Concrete => [144, 142, 136],
        }
    }
}
