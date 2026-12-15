//! Stage files on the installation volume so verification precedes replacement.

use std::io::{self, Read, Write};
use std::path::Path;

use earth3d_core::ArtifactRecord;
use tempfile::{NamedTempFile, TempPath};

use super::open_source_blocking;
use crate::{PublishError, hash_file_sha256};

fn io_error(path: &Path, source: io::Error) -> PublishError {
    PublishError::Io {
        path: path.to_owned(),
        source,
    }
}

/// The full pack keeps the publisher's filenames. Reject names that can escape the
/// chosen directory, shadow the activation record, or redirect a write via a link.
pub(super) fn validate_destination_blocking(root: &Path, name: &str) -> Result<(), PublishError> {
    let invalid = || PublishError::Integrity {
        path: name.to_owned(),
        reason: "artifact needs an unreserved relative path inside the installation".into(),
    };
    let mut path = root.to_owned();
    for (index, segment) in name.split('/').enumerate() {
        if matches!(segment, "" | "." | "..")
            || segment.contains([':', '\\', '?', '#', '%'])
            || (index == 0
                && ["manifest.json", "trees.json"]
                    .iter()
                    .any(|reserved| segment.eq_ignore_ascii_case(reserved)))
        {
            return Err(invalid());
        }
        path.push(segment);
        match path.symlink_metadata() {
            Ok(meta) if meta.is_symlink() => return Err(invalid()),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(io_error(&path, e)),
            _ => {}
        }
    }
    if path.is_dir() {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn validate_plan_blocking(
    root: &Path,
    records: &[ArtifactRecord],
) -> Result<(), PublishError> {
    let mut names = std::collections::HashSet::new();
    for art in records {
        validate_destination_blocking(root, &art.path)?;
        if !names.insert(art.path.to_ascii_lowercase()) {
            return Err(PublishError::Integrity {
                path: art.path.clone(),
                reason: "duplicate artifact destination".to_owned(),
            });
        }
    }
    for name in &names {
        if name
            .match_indices('/')
            .any(|(i, _)| name.get(..i).is_some_and(|prefix| names.contains(prefix)))
        {
            return Err(PublishError::Integrity {
                path: name.clone(),
                reason: "an artifact cannot be a parent directory".to_owned(),
            });
        }
    }
    Ok(())
}

pub(super) fn stage_artifact_blocking(
    art: &ArtifactRecord,
    url: &str,
    root: &Path,
) -> Result<TempPath, PublishError> {
    stage_reader_blocking(art, open_source_blocking(url)?, root)
}

pub(super) fn stage_reader_blocking(
    art: &ArtifactRecord,
    source: impl Read,
    root: &Path,
) -> Result<TempPath, PublishError> {
    let mut source = source.take(art.size_bytes.saturating_add(1));
    let mut file = NamedTempFile::new_in(root).map_err(|e| io_error(root, e))?;
    let size = io::copy(&mut source, &mut file).map_err(|e| io_error(&root.join(&art.path), e))?;
    let file = file.into_temp_path();
    if size != art.size_bytes || hash_file_sha256(&file)?.1 != art.sha256_hex {
        return Err(PublishError::Integrity {
            path: art.path.clone(),
            reason: format!(
                "expected {} bytes with SHA-256 {}, received {size} bytes",
                art.size_bytes, art.sha256_hex
            ),
        });
    }
    Ok(file)
}

pub(super) fn install_blocking(file: TempPath, dest: &Path) -> Result<(), PublishError> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io_error(parent, e))?;
    }
    file.persist(dest).map_err(|e| io_error(dest, e.error))
}

pub(super) fn write_record_blocking(
    root: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<(), PublishError> {
    let mut file = NamedTempFile::new_in(root).map_err(|e| io_error(root, e))?;
    let dest = root.join(name);
    file.write_all(bytes).map_err(|e| io_error(&dest, e))?;
    install_blocking(file.into_temp_path(), &dest)
}
