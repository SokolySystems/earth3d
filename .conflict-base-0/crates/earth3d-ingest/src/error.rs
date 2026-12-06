//! Typed error enums for `earth3d-ingest`.

use std::path::PathBuf;

use thiserror::Error;

/// Errors returned while fetching, caching, or parsing upstream open geospatial datasets.
#[derive(Debug, Error)]
pub enum IngestError {
    /// Filesystem I/O failure.
    #[error("I/O failed at {}: {source}", path.display())]
    Io {
        /// Path involved in the failing operation.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// HTTP request failure.
    #[error("HTTP request failed for {url}: {reason}")]
    Http {
        /// Target URL.
        url: String,
        /// Transport or HTTP status reason.
        reason: String,
    },
    /// JSON parsing or serialization error.
    #[error("JSON parse error in {context}: {reason}")]
    Json {
        /// Logical context or source URL.
        context: String,
        /// Underlying error string.
        reason: String,
    },
    /// WKB / EWKB binary geometry decoding error.
    #[error("invalid WKB geometry: {0}")]
    Wkb(String),
    /// Parquet or Arrow decoding failure.
    #[error("Parquet read error for {source_url}: {reason}")]
    Parquet {
        /// Parquet source URL or path.
        source_url: String,
        /// Underlying Parquet/Arrow error message.
        reason: String,
    },
    /// Raster image decoding failure.
    #[error("raster decode error for {url}: {reason}")]
    Raster {
        /// Raster tile URL.
        url: String,
        /// Image decoder error.
        reason: String,
    },
    /// XML / CityGML parsing failure.
    #[error("CityGML parse error: {0}")]
    CityGml(String),
    /// OSM PBF parsing failure.
    #[error("OSM PBF parse error: {0}")]
    OsmPbf(String),
}
