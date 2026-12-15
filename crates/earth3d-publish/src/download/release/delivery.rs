//! Only explicitly released objects belong in a public snapshot. The full
//! build tree may contain research files and private source material.

mod store;
pub use store::DeliveryPlan;

use super::{
    ArtifactKind, ArtifactRecord, Payload, PublishError, Usage, VerifiedMap, installation::io,
    landmarks, reject, staging,
};
use std::{fs, path::Path};

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Layout {
    Digest,
}

impl VerifiedMap {
    pub(super) fn publisher_path<'a>(
        &self,
        source: &'a ArtifactRecord,
        local: &'a ArtifactRecord,
    ) -> &'a str {
        match self.layout {
            Some(Layout::Digest) => &local.path,
            None => &source.path,
        }
    }
}

/// Build a new, independently deployable snapshot with immutable object names.
/// Returns the signed release ID and raw publisher public key, both in hex.
/// The signed payload includes the reviewed manifest and policy in full.
/// Keep the destination private until the entire snapshot is ready to serve.
///
/// # Errors
///
/// Rejects invalid signing inputs, missing distribution rights, expired
/// releases, existing destinations or objects that change during staging.
pub fn stage_delivery_blocking(
    dist: &Path,
    policy: &Path,
    key: &Path,
    destination: &Path,
) -> Result<(String, String), PublishError> {
    super::sign_blocking(dist, policy, key, true, Some(destination))
}

pub(super) fn admit(payload: &Payload, objects: &[ArtifactRecord]) -> Result<(), PublishError> {
    payload
        .policy
        .check_time(time::OffsetDateTime::now_utc(), false)?;
    for art in objects {
        for usage in [Usage::Offline, Usage::Cache, Usage::Redistribute] {
            if !payload.policy.allows(art, usage) {
                return Err(reject(format!("missing {usage:?} grant for {}", art.path)));
            }
        }
    }
    Ok(())
}

fn filename(art: &ArtifactRecord) -> String {
    if art.kind == ArtifactKind::Landmark {
        landmarks::local(art).path
    } else {
        format!("{}.pmtiles", art.sha256_hex)
    }
}

fn copy_blocking(dist: &Path, dir: &Path, art: &ArtifactRecord) -> Result<(), PublishError> {
    let dest = dir.join(filename(art));
    if dest.try_exists().map_err(|e| io(&dest, e))? {
        // Equal digests of the same type share the verified copy.
        return Ok(());
    }
    let path = dist.join(&art.path);
    let input = fs::File::open(&path).map_err(|e| io(&path, e))?;
    let staged = staging::stage_reader_blocking(art, input, dir)?;
    staging::install_blocking(staged, &dest)
}

pub(super) fn stage_blocking(
    dist: &Path,
    dir: &Path,
    objects: &[ArtifactRecord],
    release: &[u8],
) -> Result<(), PublishError> {
    if dir.try_exists().map_err(|e| io(dir, e))? {
        return Err(reject(format!(
            "delivery directory already exists at {}",
            dir.display()
        )));
    }
    let parent = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging_dir = tempfile::tempdir_in(parent).map_err(|e| io(parent, e))?;
    for art in objects {
        copy_blocking(dist, staging_dir.path(), art)?;
    }
    staging::write_record_blocking(staging_dir.path(), "release.json", release)?;
    fs::rename(staging_dir.path(), dir).map_err(|e| io(dir, e))
}
