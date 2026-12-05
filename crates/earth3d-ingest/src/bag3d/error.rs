//! Typed failures of the 3DBAG source.

use earth3d_core::GeoBbox;
use thiserror::Error;

use crate::error::IngestError;

/// Errors returned while resolving, downloading, or decoding 3DBAG tiles.
#[derive(Debug, Error)]
pub enum Bag3dError {
    /// No 3DBAG tile overlaps the requested area, e.g. because it is outside the Netherlands.
    #[error(
        "no 3DBAG tile covers bbox {},{},{},{}; 3DBAG only covers the Netherlands",
        .bbox.min_lon, .bbox.min_lat, .bbox.max_lon, .bbox.max_lat
    )]
    NoTiles {
        /// Requested WGS84 area.
        bbox: GeoBbox,
    },
    /// The tile index is not the FlatGeobuf layout this reader understands.
    #[error("unsupported 3DBAG tile index {url}: {reason}")]
    Index {
        /// Index URL.
        url: String,
        /// What was malformed.
        reason: String,
    },
    /// A downloaded tile does not match the checksum published in the index.
    #[error("3DBAG tile {tile_id} failed sha256 verification: expected {expected}, got {actual}")]
    Checksum {
        /// Tile identifier, e.g. `9/312/516`.
        tile_id: String,
        /// Digest from the index.
        expected: String,
        /// Digest of the downloaded bytes.
        actual: String,
    },
    /// A tile could not be decompressed.
    #[error("3DBAG tile {tile_id} is not valid gzip: {source}")]
    Gunzip {
        /// Tile identifier.
        tile_id: String,
        /// Decoder error.
        #[source]
        source: std::io::Error,
    },
    /// Download or CityJSON decoding failure.
    #[error(transparent)]
    Ingest(#[from] IngestError),
}
