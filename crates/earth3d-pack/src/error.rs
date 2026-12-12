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
    /// JSON serialization error.
    #[error("JSON serialization failed: {0}")]
    Json(String),
    /// Empty mesh or geometry overflow during `.glb` compilation.
    #[error("GLB encode error: {0}")]
    Glb(String),
}
