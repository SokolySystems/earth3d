//! Signed, independently installable MapLibre archives with region-scoped publisher trust.

mod archive;
mod chunks;
mod delivery;
mod installation;
mod landmarks;
pub mod library;
mod policy;
mod signature;

use std::fs;
use std::path::Path;

use earth3d_core::{ArtifactKind, ArtifactRecord, RegionManifest};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use super::{selection, staging};
use crate::{PublishError, hash_file_sha256};
use policy::Policy;
use signature::Envelope;

pub use delivery::{DeliveryPlan, stage_delivery_blocking};
pub use installation::{install_release_blocking, verify_installation_blocking};
pub use landmarks::register_landmark_blocking;
pub use policy::Usage;

pub(super) const LOCK: &str = ".earth3d-release.lock";
const MAX_METADATA_BYTES: u64 = 8 * 1024 * 1024;

/// City selections retain a vector fallback. Independent ground packs require both rasters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapScope {
    /// Standalone elevation and imagery with no building data.
    Ground,
    /// Install vector tiles only.
    Vector,
    /// Also require MLT building meshes.
    Compact,
    /// Vector buildings, Terrarium elevation and orthophotos.
    Scenery,
    /// Vector buildings and authorized coarse landmarks.
    Silhouette,
    /// Vector, MLT and both authorized landmark levels.
    City,
    /// Scenery with the MLT building archive and authorized landmarks.
    Detailed,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    policy: Policy,
    manifest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layout: Option<delivery::Layout>,
    #[serde(default, skip_serializing_if = "chunks::Index::is_empty")]
    chunk_sha256_1mib: chunks::Index,
}

/// A verified installation and the grants for its selected archives.
pub struct VerifiedMap {
    scope: MapScope,
    manifest: RegionManifest,
    policy: Policy,
    original: Vec<ArtifactRecord>,
    layout: Option<delivery::Layout>,
    chunks: chunks::Index,
    id: String,
}

impl VerifiedMap {
    /// Local paths, attribution and provenance for the selected scope.
    #[must_use]
    pub const fn manifest(&self) -> &RegionManifest {
        &self.manifest
    }

    /// The exact layer selection authenticated against this release.
    #[must_use]
    pub const fn scope(&self) -> MapScope {
        self.scope
    }

    /// Signed revision within this region.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.policy.revision
    }

    /// SHA-256 of the signed payload for reproducible installs.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// All selected objects of this kind must grant the use. Missing layers are denied.
    #[must_use]
    pub fn allows(&self, kind: ArtifactKind, usage: Usage) -> bool {
        let mut records = self.original.iter().filter(|a| a.kind == kind).peekable();
        records.peek().is_some() && records.all(|a| self.policy.allows(a, usage))
    }

    /// Returns whether any selected object of this kind requires share-alike.
    #[must_use]
    pub fn share_alike(&self, kind: ArtifactKind) -> Option<bool> {
        let mut records = self.original.iter().filter(|a| a.kind == kind).peekable();
        records.peek()?;
        Some(records.any(|a| self.policy.share_alike(a)))
    }
}

