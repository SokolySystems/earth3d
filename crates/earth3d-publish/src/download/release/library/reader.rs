//! Keep the same open files from digest verification through the last tile read.

use std::fs::File;
use std::io::Seek;
use std::path::PathBuf;
#[cfg(not(unix))]
use std::sync::Mutex;

use earth3d_core::ArtifactKind;

use super::super::{VerifiedMap, archive};
use super::{Library, PublishError, installation, io, reject, staging};
use crate::manifest::hash_reader_blocking;

struct Object {
    kind: ArtifactKind,
    description: archive::Description,
    size: u64,
    path: PathBuf,
    #[cfg(unix)]
    file: File,
    #[cfg(not(unix))]
    file: Mutex<File>,
}

/// A read-only snapshot. Keep one per loaded region across tile requests.
/// Updates and removal of library references do not redirect existing handles.
pub struct OpenMap {
    map: VerifiedMap,
    files: Vec<Object>,
}

impl OpenMap {
    /// Signed metadata and grants for the open files.
    #[must_use]
    pub const fn verified(&self) -> &VerifiedMap {
        &self.map
    }

    /// Resolve an exact virtual archive path from the current map documents.
    /// A digest in another region or from another revision is never a file lookup.
    #[must_use]
    pub fn archive_for_path(&self, path: &str) -> Option<ArtifactKind> {
        let (region, name) = path.strip_prefix("/data/")?.split_once('/')?;
        if region != self.map.manifest.region_id {
            return None;
        }
        self.map
            .manifest
            .artifacts
            .iter()
            .find(|art| art.path == name)
            .map(|art| art.kind)
    }

    /// Inspect the source zoom range and optional format hints without further I/O.
    #[must_use]
    pub fn profile(&self, kind: ArtifactKind) -> Option<archive::ArchiveProfile> {
        self.files
            .iter()
            .find(|f| f.kind == kind)
            .map(|f| f.description.profile)
    }

    /// Does this installed archive advertise a vector layer at the selected source zoom?
    /// Metadata is covered by the archive digest. Individual tiles can still be empty.
    #[must_use]
    pub fn has_vector_layer(&self, kind: ArtifactKind, id: &str, zoom: u8) -> bool {
        self.files
            .iter()
            .find(|f| f.kind == kind)
            .is_some_and(|file| {
                let desc = &file.description;
                (desc.profile.min_zoom..=desc.profile.max_zoom).contains(&zoom)
                    && desc
                        .layers
                        .iter()
                        .any(|l| l.id == id && (l.minzoom..=l.maxzoom).contains(&zoom))
            })
    }

    /// Fill a caller-owned range buffer. On Unix this uses positional reads so
    /// worker threads can request different tiles concurrently.
    ///
    /// # Errors
    ///
    /// Rejects unselected formats, invalid ranges, short reads and I/O errors.
    pub fn read_range_blocking(
        &self,
        kind: ArtifactKind,
        offset: u64,
        dst: &mut [u8],
    ) -> Result<(), PublishError> {
        let object = self
            .files
            .iter()
            .find(|f| f.kind == kind)
            .ok_or_else(|| reject(format!("archive {kind:?} is not installed")))?;
        if offset
            .checked_add(dst.len() as u64)
            .is_none_or(|end| end > object.size)
        {
            return Err(reject(format!(
                "range exceeds {} bytes of {kind:?}",
                object.size
            )));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            object
                .file
                .read_exact_at(dst, offset)
                .map_err(|e| io(&object.path, e))
        }
        #[cfg(not(unix))]
        {
            use std::io::{Read, SeekFrom};
            let mut file = object
                .file
                .lock()
                .map_err(|_| reject("poisoned archive cursor"))?;
            file.seek(SeekFrom::Start(offset))
                .map_err(|e| io(&object.path, e))?;
            file.read_exact(dst).map_err(|e| io(&object.path, e))
        }
    }
}

impl Library {
    /// Authenticate a client's active map and pin its archives without network access.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid signature, revoked publisher, missing layer,
    /// unsupported archive format or mismatched content digest.
    pub fn open_blocking(&self, app: &str, region: &str) -> Result<OpenMap, PublishError> {
        let dir = self.slot_blocking(app, region)?;
        let map = installation::read_selection_blocking(&dir, &self.keys(region), region)?;
        let mut files = Vec::new();
        for art in &map.manifest.artifacts {
            staging::validate_destination_blocking(&self.objects(), &art.path)?;
            let path = self.objects().join(&art.path);
            let mut file = File::open(&path).map_err(|e| io(&path, e))?;
            let description = archive::check_reader_blocking(&mut file, &path, art)?;
            file.rewind().map_err(|e| io(&path, e))?;
            let (size, digest) = hash_reader_blocking(&mut file, &path)?;
            if size != art.size_bytes || digest != art.sha256_hex {
                return Err(reject(format!("invalid shared archive {}", art.path)));
            }
            files.push(Object {
                kind: art.kind,
                description,
                size,
                path,
                #[cfg(unix)]
                file,
                #[cfg(not(unix))]
                file: Mutex::new(file),
            });
        }
        Ok(OpenMap { map, files })
    }
}
