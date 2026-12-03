//! Typed error enums for `earth3d-publish`.

use std::path::PathBuf;

use thiserror::Error;

/// Errors returned while verifying manifests, computing IPFS CIDs, or uploading to R2/S3.
#[derive(Debug, Error)]
pub enum PublishError {
    /// Filesystem I/O failure.
    #[error("I/O failed at {path}: {source}")]
    Io {
        /// File path.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// JSON parsing or serialization failure.
    #[error("JSON error: {0}")]
    Json(String),
    /// Manifest SHA-256 or size verification failure.
    #[error("integrity mismatch for {path}: {reason}")]
    Integrity {
        /// Artifact relative path.
        path: String,
        /// Mismatch details.
        reason: String,
    },
    /// IPFS CLI or gateway verification failure.
    #[error("IPFS publish error: {0}")]
    Ipfs(String),
    /// R2 / S3 HTTP upload or SigV4 signing error.
    #[error("R2 upload error for {url}: {reason}")]
    R2 {
        /// Target S3/R2 URL.
        url: String,
        /// Failure reason.
        reason: String,
    },
}
