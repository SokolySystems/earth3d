//! OGC 3D Tiles 1.1 `tileset.json` schema definitions.

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

/// OGC 3D Tiles 1.1 `tileset.json` root document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TilesetJson {
    /// Asset metadata block.
    pub asset: TilesetAsset,
    /// Root geometric error in meters.
    pub geometric_error: f64,
    /// Root tile hierarchy node.
    pub root: TilesetTile,
}

/// 3D Tiles asset header (`version: "1.1"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TilesetAsset {
    /// 3D Tiles specification version (`"1.1"`).
    pub version: String,
    /// Producer string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tileset_version: Option<String>,
    /// Axis the glTF models of 3D Tiles 1.0 content point up along (`"X"`, `"Y"` or `"Z"`);
    /// absent means glTF's own `"Y"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gltf_up_axis: Option<String>,
}

/// 3D Tiles bounding volume (`region: [west, south, east, north, min_h, max_h]` in radians/meters).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoundingVolume {
    /// WGS84 region `[west_rad, south_rad, east_rad, north_rad, min_height_m, max_height_m]`.
    pub region: [f64; 6],
}

/// Content reference pointing to a `.glb` payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TileContent {
    /// Relative URI to `.glb` payload.
    pub uri: String,
}

/// One node in the 3D Tiles spatial hierarchy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TilesetTile {
    /// Tile bounding volume.
    pub bounding_volume: BoundingVolume,
    /// Screen-space geometric error threshold in meters.
    pub geometric_error: f64,
    /// Refinement mode (`"REPLACE"` or `"ADD"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refine: Option<String>,
    /// Column-major 4x4 ENU-to-ECEF transform matrix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<[f64; 16]>,
    /// Leaf `.glb` payload reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<TileContent>,
    /// Child tile nodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<TilesetTile>,
}
