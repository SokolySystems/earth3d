//! Typed error enums for `earth3d-publish`.

use std::path::PathBuf;

use thiserror::Error;

/// Errors returned while verifying manifests, computing IPFS CIDs, or uploading to R2/S3.
#[derive(Debug, Error)]
pub enum PublishError {
    /// The recipient revoked the current device download, including publisher fallback.
    #[error("device download cancelled")]
    DownloadCancelled,
    /// The publisher, release metadata or requested use violates the trust policy.
    #[error("release rejected: {0}")]
    Release(String),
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
    /// S3-compatible store or HTTP request failure, or a SigV4 signing error.
    #[error("store request error for {url}: {reason}")]
    R2 {
        /// Target S3/R2 URL.
        url: String,
        /// Failure reason.
        reason: String,
    },
    /// A publisher's file could not be copied into the store.
    #[error("copying {url} to {key} failed after {attempts} attempt(s): {reason}")]
    Rehost {
        /// Where the publisher serves the file.
        url: String,
        /// Key it was to be stored under.
        key: String,
        /// Attempts made.
        attempts: u32,
        /// Why the last attempt failed.
        reason: String,
    },
    /// A region list document that cannot be used.
    #[error("invalid region list {path}: {reason}")]
    RegionList {
        /// Region list path.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// A published catalog that cannot be used.
    #[error("unusable catalog at {url}: {reason}")]
    Catalog {
        /// Catalog URL or path.
        url: String,
        /// What is wrong with it.
        reason: String,
    },
}
