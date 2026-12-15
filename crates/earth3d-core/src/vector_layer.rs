//! Machine-readable description of the vector tile layers a pack carries, so any engine can
//! discover layer names and attributes from `manifest.json` (the `PMTiles` metadata carries the
//! same list in `TileJSON` `vector_layers` form).

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

/// Geometry type of every feature in a vector layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VectorGeometry {
    /// Point features.
    Point,
    /// Line-string features.
    Line,
    /// Polygon features.
    Polygon,
}

/// Value type of a vector layer attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VectorFieldType {
    /// UTF-8 string.
    String,
    /// Integer or floating-point number.
    Number,
    /// Boolean flag.
    Boolean,
}

impl VectorFieldType {
    /// `TileJSON` `vector_layers[].fields` type name.
    #[must_use]
    pub const fn tilejson_name(self) -> &'static str {
        match self {
            Self::String => "String",
            Self::Number => "Number",
            Self::Boolean => "Boolean",
        }
    }
}

/// One attribute carried by the features of a vector layer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VectorField {
    /// Attribute key.
    pub name: String,
    /// Value type.
    #[serde(rename = "type")]
    pub kind: VectorFieldType,
    /// Meaning and unit of the value.
    pub description: String,
}

/// One vector tile layer of a pack.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VectorLayerInfo {
    /// MVT layer name (`source-layer` in a style).
    pub id: String,
    /// What the features are.
    pub description: String,
    /// Geometry type of the features.
    pub geometry: VectorGeometry,
    /// Lowest zoom with features of this layer.
    pub minzoom: u8,
    /// Highest zoom with features of this layer.
    pub maxzoom: u8,
    /// Source features written to the layer (before tiling).
    pub feature_count: usize,
    /// Attributes of the features.
    pub fields: Vec<VectorField>,
}

/// Summary of one populated XYZ level, computed before PMTiles compacts
/// repeated tiles into runs or splits the directory into leaves. Bounds are
/// inclusive and describe tile owners, not the region a user subscribed to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileLevelStats {
    /// XYZ zoom.
    pub zoom: u8,
    /// Westernmost tile column.
    pub min_x: u32,
    /// Northernmost tile row.
    pub min_y: u32,
    /// Easternmost tile column.
    pub max_x: u32,
    /// Southernmost tile row.
    pub max_y: u32,
    /// Largest compressed tile at this level, excluding directory bytes.
    pub max_tile_bytes: u64,
}

/// Signed two-level mesh profile. Each complete building belongs to the
/// child containing the encoded parent feature's bounding-box midpoint.
pub const SKYLINE_ENCODING: &str = "mlt-skyline-v2";
/// Parent level with continuous exterior walls and simplified roofs.
pub const SKYLINE_ZOOM: u8 = 15;
/// Complete children with independent skirts and rooftop equipment.
pub const DETAIL_ZOOM: u8 = 16;
/// Largest compressed payload in the two-level mesh profile.
pub const SKYLINE_MAX_BYTES: usize = 256 * 1024;
