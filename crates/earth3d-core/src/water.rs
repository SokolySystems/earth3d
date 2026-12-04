//! Global vector water-body types (`no_std` + `alloc`) for rivers, harbors, lakes, and canals.

use alloc::string::String;
use serde::{Deserialize, Serialize};

use crate::building::FootprintPolygon;

/// Classification of an open-data vector water polygon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaterClass {
    /// Open sea, bay, harbor, or tidal estuary.
    Ocean,
    /// Tidal or inland river / stream channel.
    River,
    /// Inland lake, reservoir, or basin.
    Lake,
    /// Artificial canal, slip, or shipping channel.
    Canal,
    /// Small park pond or reflecting pool.
    Pond,
}

impl WaterClass {
    /// Parses an Overture/OSM `subtype` or `class` string into [`WaterClass`].
    #[must_use]
    pub fn from_tags(subtype: Option<&str>, class: Option<&str>) -> Self {
        for raw in [class, subtype].into_iter().flatten() {
            let lower = raw.to_ascii_lowercase();
            if matches!(lower.as_str(), "ocean" | "sea" | "bay" | "strait" | "sound") {
                return Self::Ocean;
            }
            if matches!(lower.as_str(), "river" | "stream" | "tidal_channel") {
                return Self::River;
            }
            if matches!(lower.as_str(), "canal" | "drain" | "ditch") {
                return Self::Canal;
            }
            if matches!(lower.as_str(), "pond" | "basin" | "fountain" | "pool") {
                return Self::Pond;
            }
            if matches!(lower.as_str(), "lake" | "reservoir" | "lagoon") {
                return Self::Lake;
            }
        }
        Self::River
    }
}

/// Polygonal water body in WGS84 with optional interior island/pier holes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaterPolygon {
    /// Upstream feature identifier.
    pub id: String,
    /// Water classification.
    pub class: WaterClass,
    /// Whether the water body is saltwater / tidal harbor.
    pub is_salt: bool,
    /// Surface elevation in meters above WGS84/NAVD88 datum (`0.0` for sea-level waterways).
    pub elev_m: f32,
    /// Exterior & interior island/pier cutout rings.
    pub polygon: FootprintPolygon,
}
