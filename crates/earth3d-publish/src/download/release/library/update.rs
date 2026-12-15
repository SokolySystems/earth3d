//! Admission and transfer share the same signed selection. A plan never
//! authorizes a subsequent update without rechecking the live library.

use std::path::Path;

use serde::Serialize;

use super::super::{VerifiedMap, archive, hash_file_sha256};
use super::mirror::Transfer;
use super::ranges::Ranges;
use super::{
    Library, MapScope, PublishError, create_dir_blocking, encode,
    installation::{Active, Admission, Receipt, check_revision_blocking},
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
    /// Extra space needed to assemble new objects, including locally copied chunks.
    pub additional_bytes: u64,
    /// Conservative peak including older versions and replacement staging.
    pub peak_bytes: u64,
    /// Current library-wide limit.
    pub quota_bytes: Option<u64>,
}

impl Plan {
    /// A pure reference change needs no additional archive space.
    #[must_use]
    pub fn fits(&self) -> bool {
        (self.additional_bytes == 0 && self.transfer_bytes == 0)
            || self
                .quota_bytes
                .is_none_or(|limit| self.peak_bytes <= limit)
    }
}

/// Result of one bounded download. Only a complete transfer activates the subscription.
#[derive(Debug, Serialize)]
pub struct Progress {
    /// Forecast at the beginning of this call.
    pub plan: Plan,
    /// Newly fetched archive payload. Excludes release metadata and protocol overhead.
    pub transferred_bytes: u64,
    /// Size of the next indivisible range or whole object in transfer order.
    /// None means that all archives have been verified and the selection activated.
    pub next_bytes: Option<u64>,
}

#[derive(Default)]
pub(super) struct Objects(std::collections::BTreeMap<String, (earth3d_core::ArtifactKind, u64)>);

impl Objects {
    pub(super) fn insert(
        &mut self,
        art: &earth3d_core::ArtifactRecord,
    ) -> Result<bool, PublishError> {
        let spec = (art.kind, art.size_bytes);
        match self.0.insert(art.path.clone(), spec) {
            None => Ok(true),
            Some(old) if old == spec => Ok(false),
            Some(_) => Err(reject(format!("inconsistent shared object {}", art.path))),
        }
    }
}

pub(super) struct Update {
    receipt: Receipt,
    verified: VerifiedMap,
    publisher: Option<String>,
    missing: Vec<(usize, Option<Ranges>)>,
    pub(super) plan: Plan,
}

impl Library {
    pub(super) fn prepare_blocking(
        &self,
        app: &str,
        region: &str,
        scope: MapScope,
        source: Source<'_>,
    ) -> Result<Update, PublishError> {
        let slot = self.slot_blocking(app, region)?;
        let (envelope, publisher, candidate) = match source {
            Source::Publisher(base) => {
                if base.is_empty() || base.contains(['?', '#']) {
                    return Err(reject(
                        "expected a publisher directory without query or fragment",
                    ));
                }
                let root = format!("{}/{region}", base.trim_end_matches('/'));
                let (envelope, candidate) = self
                    .publisher
                    .release_blocking(&format!("{root}/release.json"))?;
                (envelope, Some(root), candidate)
            }
            Source::Installed(other) => {
                let dir = self.slot_blocking(other, region)?;
                let existing = selection_blocking(&dir, region)?
                    .ok_or_else(|| reject("no installed subscription to reuse"))?;
                (existing.receipt.envelope, None, None)
            }
        };
        let update = self.assess_blocking(
            &slot,
            region,
            Receipt { scope, envelope },
            publisher,
            &mut Objects::default(),
            self.budget_blocking()?,
        )?;
        if let Some(verified) = candidate {
            self.publisher.remember(verified);
        }
        Ok(update)
    }

    pub(super) fn assess_blocking(
        &self,
        slot: &Path,
        region: &str,
        receipt: Receipt,
        publisher: Option<String>,
        objects: &mut Objects,
        (stored, quota_bytes): (u64, Option<u64>),
    ) -> Result<Update, PublishError> {
        let verified =
            receipt.verify_blocking(region, &self.keys(region), Admission::Update(None))?;
        self.assess_verified_blocking(
            slot,
            receipt,
            verified,
            publisher,
            objects,
            (stored, quota_bytes),
        )
    }

