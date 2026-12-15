//! Admission and transfer share the same signed selection. A plan never
//! authorizes a subsequent update without rechecking the live library.

use std::path::Path;

use serde::Serialize;

use super::super::super::download_url;
use super::super::{VerifiedMap, archive, hash_file_sha256};
use super::{
    Library, MapScope, PublishError, create_dir_blocking, encode,
    installation::{Active, Admission, Receipt, check_revision_blocking, fetch_release_blocking},
    io, reject, selection_blocking, staging,
};

/// A publisher directory with one release per region or a local subscription.
#[derive(Clone, Copy)]
pub enum Source<'a> {
    /// Resolve `<base>/<region>/release.json` and sibling archives.
    Publisher(&'a str),
    /// Adopt the signed metadata of another app. Never use a network fallback.
    Installed(&'a str),
}

/// Forecast for one subscription. Transfer counts exclude the release document.
#[derive(Debug, Serialize)]
pub struct Plan {
    /// Signed region revision.
    pub revision: u64,
    /// Immutable release identity.
    pub release_id: String,
    /// Total unique object bytes in the requested scope.
    pub selected_bytes: u64,
    /// Bytes already present with a matching digest.
    pub reused_bytes: u64,
    /// Missing or damaged archive bytes.
    pub transfer_bytes: u64,
    /// Conservative peak including older versions and replacement staging.
    pub peak_bytes: u64,
    /// Current library-wide limit.
    pub quota_bytes: Option<u64>,
}

impl Plan {
    /// A pure reference change needs no additional archive space.
    #[must_use]
    pub fn fits(&self) -> bool {
        self.transfer_bytes == 0
            || self
                .quota_bytes
                .is_none_or(|limit| self.peak_bytes <= limit)
    }
}

struct Update {
    receipt: Receipt,
    verified: VerifiedMap,
    publisher: Option<String>,
    missing: Vec<usize>,
    plan: Plan,
}

impl Library {
    fn prepare_blocking(
        &self,
        app: &str,
        region: &str,
        scope: MapScope,
        source: Source<'_>,
    ) -> Result<Update, PublishError> {
        let slot = self.slot_blocking(app, region)?;
        let (envelope, publisher) = match source {
            Source::Publisher(base) => {
                if base.is_empty() || base.contains(['?', '#']) {
                    return Err(reject(
                        "expected a publisher directory without query or fragment",
                    ));
                }
                let root = format!("{}/{region}", base.trim_end_matches('/'));
                (
                    fetch_release_blocking(&format!("{root}/release.json"))?,
                    Some(root),
                )
            }
            Source::Installed(other) => {
                let dir = self.slot_blocking(other, region)?;
                let existing = selection_blocking(&dir, region)?
                    .ok_or_else(|| reject("no installed subscription to reuse"))?;
                (existing.receipt.envelope, None)
            }
        };
        let receipt = Receipt { scope, envelope };
        let verified =
            receipt.verify_blocking(region, &self.keys(region), Admission::Update(None))?;
        check_revision_blocking(&slot, &verified)?;
        let (stored, quota_bytes) = self.budget_blocking()?;
        let mut plan = Plan {
            revision: verified.revision(),
            release_id: verified.id().to_owned(),
            selected_bytes: 0,
            reused_bytes: 0,
            transfer_bytes: 0,
            peak_bytes: stored,
            quota_bytes,
        };
        let objects = self.objects();
        let mut missing = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for (i, art) in verified.manifest.artifacts.iter().enumerate() {
            if !seen.insert(&art.path) {
                continue;
            }
            staging::validate_destination_blocking(&objects, &art.path)?;
            let path = objects.join(&art.path);
            plan.selected_bytes = add(plan.selected_bytes, art.size_bytes)?;
            if path.try_exists().map_err(|e| io(&path, e))? {
                let (size, digest) = hash_file_sha256(&path)?;
                if size == art.size_bytes && digest == art.sha256_hex {
                    archive::check_blocking(&objects, art)?;
                    plan.reused_bytes = add(plan.reused_bytes, size)?;
                    continue;
                }
            }
            plan.transfer_bytes = add(plan.transfer_bytes, art.size_bytes)?;
            missing.push(i);
        }
        plan.peak_bytes = add(plan.peak_bytes, plan.transfer_bytes)?;
        Ok(Update {
            receipt,
            verified,
            publisher,
            missing,
            plan,
        })
    }

    /// Verify release metadata and estimate additional disk and network bytes
    /// without downloading archives or changing any subscription.
    ///
    /// # Errors
    ///
    /// Returns an error on invalid metadata, permissions, paths or unreadable storage.
    pub fn plan_blocking(
        &self,
        app: &str,
        region: &str,
        scope: MapScope,
        source: Source<'_>,
    ) -> Result<Plan, PublishError> {
        Ok(self.prepare_blocking(app, region, scope, source)?.plan)
    }

    /// Subscribe or update. Each verified object can be reused on retry. Only
    /// the final atomic receipt switch changes the active scope and revision.
    ///
    /// # Errors
    ///
    /// Rejects over-budget plans, missing local objects in offline mode, rejected
    /// signatures, concurrent writers and incomplete or corrupt transfers.
    pub fn sync_blocking(
        &self,
        app: &str,
        region: &str,
        scope: MapScope,
        source: Source<'_>,
    ) -> Result<Plan, PublishError> {
        let slot = self.slot_blocking(app, region)?;
        let _writer = self.writer_blocking()?;
        let update = self.prepare_blocking(app, region, scope, source)?;
        if !update.plan.fits() {
            return Err(reject(format!(
                "archive quota exceeded at {} bytes",
                update.plan.peak_bytes
            )));
        }
        let objects = self.objects();
        create_dir_blocking(&objects)?;
        update.fetch_blocking(&objects)?;
        update
            .receipt
            .verify_blocking(region, &self.keys(region), Admission::Update(None))?;
        let record = encode(&Active {
            manifest: &update.verified.manifest,
            earth3d_release: &update.receipt,
        })?;
        create_dir_blocking(&slot)?;
        staging::write_record_blocking(&slot, "manifest.json", record.as_bytes())?;
        Ok(update.plan)
    }
}

impl Update {
    fn fetch_blocking(&self, objects: &Path) -> Result<(), PublishError> {
        for &index in &self.missing {
            let root = self
                .publisher
                .as_deref()
                .ok_or_else(|| reject("missing required offline content"))?;
            let (source, local) = self
                .verified
                .original
                .get(index)
                .zip(self.verified.manifest.artifacts.get(index))
                .ok_or_else(|| reject("missing planned archive"))?;
            let url = download_url(root, &source.path)?;
            let staged = staging::stage_artifact_blocking(local, &url, objects)?;
            staging::install_blocking(staged, &objects.join(&local.path))?;
            archive::check_blocking(objects, local)?;
        }
        Ok(())
    }
}

fn add(a: u64, b: u64) -> Result<u64, PublishError> {
    a.checked_add(b)
        .ok_or_else(|| reject("archive byte count overflow"))
}
