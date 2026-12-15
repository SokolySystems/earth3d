//! A single manifest switch commits both the local selection and its signed evidence.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::super::{download_url, open_source_blocking, selection, staging};
use super::{
    Envelope, LOCK, MAX_METADATA_BYTES, MapScope, Payload, PublishError, RegionManifest,
    VerifiedMap, encode, hash_file_sha256, json, read_blocking, reject,
};

#[derive(Deserialize)]
pub(super) struct Installed {
    pub(super) earth3d_release: Receipt,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Receipt {
    pub(super) scope: MapScope,
    pub(super) envelope: Envelope,
}

#[derive(Serialize)]
pub(super) struct Active<'a> {
    #[serde(flatten)]
    pub(super) manifest: &'a RegionManifest,
    pub(super) earth3d_release: &'a Receipt,
}

pub(super) enum Admission<'a> {
    Update(Option<&'a str>),
    Installed,
}

impl Receipt {
    pub(super) fn verify_blocking(
        &self,
        region: &str,
        trust: &Path,
        admission: Admission<'_>,
    ) -> Result<VerifiedMap, PublishError> {
        let trusted = self.envelope.verify_blocking(trust, region)?;
        let payload: Payload = json(self.envelope.payload.as_bytes())?;
        if payload.policy.region_id != region || payload.policy.revision < trusted.min_revision {
            return Err(reject(
                "wrong region or release below trusted minimum revision",
            ));
        }
        let id = self.envelope.id();
        if let Admission::Update(pin) = admission {
            if pin.is_some_and(|expected| expected != id) {
                return Err(reject("release ID does not match explicit pin"));
            }
            payload
                .policy
                .check_time(OffsetDateTime::now_utc(), pin.is_some())?;
        }
        let (manifest, original) = payload.project(self.scope)?;
        Ok(VerifiedMap {
            scope: self.scope,
            manifest,
            policy: payload.policy,
            chunks: payload.chunk_sha256_1mib,
            original,
            layout: payload.layout,
            id,
        })
    }
}

pub(super) fn io(path: &Path, source: std::io::Error) -> PublishError {
    PublishError::Io {
        path: path.to_owned(),
        source,
    }
}

pub(super) fn fetch_release_blocking(location: &str) -> Result<Envelope, PublishError> {
    json(&read_release_bytes_blocking(
        open_source_blocking(location)?,
        location,
    )?)
}

pub(super) fn read_release_bytes_blocking(
    reader: impl Read,
    location: &str,
) -> Result<Vec<u8>, PublishError> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_METADATA_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io(Path::new(location), e))?;
    if bytes.len() as u64 > MAX_METADATA_BYTES {
        return Err(reject("release exceeds metadata budget"));
    }
    Ok(bytes)
}

pub(super) fn lock_blocking(dir: &Path) -> Result<File, PublishError> {
    fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    let path = dir.join(LOCK);
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| io(&path, e))?;
    file.try_lock().map_err(|e| io(&path, e.into()))?;
    Ok(file)
}

pub(super) fn check_revision_blocking(
    dir: &Path,
    incoming: &VerifiedMap,
) -> Result<(), PublishError> {
    let path = dir.join("manifest.json");
    if !path.try_exists().map_err(|e| io(&path, e))? {
        return Ok(());
    }
    let active: Installed = json(&read_blocking(&path)?)?;
    let envelope = active.earth3d_release.envelope;
    // The old key may have been revoked. Local state can only tighten the
    // configured floor, never authorize a new payload.
    let old: Payload = json(envelope.payload.as_bytes())?;
    if old.policy.region_id != incoming.policy.region_id
        || old.policy.revision > incoming.revision()
        || (old.policy.revision == incoming.revision() && envelope.id() != incoming.id())
    {
        return Err(reject(
            "region change, rollback or conflicting release at the same revision",
        ));
    }
    Ok(())
}

/// Install from a local file or HTTPS release URL. Archives must be siblings of the release.
/// A historical pin permits an expired payload by exact ID in a separate installation,
/// subject to the local trust floor and active keys.
///
/// # Errors
///
/// Rejects untrusted publishers, disallowed layers, replayed revisions, invalid
/// archive paths or hashes, concurrent writers and failed transfers.
pub fn install_release_blocking(
    location: &str,
    trust: &Path,
    region: &str,
    scope: MapScope,
    dir: &Path,
    pin: Option<&str>,
) -> Result<VerifiedMap, PublishError> {
    let receipt = Receipt {
        scope,
        envelope: fetch_release_blocking(location)?,
    };
    let verified = receipt.verify_blocking(region, trust, Admission::Update(pin))?;
    let root = location.rsplit_once('/').map_or(".", |(parent, _)| parent);
    check_revision_blocking(dir, &verified)?;
    let _lock = lock_blocking(dir)?;
    check_revision_blocking(dir, &verified)?;
    for (source, local) in verified.original.iter().zip(&verified.manifest.artifacts) {
        let url = download_url(root, verified.publisher_path(source, local))?;
        selection::install_archive_blocking(local, &url, dir)?;
        super::archive::check_blocking(dir, local)?;
    }
    // Re-evaluate local revocation and freshness if downloading took a long time.
    receipt.verify_blocking(region, trust, Admission::Update(pin))?;
    let bytes = encode(&Active {
        manifest: &verified.manifest,
        earth3d_release: &receipt,
    })?;
    staging::write_record_blocking(dir, "manifest.json", bytes.as_bytes())?;
    Ok(verified)
}

/// Reconstruct the signed selection and verify local files without fetching a catalog.
/// Expiry controls new downloads. Installed revisions remain usable offline while
/// their key and revision are trusted.
///
/// # Errors
///
/// Rejects altered selection metadata, revoked keys, missing files or digest mismatches.
pub fn verify_installation_blocking(
    dir: &Path,
    trust: &Path,
    region: &str,
) -> Result<VerifiedMap, PublishError> {
    let verified = read_selection_blocking(dir, trust, region)?;
    for art in &verified.manifest.artifacts {
        staging::validate_destination_blocking(dir, &art.path)?;
        super::archive::check_blocking(dir, art)?;
        let (size, digest) = hash_file_sha256(&dir.join(&art.path))?;
        if size != art.size_bytes || digest != art.sha256_hex {
            return Err(reject(format!(
                "installed artifact failed verification: {}",
                art.path
            )));
        }
    }
    Ok(verified)
}

pub(super) fn read_selection_blocking(
    dir: &Path,
    trust: &Path,
    region: &str,
) -> Result<VerifiedMap, PublishError> {
    let bytes = read_blocking(&dir.join("manifest.json"))?;
    let active: Installed = json(&bytes)?;
    let receipt = active.earth3d_release;
    let verified = receipt.verify_blocking(region, trust, Admission::Installed)?;
    let expected = encode(&Active {
        manifest: &verified.manifest,
        earth3d_release: &receipt,
    })?;
    if bytes != expected.as_bytes() {
        return Err(reject(
            "installed manifest differs from the signed selection",
        ));
    }
    Ok(verified)
}