    pub(super) fn assess_verified_blocking(
        &self,
        slot: &Path,
        receipt: Receipt,
        verified: VerifiedMap,
        publisher: Option<String>,
        objects: &mut Objects,
        (stored, quota_bytes): (u64, Option<u64>),
    ) -> Result<Update, PublishError> {
        let region = verified.manifest.region_id.as_str();
        check_revision_blocking(slot, &verified)?;
        let plan = Plan {
            revision: verified.revision(),
            release_id: verified.id().to_owned(),
            selected_bytes: 0,
            reused_bytes: 0,
            transfer_bytes: 0,
            additional_bytes: 0,
            peak_bytes: stored,
            quota_bytes,
        };
        // A revoked or unavailable prior selection is never needed for a clean install.
        let previous = if verified.chunks.is_empty() {
            None
        } else {
            super::installation::read_selection_blocking(slot, &self.keys(region), region).ok()
        };
        let mut update = Update {
            receipt,
            verified,
            publisher,
            missing: Vec::new(),
            plan,
        };
        update.inspect_blocking(&self.objects(), previous.as_ref(), objects)?;
        Ok(update)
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
        let progress = self.sync_limited_blocking(app, region, scope, source, u64::MAX)?;
        if progress.next_bytes.is_some() {
            return Err(reject("archive transfer exceeded representable size"));
        }
        Ok(progress.plan)
    }

    /// Fetch at most `limit` archive payload bytes and pause before the next
    /// indivisible range. Repeat with the same selection to resume. The signed
    /// release is rechecked each time and is outside the payload allowance.
    /// Once a publisher transfer is admitted the requested tier is saved
    /// for [Self::refresh_blocking], even on a first-install interruption.
    ///
    /// # Errors
    ///
    /// Same as [`Self::sync_blocking`]. Verified ranges survive network errors.
    pub fn sync_limited_blocking(
        &self,
        app: &str,
        region: &str,
        scope: MapScope,
        source: Source<'_>,
        limit: u64,
    ) -> Result<Progress, PublishError> {
        let slot = self.slot_blocking(app, region)?;
        let _writer = self.writer_blocking()?;
        let update = self.prepare_blocking(app, region, scope, source)?;
        self.apply_blocking(&slot, region, update, &mut Transfer::publisher(limit))
    }

    pub(super) fn apply_blocking(
        &self,
        slot: &Path,
        region: &str,
        update: Update,
        transfer: &mut Transfer<'_>,
    ) -> Result<Progress, PublishError> {
        transfer.check()?;
        if !update.plan.fits() {
            return Err(reject(format!(
                "archive quota exceeded at {} bytes",
                update.plan.peak_bytes
            )));
        }
        let objects = self.objects();
        create_dir_blocking(&objects)?;
        // Do not authorize a later publisher download for a failed
        // local-only adoption. Publisher transfers can pause before activation.
        staging::validate_destination_blocking(slot, super::interest::FILE)?;
        if update.publisher.is_some() && !update.complete() {
            super::automatic::check_scope_blocking(slot, update.receipt.scope)?;
            super::interest::save_blocking(slot, update.receipt.scope)?;
        }
        let limit = transfer.remaining;
        let result = update.fetch_blocking(&objects, transfer, &self.publisher);
        transfer.check()?;
        let next_bytes = result?;
        if next_bytes.is_none() {
            update.activate_blocking(slot, region, &self.keys(region))?;
            super::interest::clear_blocking(slot)?;
        }
        Ok(Progress {
            plan: update.plan,
            transferred_bytes: limit - transfer.remaining,
            next_bytes,
        })
    }
}

impl Update {
    pub(super) fn complete(&self) -> bool {
        self.missing.is_empty()
    }

    pub(super) fn into_request(
        self,
        costs: &mut std::collections::BTreeMap<String, u64>,
    ) -> (Receipt, Option<String>) {
        for (index, ranges) in self.missing {
            if let Some(art) = self.verified.manifest.artifacts.get(index) {
                costs.insert(
                    art.path.clone(),
                    ranges.map_or(art.size_bytes, |r| r.additional),
                );
            }
        }
        (self.receipt, self.publisher)
    }

