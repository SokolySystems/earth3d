//! Keep the same open files from digest verification through the last tile read.

use std::io::Seek;
use std::path::{Path, PathBuf};
#[cfg(not(unix))]
use std::sync::Mutex;
use std::{collections::BTreeMap, fs::File};

use earth3d_core::ArtifactKind;

use super::super::{VerifiedMap, archive};
use super::{Library, PublishError, installation, io, reject, staging};
use crate::manifest::hash_reader_blocking;

struct Object {
    kind: ArtifactKind,
    description: Option<archive::Description>,
    size: u64,
    digest: String,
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
    sites: BTreeMap<String, Site>,
}

#[derive(Default)]
struct Site {
    index: Option<usize>,
    coarse: Option<usize>,
    fine: Option<usize>,
}

/// Verified bytes from one local tileset. URIs are labels, never network requests.
pub struct LandmarkData {
    /// Signed placement and coarse error.
    pub tileset: Vec<u8>,
    /// Required silhouette.
    pub coarse: Vec<u8>,
    /// Optional close view, subject to selection and encoded byte budget.
    pub fine: Option<Vec<u8>>,
}

impl OpenMap {
    /// Installed landmark identifiers in stable order.
    pub fn landmark_ids(&self) -> impl Iterator<Item = &str> {
        self.sites.keys().map(String::as_str)
    }

