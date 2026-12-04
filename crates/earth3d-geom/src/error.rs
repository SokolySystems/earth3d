//! Typed error enums for `earth3d-geom`.

use std::path::PathBuf;

use thiserror::Error;

/// Errors returned during geometry fusion, airport clearance, or external `roofer` orchestration.
#[derive(Debug, Error)]
pub enum GeomError {
    /// Filesystem I/O failure.
    #[error("I/O failed at {}: {source}", path.display())]
    Io {
        /// Path involved.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// JSON parsing error for exclusion zones or config.
    #[error("JSON parse error: {0}")]
    Json(String),
    /// External `roofer` CLI binary not found on PATH.
    #[error("TU Delft `roofer` CLI is not installed on PATH")]
    RooferUnavailable,
    /// External `roofer` CLI returned a non-zero exit status.
    #[error("`roofer` failed with status {code}: {stderr}")]
    RooferFailed {
        /// Process exit code.
        code: i32,
        /// Captured stderr text.
        stderr: String,
    },
    /// Underlying ingest error while loading `roofer` output.
    #[error(transparent)]
    Ingest(#[from] earth3d_ingest::IngestError),
}
