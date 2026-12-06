//! Typed failures of mirroring a published city-model tileset.

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::error::IngestError;

/// Errors returned while walking, downloading, converting, or writing a city-model layer.
#[derive(Debug, Error)]
pub enum CityModelError {
    /// A tileset JSON document could not be read as a 3D Tiles tileset.
    #[error("unreadable 3D Tiles tileset {url}: {reason}")]
    Tileset {
        /// Tileset URL.
        url: String,
        /// What was malformed.
        reason: String,
    },
    /// The tileset uses a feature the mirror does not translate, so its output would be wrong.
    #[error("{url}: unsupported in a mirrored tileset: {feature}")]
    Unsupported {
        /// Tileset or content URL.
        url: String,
        /// The construct that is not translated.
        feature: String,
    },
    /// A tile payload is not the container its header claims.
    #[error("malformed tile content {url}: {reason}")]
    Content {
        /// Content URL.
        url: String,
        /// What was malformed.
        reason: String,
    },
    /// A mirrored file could not be written.
    #[error("writing mirrored city-model file {}: {source}", path.display())]
    Io {
        /// File or directory being written.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// The bounded download pool could not be started.
    #[error("starting {threads} city-model download threads: {reason}")]
    Pool {
        /// Threads requested.
        threads: usize,
        /// Pool builder failure.
        reason: String,
    },
    /// Download failure.
    #[error(transparent)]
    Ingest(#[from] IngestError),
}

impl CityModelError {
    pub(super) fn content(url: &str, reason: impl Into<String>) -> Self {
        Self::Content {
            url: url.to_string(),
            reason: reason.into(),
        }
    }

    pub(super) fn unsupported(url: &str, feature: impl Into<String>) -> Self {
        Self::Unsupported {
            url: url.to_string(),
            feature: feature.into(),
        }
    }
}

pub(super) fn io_error(path: &Path) -> impl FnOnce(std::io::Error) -> CityModelError {
    let path = path.to_path_buf();
    move |source| CityModelError::Io { path, source }
}

/// Empties the directory, so a rebuild never leaves (or publishes) tiles of an earlier run.
pub(super) fn reset_dir(dir: &Path) -> Result<(), CityModelError> {
    match std::fs::remove_dir_all(dir) {
        Err(source) if source.kind() != std::io::ErrorKind::NotFound => {
            return Err(io_error(dir)(source));
        }
        _ => {}
    }
    std::fs::create_dir_all(dir).map_err(io_error(dir))
}
