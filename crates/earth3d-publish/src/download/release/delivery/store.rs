//! Signed snapshots share a prefix across revisions. Never prune: readers
//! with a cached release may still be fetching its objects.

use super::super::{
    Envelope, MAX_METADATA_BYTES, Payload, PublishError, delivery_objects, digest,
    hash_file_sha256, installation, json, library, reject, staging,
};
use crate::r2::{
    R2Config, R2UploadItem, StoreClient, SyncReport, object_headers, stored_unchanged_blocking,
};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
};

/// Verified allowlist for a single publisher and region. All file names come
/// from signed objects. Files placed alongside them are never enumerated.
pub struct DeliveryPlan {
    uploads: Vec<R2UploadItem>,
    pointer: R2UploadItem,
    region: String,
    trust: PathBuf,
    revision: u64,
    id: String,
}

fn validate_blocking(
    envelope: &Envelope,
    trust: &Path,
    region: &str,
) -> Result<Payload, PublishError> {
    let floor = envelope.verify_blocking(trust, region)?.min_revision;
    let payload: Payload = json(envelope.payload.as_bytes())?;
    if payload.layout.is_none()
        || payload.policy.region_id != region
        || payload.policy.revision < floor
    {
        return Err(reject(
            "expected a trusted digest layout at or above the revision floor",
        ));
    }
    Ok(payload)
}

fn pointer_blocking(dir: &Path, key: String) -> Result<(Envelope, R2UploadItem), PublishError> {
    staging::validate_destination_blocking(dir, "release.json")?;
    let path = dir.join("release.json");
    let file = fs::File::open(&path).map_err(|e| installation::io(&path, e))?;
    let mut bytes = Vec::new();
    use std::io::Read;
    file.take(MAX_METADATA_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| installation::io(&path, e))?;
    if bytes.len() as u64 > MAX_METADATA_BYTES {
        return Err(reject("release exceeds metadata budget"));
    }
    Ok((
        json(&bytes)?,
        R2UploadItem {
            key,
            local_path: path,
            content_type: "application/json".into(),
            cache_control: "no-cache".into(),
            size_bytes: bytes.len() as u64,
            sha256_hex: digest(&bytes),
        },
    ))
}

impl DeliveryPlan {
    /// Verify a staged delivery directory and plan keys below `prefix/region/`.
    /// No network access or store credentials are needed.
    ///
    /// # Errors
    ///
    /// Rejects untrusted releases, missing rights or a mismatch in any object.
    pub fn open_blocking(
        dir: &Path,
        trust: &Path,
        region: &str,
        cfg: &R2Config,
    ) -> Result<Self, PublishError> {
        library::identifier(region)?;
        let root = cfg.prefix.trim_matches('/');
        if !root.is_empty()
            && root
                .split('/')
                .any(|s| matches!(s, "" | "." | "..") || s.contains(['?', '#', '\\', '%']))
        {
            return Err(reject("expected an unambiguous delivery prefix"));
        }
        let prefix = cfg.key(&format!("{region}/"));
        let (envelope, pointer) = pointer_blocking(dir, format!("{prefix}release.json"))?;
        let payload = validate_blocking(&envelope, trust, region)?;
        let objects = delivery_objects(&payload)?;
        super::admit(&payload, &objects)?;
        let mut plan = BTreeMap::new();
        for art in objects {
            let name = super::filename(&art);
            staging::validate_destination_blocking(dir, &name)?;
            let local_path = dir.join(&name);
            let (size_bytes, sha256_hex) = hash_file_sha256(&local_path)?;
            if size_bytes != art.size_bytes || sha256_hex != art.sha256_hex {
                return Err(reject(format!("invalid delivery object {name}")));
            }
            let key = format!("{prefix}{name}");
            plan.insert(
                name.clone(),
                R2UploadItem {
                    key,
                    local_path,
                    content_type: object_headers(&name).0.into(),
                    cache_control: "public, max-age=31536000, immutable, no-transform".into(),
                    size_bytes,
                    sha256_hex,
                },
            );
        }
        Ok(Self {
            uploads: plan.into_values().collect(),
            pointer,
            region: region.into(),
            trust: trust.to_owned(),
            revision: payload.policy.revision,
            id: envelope.id(),
        })
    }

    /// Objects in transfer order, with the signed pointer last.
    pub fn items(&self) -> impl Iterator<Item = &R2UploadItem> {
        self.uploads.iter().chain(std::iter::once(&self.pointer))
    }

    fn check_head_blocking(&self, client: &StoreClient) -> Result<(), PublishError> {
        if let Some(entry) = client
            .list_objects(&self.pointer.key)?
            .iter()
            .find(|o| o.key == self.pointer.key)
        {
            if entry.size_bytes > MAX_METADATA_BYTES {
                return Err(reject("oversize release at destination"));
            }
            let current: Envelope = json(&client.get_object(&entry.key)?)?;
            let payload = validate_blocking(&current, &self.trust, &self.region)?;
            if payload.policy.revision > self.revision
                || (payload.policy.revision == self.revision && current.id() != self.id)
            {
                return Err(reject("conflicting or newer release at destination"));
            }
        }
        Ok(())
    }

    fn check_local_blocking(&self) -> Result<(), PublishError> {
        let parent = self
            .pointer
            .local_path
            .parent()
            .ok_or_else(|| reject("missing delivery directory"))?;
        let (envelope, item) = pointer_blocking(parent, self.pointer.key.clone())?;
        if item.sha256_hex != self.pointer.sha256_hex {
            return Err(reject("delivery changed after verification"));
        }
        let payload = validate_blocking(&envelope, &self.trust, &self.region)?;
        payload
            .policy
            .check_time(time::OffsetDateTime::now_utc(), false)
    }

    /// Upload immutable data before switching the release. Use a single
    /// publisher per prefix. No old keys are deleted. Store credentials are
    /// needed only for this operation.
    ///
    /// # Errors
    ///
    /// Returns store, trust, conflicting revision and local integrity errors.
    pub fn publish_blocking(&self, client: &StoreClient) -> Result<SyncReport, PublishError> {
        self.check_local_blocking()?;
        self.check_head_blocking(client)?;
        let prefix = self
            .pointer
            .key
            .strip_suffix("release.json")
            .ok_or_else(|| reject("missing release prefix"))?;
        let listed = client.list_objects(prefix)?;
        let stored: HashMap<_, _> = listed.iter().map(|o| (o.key.as_str(), o)).collect();
        let mut stats = SyncReport::default();
        // Keep peak payload memory to one object even on a cold prefix.
        for item in &self.uploads {
            if stored_unchanged_blocking(item, &stored) {
                stats.unchanged = stats.unchanged.wrapping_add(1);
            } else {
                client.put_object(item)?;
                stats.uploaded = stats.uploaded.wrapping_add(1);
            }
        }
        self.check_head_blocking(client)?;
        self.check_local_blocking()?;
        client.put_object(&self.pointer)?;
        stats.uploaded = stats.uploaded.wrapping_add(1);
        Ok(stats)
    }
}
