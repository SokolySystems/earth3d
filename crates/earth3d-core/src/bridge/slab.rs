//! Deck slab of a crossing, shaped by the road pieces it carries rather than by one axis.

use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::building::LonLat;

/// One carried centreline with the deck surface and the terrain under each vertex.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlabLine {
    /// Centreline vertices of the carried way.
    pub points: Vec<LonLat>,
    /// Deck surface elevation in metres per vertex; the way's ribbon rides on it.
    pub surface_m: Vec<f32>,
    /// Terrain elevation in metres per vertex.
    pub ground_m: Vec<f32>,
    /// Half the paved width of the carried way in metres.
    pub half_width_m: f32,
}

/// Where a carried way leaves the deck for the bank or for another structure.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlabMouth {
    /// End of the carried centreline.
    pub at: LonLat,
    /// Radius in metres around it kept free of parapets.
    pub radius_m: f32,
}

/// Footprint and surface of a deck carrying several ways over one obstacle: the slab covers the
/// ways and the gaps between them, and only its outer boundary faces a drop.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeckSlab {
    /// Carried ways.
    pub lines: Vec<SlabLine>,
    /// Ends where traffic enters or leaves the deck.
    #[serde(default)]
    pub mouths: Vec<SlabMouth>,
    /// Outlines of neighbouring structure decks the slab butts against instead of overlapping.
    #[serde(default)]
    pub abutting: Vec<Vec<LonLat>>,
}
