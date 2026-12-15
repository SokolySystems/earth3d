//! The desired tier can outlive a paused transfer. An unsigned preference
//! never grants access to objects or supplies a publisher or verification key.

use serde::Serialize;
use std::{fs, path::Path};

use super::{
    Library, MapScope, Progress, PublishError, Source, Subscription, create_dir_blocking, encode,
    identifier, io, json, read_blocking, selection_blocking, staging, storage, update::Update,
};

pub(super) const FILE: &str = "interest.json";

/// Per-application target and current offline selection. Use
/// [Library::open_blocking] to authenticate a selection for rendering.
#[derive(Debug, Serialize)]
pub struct Interest {
    /// Region identifier requested by the user.
    pub region: String,
    /// Target detail tier, including an uninstalled or paused change.
    pub scope: MapScope,
    /// A target was explicitly queued or its publisher transfer is incomplete.
    /// An update can be pending even when the installed tier matches.
    pub pending: bool,
    /// This app opted into recurring downloads for this tier. The host must
    /// still authorize each step and supply the matching publisher.
    pub automatic: bool,
    /// Last activated selection, if any.
    pub active: Option<Subscription>,
}

/// A client decides how each refresh may obtain resources. Preferences
/// never store publisher addresses, access tokens or other application IDs.
#[derive(Clone, Copy)]
pub enum RefreshSource<'a> {
    /// Only consider complete local objects signed for this client.
    Shared,
    /// Recheck current signed metadata and fetch missing payloads from this base.
    Publisher(&'a str),
}

/// Result for one saved region.
#[derive(Debug, Serialize)]
pub struct Refresh {
    /// Target re-read after taking the writer lock.
    pub scope: MapScope,
    /// None when offline discovery found no usable local release at this tier.
    /// The existing map remains active.
    pub progress: Option<Progress>,
}

fn pending_blocking(slot: &Path) -> Result<Option<MapScope>, PublishError> {
    staging::validate_destination_blocking(slot, FILE)?;
    let path = slot.join(FILE);
    if !path.try_exists().map_err(|e| io(&path, e))? {
        return Ok(None);
    }
    json(&read_blocking(&path)?).map(Some)
}

pub(super) fn save_blocking(slot: &Path, scope: MapScope) -> Result<(), PublishError> {
    staging::validate_destination_blocking(slot, FILE)?;
    create_dir_blocking(slot)?;
    staging::write_record_blocking(slot, FILE, encode(&scope)?.as_bytes())
}

pub(super) fn clear_blocking(slot: &Path) -> Result<bool, PublishError> {
    staging::validate_destination_blocking(slot, FILE)?;
    let path = slot.join(FILE);
    match fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io(&path, e)),
    }
}

pub(super) fn interest_blocking(
    slot: &Path,
    app: &str,
    region: &str,
) -> Result<Option<Interest>, PublishError> {
    let selection = selection_blocking(slot, region)?;
    from_selection_blocking(slot, app, region, selection.as_ref())
}

pub(super) fn from_selection_blocking(
    slot: &Path,
    app: &str,
    region: &str,
    selection: Option<&super::LocalSelection>,
) -> Result<Option<Interest>, PublishError> {
    let active = selection.map(|s| Subscription {
        app: app.to_owned(),
        region: region.to_owned(),
        scope: s.receipt.scope,
        revision: s.revision,
    });
    let pending = pending_blocking(slot)?;
    let scope = pending.or_else(|| active.as_ref().map(|a| a.scope));
    Ok(scope.map(|scope| Interest {
        region: region.to_owned(),
        scope,
        pending: pending.is_some(),
        automatic: super::automatic::follows_blocking(slot, scope),
        active,
    }))
}

impl Library {
    /// Save a desired tier without network access, reserving space or replacing
    /// a usable selection. An explicit refresh performs verification and installation.
    ///
    /// # Errors
    ///
    /// Refuses invalid identifiers, concurrent writers and invalid storage paths.
    pub fn set_interest_blocking(
        &self,
        app: &str,
        region: &str,
        scope: MapScope,
    ) -> Result<(), PublishError> {
        let _writer = self.writer_blocking()?;
        let slot = self.slot_blocking(app, region)?;
        super::automatic::clear_blocking(&slot)?;
        save_blocking(&slot, scope)
    }