    /// Read only the levels that fit the caller's encoded byte budget.
    /// Absent sites and budgets below the silhouette return no landmark.
    ///
    /// # Errors
    ///
    /// Rejects short reads or changes to signed bytes.
    pub fn landmark_blocking(
        &self,
        id: &str,
        limit: u64,
    ) -> Result<Option<LandmarkData>, PublishError> {
        let Some(site) = self.sites.get(id) else {
            return Ok(None);
        };
        let lookup = |index: Option<usize>| {
            index
                .and_then(|i| self.files.get(i))
                .ok_or_else(|| reject(format!("missing landmark component for {id}")))
        };
        let index = lookup(site.index)?;
        let coarse = lookup(site.coarse)?;
        let required = index.size + coarse.size;
        if required > limit {
            return Ok(None);
        }
        let fine = site
            .fine
            .map(|i| lookup(Some(i)))
            .transpose()?
            .filter(|f| f.size <= limit - required);
        Ok(Some(LandmarkData {
            tileset: index.bytes_blocking()?,
            coarse: coarse.bytes_blocking()?,
            fine: fine.map(Object::bytes_blocking).transpose()?,
        }))
    }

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
            .find(|art| art.kind != ArtifactKind::Landmark && art.path == name)
            .map(|art| art.kind)
    }

    /// Inspect the source zoom range and optional format hints without further I/O.
    #[must_use]
    pub fn profile(&self, kind: ArtifactKind) -> Option<archive::ArchiveProfile> {
        self.files
            .iter()
            .find(|f| f.kind == kind)
            .and_then(|f| Some(f.description.as_ref()?.profile))
    }

    /// Populated levels from the verified archive, in ascending zoom order.
    /// Older archives without these hints require directory inspection.
    /// Enforce the transport budget independently on every actual read.
    #[must_use]
    pub fn tile_levels(
        &self,
        kind: ArtifactKind,
    ) -> Option<&[earth3d_core::vector_layer::TileLevelStats]> {
        self.files
            .iter()
            .find(|f| f.kind == kind)?
            .description
            .as_ref()?
            .tile_levels
            .as_deref()
    }

    /// Whether a signed skyline supports mixed zooms with midpoint-owned
    /// children. Clients still enforce their own limits on every range read.
    #[must_use]
    pub fn has_mesh_skyline(&self) -> bool {
        self.files
            .iter()
            .find(|f| f.kind == ArtifactKind::MeshPmtiles)
            .and_then(|f| f.description.as_ref())
            .is_some_and(|d| d.skyline)
    }

    /// Byte extent of compressed tiles in the verified file. Lets a reader
    /// pace geometry without queuing directory lookups behind geometry.
    #[must_use]
    pub fn tile_payload(&self, kind: ArtifactKind) -> Option<std::ops::Range<u64>> {
        self.files
            .iter()
            .find(|file| file.kind == kind)
            .and_then(|file| Some(file.description.as_ref()?.payload.clone()))
    }

    /// Does this installed archive advertise a vector layer at the selected source zoom?
    /// Metadata is covered by the archive digest. Individual tiles can still be empty.
    #[must_use]
    pub fn has_vector_layer(&self, kind: ArtifactKind, id: &str, zoom: u8) -> bool {
        self.files
            .iter()
            .find(|f| f.kind == kind)
            .and_then(|file| file.description.as_ref())
            .is_some_and(|desc| {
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
            .find(|f| f.kind == kind && f.description.is_some())
            .ok_or_else(|| reject(format!("archive {kind:?} is not installed")))?;
        object.range_blocking(offset, dst)
    }
}

impl Object {
    fn bytes_blocking(&self) -> Result<Vec<u8>, PublishError> {
        let mut bytes = vec![0; self.size as usize];
        self.range_blocking(0, &mut bytes)?;
        if self.digest != super::super::digest(&bytes) {
            return Err(reject(format!(
                "invalid shared landmark {}",
                self.path.display()
            )));
        }
        Ok(bytes)
    }

    fn range_blocking(&self, offset: u64, dst: &mut [u8]) -> Result<(), PublishError> {
        let kind = self.kind;
        if offset
            .checked_add(dst.len() as u64)
            .is_none_or(|end| end > self.size)
        {
            return Err(reject(format!(
                "range exceeds {} bytes of {kind:?}",
                self.size
            )));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            self.file
                .read_exact_at(dst, offset)
                .map_err(|e| io(&self.path, e))
        }
        #[cfg(not(unix))]
        {
            use std::io::{Read, SeekFrom};
            let mut file = self
                .file
                .lock()
                .map_err(|_| reject("poisoned archive cursor"))?;
            file.seek(SeekFrom::Start(offset))
                .map_err(|e| io(&self.path, e))?;
            file.read_exact(dst).map_err(|e| io(&self.path, e))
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
        OpenMap::pin_blocking(map, &self.objects())
    }
}

impl OpenMap {
    /// Pin a standalone signed installation in place, including on read-only
    /// media. The host supplies the trust file separately from the bundle.
    /// No library registration, extraction, network access or lock file is needed.
    ///
    /// # Errors
    ///
    /// Rejects altered metadata, revoked keys and invalid or missing archives.
    pub fn bundled_blocking(dir: &Path, trust: &Path, region: &str) -> Result<Self, PublishError> {
        let map = installation::read_selection_blocking(dir, trust, region)?;
        Self::pin_blocking(map, dir)
    }

    fn pin_blocking(map: VerifiedMap, objects: &Path) -> Result<Self, PublishError> {
        let mut files = Vec::new();
        let mut sites = BTreeMap::<String, Site>::new();
        let mut indices = BTreeMap::new();
        for (art, original) in map.manifest.artifacts.iter().zip(&map.original) {
            if art.kind == ArtifactKind::Landmark {
                let (id, part) = super::super::landmarks::parts(&original.path)
                    .ok_or_else(|| reject("invalid landmark selection"))?;
                let site = sites.entry(id.to_owned()).or_default();
                let slot = match part {
                    "tileset.json" => &mut site.index,
                    "coarse.glb" => &mut site.coarse,
                    _ => &mut site.fine,
                };
                *slot = Some(*indices.entry(&art.path).or_insert(files.len()));
                if *slot != Some(files.len()) {
                    continue;
                }
            }
            staging::validate_destination_blocking(objects, &art.path)?;
            let path = objects.join(&art.path);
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
                digest,
                path,
                #[cfg(unix)]
                file,
                #[cfg(not(unix))]
                file: Mutex::new(file),
            });
        }
        Ok(OpenMap { map, files, sites })
    }
}