fn reject(reason: impl Into<String>) -> PublishError {
    PublishError::Release(reason.into())
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn json<T: DeserializeOwned>(raw: &[u8]) -> Result<T, PublishError> {
    serde_json::from_slice(raw).map_err(|e| PublishError::Json(e.to_string()))
}

fn encode<T: Serialize>(value: &T) -> Result<String, PublishError> {
    serde_json::to_string(value).map_err(|e| PublishError::Json(e.to_string()))
}

fn read_blocking(path: &Path) -> Result<Vec<u8>, PublishError> {
    fs::read(path).map_err(|source| PublishError::Io {
        path: path.to_owned(),
        source,
    })
}

fn ground_only(manifest: &RegionManifest) -> bool {
    let has = |kind| manifest.artifacts.iter().any(|a| a.kind == kind);
    let mask = manifest.region_id == "base-earth" && has(ArtifactKind::CoverPmtiles);
    let igbp = mask && has(ArtifactKind::IgbpPmtiles);
    has(ArtifactKind::TerrainPmtiles)
        && has(ArtifactKind::ImageryPmtiles)
        && manifest.artifacts.len() == 2 + usize::from(mask) + usize::from(igbp)
}

impl Payload {
    fn project(
        &self,
        scope: MapScope,
    ) -> Result<(RegionManifest, Vec<ArtifactRecord>), PublishError> {
        let mut manifest: RegionManifest = json(self.manifest.as_bytes())?;
        self.policy.check(&manifest, &self.manifest)?;
        let mut kinds = if scope == MapScope::Ground {
            if !ground_only(&manifest) {
                return Err(reject(
                    "expected standalone terrain and imagery with optional base-earth cover",
                ));
            }
            Vec::new()
        } else {
            vec![ArtifactKind::Pmtiles]
        };
        if matches!(
            scope,
            MapScope::Compact | MapScope::City | MapScope::Detailed
        ) {
            kinds.push(ArtifactKind::MeshPmtiles);
        }
        if matches!(
            scope,
            MapScope::Ground | MapScope::Scenery | MapScope::Detailed
        ) {
            kinds.extend([ArtifactKind::TerrainPmtiles, ArtifactKind::ImageryPmtiles]);
        }
        if scope == MapScope::Ground {
            kinds.extend(
                [ArtifactKind::CoverPmtiles, ArtifactKind::IgbpPmtiles]
                    .into_iter()
                    .filter(|kind| manifest.artifacts.iter().any(|a| a.kind == *kind)),
            );
        }
        let mut local = Vec::new();
        let mut original = Vec::new();
        for kind in kinds {
            let record = selection::selected(&manifest, kind)?;
            let art = manifest
                .artifacts
                .iter()
                .find(|a| a.kind == kind)
                .ok_or_else(|| reject("missing map artifact"))?;
            if !self.policy.allows(art, Usage::Offline) {
                return Err(reject(format!("no offline grant for {}", art.path)));
            }
            if let Some(hashes) = self.chunk_sha256_1mib.get(&art.sha256_hex) {
                chunks::validate(art, hashes)?;
            }
            original.push(art.clone());
            local.push(record);
        }
        if matches!(
            scope,
            MapScope::Silhouette | MapScope::City | MapScope::Detailed
        ) {
            for art in landmarks::selected(&manifest, &self.policy, scope != MapScope::Silhouette)?
            {
                local.push(landmarks::local(&art));
                original.push(art);
            }
        }
        selection::project(&mut manifest, local);
        Ok((manifest, original))
    }
}

/// Sign the exact manifest and reviewed layer policy into `dist/release.json`.
/// Returns the release ID and raw public key as lowercase hex. Keep the DER key
/// and the trust file separate from the published directory.
///
/// # Errors
///
/// Rejects incomplete provenance, an unreviewed manifest, incorrect digests,
/// invalid private keys, or failures reading or writing the release.
pub fn sign_release_blocking(
    dist: &Path,
    policy_path: &Path,
    key_path: &Path,
) -> Result<(String, String), PublishError> {
    sign_blocking(dist, policy_path, key_path, false, None)
}

/// Sign a release with a 1 MiB range index for large offline PMTiles archives.
/// Requires readers that understand indexed releases and a Range-capable origin.
/// Use a new revision when changing the signed payload.
///
/// # Errors
///
/// Rejects invalid inputs as in [`sign_release_blocking`] and oversized indexes.
pub fn sign_resumable_release_blocking(
    dist: &Path,
    policy_path: &Path,
    key_path: &Path,
) -> Result<(String, String), PublishError> {
    sign_blocking(dist, policy_path, key_path, true, None)
}

fn delivery_objects(payload: &Payload) -> Result<Vec<ArtifactRecord>, PublishError> {
    let manifest: RegionManifest = json(payload.manifest.as_bytes())?;
    let offline = |kind| {
        manifest
            .artifacts
            .iter()
            .any(|art| art.kind == kind && payload.policy.allows(art, Usage::Offline))
    };
    let ground = offline(ArtifactKind::TerrainPmtiles) || offline(ArtifactKind::ImageryPmtiles);
    let scope = match (offline(ArtifactKind::MeshPmtiles), ground) {
        (true, true) => MapScope::Detailed,
        (true, false) => MapScope::Compact,
        (false, true) if ground_only(&manifest) => MapScope::Ground,
        (false, true) => MapScope::Scenery,
        (false, false) => MapScope::Vector,
    };
    let (_, mut objects) = payload.project(scope)?;
    if scope != MapScope::Detailed {
        objects.extend(landmarks::selected(&manifest, &payload.policy, true)?);
    }
    Ok(objects)
}

fn sign_blocking(
    dist: &Path,
    policy_path: &Path,
    key_path: &Path,
    resumable: bool,
    destination: Option<&Path>,
) -> Result<(String, String), PublishError> {
    let canonical = |path: &Path| {
        path.canonicalize().map_err(|source| PublishError::Io {
            path: path.to_owned(),
            source,
        })
    };
    if canonical(key_path)?.starts_with(canonical(dist)?) {
        return Err(reject("private key must be outside the published pack"));
    }
    let raw = read_blocking(&dist.join("manifest.json"))?;
    let mut payload = Payload {
        layout: destination.map(|_| delivery::Layout::Digest),
        chunk_sha256_1mib: chunks::Index::new(),
        policy: json(&read_blocking(policy_path)?)?,
        manifest: String::from_utf8(raw).map_err(|e| reject(e.to_string()))?,
    };
    let objects = delivery_objects(&payload)?;
    staging::validate_plan_blocking(dist, &objects)?;
    for art in &objects {
        archive::check_blocking(dist, art)?;
        let path = dist.join(&art.path);
        if resumable && art.kind != ArtifactKind::Landmark && art.size_bytes > chunks::BYTES {
            chunks::index_blocking(&path, art, &mut payload.chunk_sha256_1mib)?;
            continue;
        }
        let (size, sha) = hash_file_sha256(&path)?;
        if size != art.size_bytes || sha != art.sha256_hex {
            return Err(reject(format!("unverified archive {}", art.path)));
        }
    }
    if destination.is_some() {
        delivery::admit(&payload, &objects)?;
    }
    let (envelope, public) = signature::sign_blocking(key_path, encode(&payload)?)?;
    let bytes = encode(&envelope)?;
    if bytes.len() as u64 > MAX_METADATA_BYTES {
        return Err(reject("release exceeds metadata budget"));
    }
    if let Some(dir) = destination {
        delivery::stage_blocking(dist, dir, &objects, bytes.as_bytes())?;
    } else {
        staging::write_record_blocking(dist, "release.json", bytes.as_bytes())?;
    }
    Ok((envelope.id(), public))
}

#[cfg(test)]
mod tests;