    /// Enumerate targets in stable region order. A selection with no pending
    /// preference implicitly requests its installed tier.
    ///
    /// # Errors
    ///
    /// Rejects malformed preferences, inconsistent selections and unreadable paths.
    pub fn interests_blocking(&self, app: &str) -> Result<Vec<Interest>, PublishError> {
        identifier(app)?;
        self.check_root_blocking()?;
        let mut interests = Vec::new();
        for region in storage::directories_blocking(&self.root.join("apps").join(app))? {
            let slot = self.slot_blocking(app, &region)?;
            if let Some(item) = interest_blocking(&slot, app, &region)? {
                interests.push(item);
            }
        }
        Ok(interests)
    }

    /// Reconcile a single saved region on a worker. A removal since enumeration
    /// returns None and cannot recreate a subscription. A tier change takes effect
    /// without a stale caller having to resubmit its list. Subtract actual transfers
    /// from the host's remaining allowance before refreshing another region.
    ///
    /// # Errors
    ///
    /// Fails on invalid paths, corrupt control files, conflicting trusted releases,
    /// quota violations or an unsuccessful publisher update.
    pub fn refresh_blocking(
        &self,
        app: &str,
        region: &str,
        source: RefreshSource<'_>,
        limit: u64,
    ) -> Result<Option<Refresh>, PublishError> {
        let _writer = self.writer_blocking()?;
        let slot = self.slot_blocking(app, region)?;
        let Some(interest) = interest_blocking(&slot, app, region)? else {
            return Ok(None);
        };
        let scope = interest.scope;
        let update = match source {
            RefreshSource::Shared => self.shared_blocking(&slot, region, scope)?,
            RefreshSource::Publisher(base) => {
                Some(self.prepare_blocking(app, region, scope, Source::Publisher(base))?)
            }
        };
        let progress = update
            .map(|u| {
                self.apply_blocking(
                    &slot,
                    region,
                    u,
                    &mut super::mirror::Transfer::publisher(limit),
                )
            })
            .transpose()?;
        Ok(Some(Refresh { scope, progress }))
    }

    fn shared_blocking(
        &self,
        slot: &Path,
        region: &str,
        scope: MapScope,
    ) -> Result<Option<Update>, PublishError> {
        use super::{
            installation::{Admission, Receipt},
            reject,
            update::Objects,
        };
        // Two clients can trust different publishers. Verify before deduplication
        // so a bad signature cannot suppress another client's valid envelope.
        let mut best: Option<Update> = None;
        let mut revisions = std::collections::BTreeMap::new();
        let budget = self.budget_blocking()?;
        for app in storage::directories_blocking(&self.root.join("apps"))? {
            let dir = self.slot_blocking(&app, region)?;
            // Broken foreign metadata has no authority over this client's
            // update. Storage and path errors must still be surfaced.
            let local = match selection_blocking(&dir, region) {
                Ok(Some(local)) => local,
                Ok(None)
                | Err(
                    PublishError::Release(_)
                    | PublishError::Integrity { .. }
                    | PublishError::Json(_),
                ) => continue,
                Err(e) => return Err(e),
            };
            let receipt = Receipt {
                scope,
                envelope: local.receipt.envelope,
            };
            let verified = match receipt.verify_blocking(
                region,
                &self.keys(region),
                Admission::Update(None),
            ) {
                Ok(verified) => verified,
                Err(PublishError::Release(_) | PublishError::Integrity { .. }) => continue,
                Err(e) => return Err(e),
            };
            let rev = verified.revision();
            if let Some(id) = revisions.insert(rev, verified.id().to_owned()) {
                if id != verified.id() {
                    return Err(reject(format!(
                        "conflicting trusted releases for {region} at revision {rev}"
                    )));
                }
                continue;
            }
            if best.as_ref().is_some_and(|b| b.plan.revision > rev) {
                continue;
            }
            let candidate = match self.assess_verified_blocking(
                slot,
                receipt,
                verified,
                None,
                &mut Objects::default(),
                budget,
            ) {
                Ok(update) => update,
                Err(PublishError::Release(_)) => continue,
                Err(e) => return Err(e),
            };
            if candidate.complete() {
                best = Some(candidate);
            }
        }
        Ok(best)
    }
}
