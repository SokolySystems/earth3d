//! Typed error enums for `earth3d-pack`.

use std::path::PathBuf;

use thiserror::Error;

/// Errors returned while compiling `PMTiles`, `OGC 3D Tiles` `.glb`/`.3tz`, or ML exports.
#[derive(Debug, Error)]
pub enum PackError {
    /// Filesystem I/O failure.
    #[error("I/O failed at {path}: {source}")]
    Io {
        /// Output path.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// `PMTiles` archive writer failure.
    #[error("PMTiles writer failed at {path}: {reason}")]
    Pmtiles {
        /// Output path.
        path: PathBuf,
        /// Explanation.
        reason: String,
    },
    /// A vector or mesh payload could not be compressed.
    #[error("gzip failed for tile z{zoom}/{x}/{y}: {source}")]
    TileCompression {
        /// Zoom level.
        zoom: u8,
        /// Tile column.
        x: u32,
        /// Tile row.
        y: u32,
        /// Underlying encoder error.
        #[source]
        source: std::io::Error,
    },
    /// Invalid tile coordinate.
    #[error("invalid tile coordinate z{zoom}/{x}/{y}")]
    Coordinate {
        /// Zoom level.
        zoom: u8,
        /// Tile X.
        x: u32,
        /// Tile Y.
        y: u32,
    },
    /// ZIP / `.3tz` packaging error.
    #[error(".3tz archive error at {path}: {reason}")]
    Zip {
        /// Output path.
        path: PathBuf,
        /// Underlying ZIP error.
        reason: String,
    },
    /// A tile of building meshes could not be encoded.
    #[error("mesh tile {x}/{y} could not be encoded: {reason}")]
    MeshTile {
        /// Tile column.
        x: u32,
        /// Tile row.
        y: u32,
        /// Explanation.
        reason: String,
    },
    /// Refinement must stay inside the grid resolution supported by world units.
    #[error("mesh zoom ceiling {ceiling} must be between {start} and 24")]
    MeshZoom {
        /// Finest requested base zoom.
        start: u8,
        /// Refinement ceiling.
        ceiling: u8,
    },
    /// A finer level omitted an existing mesh.
    #[error("mesh {id} missing at zoom {zoom}")]
    MeshCoverage {
        /// Incomplete zoom.
        zoom: u8,
        /// Missing feature.
        id: u64,
    },
    /// A tile still exceeds its budget at the refinement ceiling.
    #[error(
        "mesh tile {zoom}/{x}/{y} has {gzip} gzip bytes, {raw} MLT bytes, {triangles} triangles, exceeds {limit:?}"
    )]
    MeshBudget {
        /// Finest zoom.
        zoom: u8,
        /// Column.
        x: u32,
        /// Row.
        y: u32,
        /// Compressed length.
        gzip: usize,
        /// Inflated length.
        raw: usize,
        /// Mesh triangles.
        triangles: usize,
        /// Requested limits.
        limit: crate::mesh_tiles::MeshTileBudget,
    },
    /// JSON serialization error.
    #[error("JSON serialization failed: {0}")]
    Json(String),
    /// Empty mesh or geometry overflow during `.glb` compilation.
    #[error("GLB encode error: {0}")]
    Glb(String),
}
