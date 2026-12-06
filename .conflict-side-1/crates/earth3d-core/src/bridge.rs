//! Structural 3D bridge specification (`no_std` + `alloc`) derived entirely from ingested features.

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::building::{GeoBbox, LonLat};

mod slab;

pub use slab::{DeckSlab, SlabLine, SlabMouth};

/// Structural bridge typology rendered in OGC 3D Tiles and `PMTiles` metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeStyle {
    /// Suspension span with pointed-arch masonry portal towers (stone material tag).
    MasonrySuspension,
    /// Suspension span with open X-braced steel portal towers (non-stone material tags).
    SteelSuspension,
    /// Through-truss deck with side trusses (`bridge:structure=truss`).
    Truss,
    /// Under-deck arch span (`bridge:structure=arch`).
    Arch,
    /// Pylon span with radial stayed cables supporting the deck.
    CableStayed,
    /// Girder deck on rhythmic piers (`bridge:structure=beam`, viaducts, overpasses).
    Beam,
}

/// Primary architectural surface material for a bridge's towers, trusses, and abutments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeMaterial {
    /// Stone masonry.
    Stone,
    /// Structural steel or other metal.
    Steel,
    /// Reinforced concrete deck, pylons, and piers.
    Concrete,
}

/// A second roadway level hung below the main deck inside the same towers, cables and trusses.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LowerDeck {
    /// OSM `layer` of the ways the level carries.
    #[serde(default)]
    pub layer: i32,
    /// Width of the lower roadway in meters.
    pub width_m: f32,
    /// Vertical distance from the main deck surface down to the lower deck surface in meters.
    pub drop_m: f32,
}

/// Structural parameters defining a navigable 3D bridge aligned in WGS84.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BridgeSpec {
    /// Stable identifier derived from the source feature id.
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
    /// OSM `layer` of the ways the main (top) deck carries.
    #[serde(default)]
    pub deck_layer: i32,
    /// Stacked lower roadways, nearest to the main deck first, when the carried ways sit on
    /// several levels along the same axis.
    #[serde(default)]
    pub lower_decks: Vec<LowerDeck>,
    /// `OpenStreetMap` ways the structure carries; their road ribbons are seated on its decks.
    #[serde(default)]
    pub carried_way_ids: Vec<i64>,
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
    /// Terrain elevations in meters at evenly spaced stations along the centerline, endpoints included.
    ///
    /// Non-empty selects the terrain-following generic deck path.
    #[serde(default)]
    pub ground_profile_m: Vec<f32>,
    /// Footprint and surface of a deck built from the ways it carries; `centerline` is then
    /// its longest carried way.
    #[serde(default)]
    pub slab: Option<DeckSlab>,
}

const fn default_deck_levels() -> u8 {
    1
}

const fn default_cable_count() -> u8 {
    4
}

impl BridgeSpec {
    /// Computes the WGS84 bounding box covering the bridge centerline and every way of its slab.
    #[must_use]
    pub fn bbox(&self) -> Option<GeoBbox> {
        let first = self.centerline.first()?;
        let (mut min_lon, mut max_lon) = (first.lon, first.lon);
        let (mut min_lat, mut max_lat) = (first.lat, first.lat);
        let carried = self
            .slab
            .iter()
            .flat_map(|s| &s.lines)
            .flat_map(|l| &l.points);
        for pt in self.centerline.iter().chain(carried) {
            min_lon = min_lon.min(pt.lon);
            max_lon = max_lon.max(pt.lon);
            min_lat = min_lat.min(pt.lat);
            max_lat = max_lat.max(pt.lat);
        }
        GeoBbox::new(min_lon, min_lat, max_lon, max_lat)
    }

    /// Terrain elevation in meters at normalized distance `frac` (`0.0..=1.0`) along the centerline.
    #[must_use]
    pub fn ground_at(&self, frac: f32) -> Option<f32> {
        let n = self.ground_profile_m.len();
        if n < 2 {
            return None;
        }
        let f = frac.clamp(0.0, 1.0) * ((n - 1) as f32);
        let i = (f as usize).min(n - 2);
        let t = f - (i as f32);
        let a = *self.ground_profile_m.get(i)?;
        let b = *self.ground_profile_m.get(i + 1)?;
        Some(a + (b - a) * t)
    }

    /// Distance in meters below the main deck surface of the deck carrying ways of OSM
    /// `layer` `level`: the deck with that layer, else the one nearest to it.
    #[must_use]
    pub fn deck_drop_for_level(&self, level: i32) -> f32 {
        let mut best = (self.deck_layer.abs_diff(level), 0.0);
        for deck in &self.lower_decks {
            let miss = deck.layer.abs_diff(level);
            if miss < best.0 {
                best = (miss, deck.drop_m);
            }
        }
        best.1
    }

    /// Returns an `[R, G, B]` tint for towers, trusses, and parapets from the material alone.
    #[must_use]
    pub const fn structure_rgb(&self) -> [u8; 3] {
        match self.material {
            BridgeMaterial::Stone => [138, 126, 108],
            BridgeMaterial::Steel => [84, 100, 116],
            BridgeMaterial::Concrete => [122, 120, 114],
        }
    }
}
