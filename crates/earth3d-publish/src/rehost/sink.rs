//! Where a copy is written: the store, or a directory laid out like the store's prefix, so
//! the whole path runs without credentials.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::rehost_headers;
use crate::error::PublishError;
use crate::r2::StoreClient;

/// A place objects are stored under `/`-separated keys. A key it lists holds a whole object:
/// a put that fails leaves nothing under the key.
pub trait ObjectSink: Sync {
    /// Keys already stored under `prefix`.
    ///
    /// # Errors
    ///
    /// Returns [`PublishError`] when the sink cannot be listed.
    fn list_blocking(&self, prefix: &str) -> Result<HashSet<String>, PublishError>;

    /// Stores `body` under `key`.
    ///
    /// # Errors
    ///
    /// Returns [`PublishError`] when the object cannot be stored.
    fn put_blocking(&self, key: &str, body: &[u8]) -> Result<(), PublishError>;
}

impl ObjectSink for StoreClient {
    fn list_blocking(&self, prefix: &str) -> Result<HashSet<String>, PublishError> {
        Ok(self
            .list_objects(prefix)?
            .into_iter()
            .map(|object| object.key)
            .collect())
    }

    fn put_blocking(&self, key: &str, body: &[u8]) -> Result<(), PublishError> {
        self.put_bytes_blocking(key, rehost_headers(key), body)
    }
}

/// Suffix of a file being written; such a file is not an object yet.
const PART_SUFFIX: &str = ".part";

/// A directory whose files are the objects, keyed by their path below it.
#[derive(Clone, Debug)]
pub struct DirectorySink {
    root: PathBuf,
}

impl DirectorySink {
    /// A sink writing below `root`, which need not exist yet.
    #[must_use]
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }
}

impl ObjectSink for DirectorySink {
    fn list_blocking(&self, prefix: &str) -> Result<HashSet<String>, PublishError> {
        let prefix = prefix.trim_matches('/');
        let dir = self.root.join(prefix);
        if !dir.is_dir() {
            return Ok(HashSet::new());
        }
        Ok(crate::catalog::local_files(&dir)?
            .into_keys()
            .filter(|rel| !rel.ends_with(PART_SUFFIX))
            .map(|rel| format!("{prefix}/{rel}"))
            .collect())
    }

    fn put_blocking(&self, key: &str, body: &[u8]) -> Result<(), PublishError> {
        let path = self.root.join(key);
        let io_error = |path: &Path| {
            let path = path.to_path_buf();
            move |source| PublishError::Io { path, source }
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io_error(parent))?;
        }
        // Renamed into place when whole, so an interrupted write is never listed as stored.
        let mut part = path.clone().into_os_string();
        part.push(PART_SUFFIX);
        let part = PathBuf::from(part);
        std::fs::write(&part, body).map_err(io_error(&part))?;
        std::fs::rename(&part, &path).map_err(io_error(&path))
    }
}