    pub(super) fn activate_blocking(
        &self,
        slot: &Path,
        region: &str,
        keys: &Path,
    ) -> Result<(), PublishError> {
        self.receipt
            .verify_blocking(region, keys, Admission::Update(None))?;
        let record = encode(&Active {
            manifest: &self.verified.manifest,
            earth3d_release: &self.receipt,
        })?;
        create_dir_blocking(slot)?;
        super::automatic::check_scope_blocking(slot, self.receipt.scope)?;
        staging::write_record_blocking(slot, "manifest.json", record.as_bytes())?;
        Ok(())
    }

    fn inspect_blocking(
        &mut self,
        objects: &Path,
        previous: Option<&VerifiedMap>,
        seen: &mut Objects,
    ) -> Result<(), PublishError> {
        let plan = &mut self.plan;
        for (i, art) in self.verified.manifest.artifacts.iter().enumerate() {
            if !seen.insert(art)? {
                continue;
            }
            staging::validate_destination_blocking(objects, &art.path)?;
            let path = objects.join(&art.path);
            plan.selected_bytes = add(plan.selected_bytes, art.size_bytes)?;
            if path.try_exists().map_err(|e| io(&path, e))? {
                let (size, digest) = hash_file_sha256(&path)?;
                if size == art.size_bytes && digest == art.sha256_hex {
                    archive::check_blocking(objects, art)?;
                    plan.reused_bytes = add(plan.reused_bytes, size)?;
                    continue;
                }
            }
            let ranges = if let Some(hashes) = self.verified.chunks.get(&art.sha256_hex)
                && art.kind != earth3d_core::ArtifactKind::Landmark
            {
                let old = previous
                    .and_then(|map| map.manifest.artifacts.iter().find(|a| a.kind == art.kind));
                Some(Ranges::inspect_blocking(objects, art, hashes, old)?)
            } else {
                None
            };
            let transfer = ranges.as_ref().map_or(art.size_bytes, |r| r.transfer);
            let extra = ranges.as_ref().map_or(art.size_bytes, |r| r.additional);
            plan.reused_bytes = add(plan.reused_bytes, art.size_bytes - transfer)?;
            plan.transfer_bytes = add(plan.transfer_bytes, transfer)?;
            plan.additional_bytes = add(plan.additional_bytes, extra)?;
            self.missing.push((i, ranges));
        }
        plan.peak_bytes = add(plan.peak_bytes, plan.additional_bytes)?;
        Ok(())
    }

    pub(super) fn fetch_blocking(
        &self,
        objects: &Path,
        transfer: &mut Transfer<'_>,
        client: &super::publisher::Client,
    ) -> Result<Option<u64>, PublishError> {
        for (index, ranges) in &self.missing {
            let root = self
                .publisher
                .as_deref()
                .ok_or_else(|| reject("missing required offline content"))?;
            let (source, local) = self
                .verified
                .original
                .get(*index)
                .zip(self.verified.manifest.artifacts.get(*index))
                .ok_or_else(|| reject("missing planned archive"))?;
            let url =
                super::publisher::archive_url(root, self.verified.publisher_path(source, local))?;
            transfer.check()?;
            transfer.select(&self.verified, local);
            if let Some(ranges) = ranges {
                if let Some(next) = ranges.fetch_blocking(objects, local, &url, transfer, client)? {
                    return Ok(Some(next));
                }
                continue;
            }
            let staged = if let Some(block) =
                transfer.try_blocking(&client.meter, local, 0, local.size_bytes, &local.sha256_hex)
            {
                staging::stage_reader_blocking(local, block.as_slice(), objects)?
            } else {
                transfer.check()?;
                if transfer.remaining < local.size_bytes {
                    return Ok(Some(local.size_bytes));
                }
                transfer.count_publisher_request();
                transfer.remaining -= local.size_bytes;
                let reader = super::publisher::open_blocking(
                    client,
                    &url,
                    0..local.size_bytes,
                    local.size_bytes,
                    transfer.cancel,
                )?;
                staging::stage_reader_blocking(local, reader, objects)?
            };
            staging::install_blocking(staged, &objects.join(&local.path))?;
            archive::check_blocking(objects, local)?;
        }
        Ok(None)
    }
}

pub(super) fn add(a: u64, b: u64) -> Result<u64, PublishError> {
    a.checked_add(b)
        .ok_or_else(|| reject("archive byte count overflow"))
}
