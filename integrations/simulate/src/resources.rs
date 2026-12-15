//! Worker-side controls for the same offline maps used by the flight renderer.
//! An update pass queues identifiers only. The library rechecks each saved tier
//! under its writer lock before allowing a transfer.

use earth3d_publish::{
    PublishError,
    download::release::MapScope,
    library::{AppStorage, Library, LocalMirror, MirrorProgress, Refresh, RefreshSource},
};
use std::collections::VecDeque;

pub(crate) const APP: &str = "simulate";

/// Permission for one worker step. No publisher setting survives the step.
#[derive(Default)]
pub enum ResourceAccess<'a> {
    /// Use only complete, locally available maps accepted by the game's keys.
    #[default]
    Offline,
    /// Explicitly allow an approved local offer, without publisher access.
    #[cfg(feature = "lan")]
    LocalDevices,
    /// The host explicitly permits checking one region at the configured publisher.
    Publisher {
        /// Trusted base directory or HTTPS origin for signed releases.
        base: &'a str,
        /// Maximum archive payload, excluding release metadata and protocol overhead.
        transfer_bytes: u64,
    },
}

/// Outcome attributed to one region, including errors and concurrent removals.
#[derive(Debug)]
pub struct ResourceStep<P = Refresh> {
    /// Identifier from the queue.
    pub region: String,
    /// None when another client removed the target. An offline miss has a
    /// refresh but no progress. A paused transfer reports its next required size.
    pub result: Result<Option<P>, PublishError>,
}

/// A finite pass over saved Simulate resources. Run all I/O on a worker.
/// The host can stop between steps when a flight starts or access changes.
/// Paused transfers, misses and failures are retried on a subsequent pass.
pub struct WorldResources<'a> {
    library: &'a Library,
    queue: VecDeque<String>,
}

impl<'a> WorldResources<'a> {
    /// Start a pass with pending installs and tier changes ahead of update checks.
    /// No archives are opened and no transfer is started.
    ///
    /// # Errors
    ///
    /// Fails if the simulator's local targets cannot be read.
    pub fn load_blocking(library: &'a Library) -> Result<Self, PublishError> {
        let mut targets = library.interests_blocking(APP)?;
        targets.sort_by_key(|target| !target.pending);
        Ok(Self {
            library,
            queue: targets.into_iter().map(|target| target.region).collect(),
        })
    }

    /// Read the storage panel without modifying the queue or contacting a publisher.
    ///
    /// # Errors
    ///
    /// Returns an error for inaccessible storage or inconsistent reference metadata.
    pub fn status_blocking(&self) -> Result<AppStorage, PublishError> {
        self.library.app_storage_blocking(APP)
    }

    /// Save the latest choice and move that region ahead of background checks.
    /// The installed map remains available until a verified replacement is ready.
    ///
    /// # Errors
    ///
    /// Fails for invalid regions, a busy library or an unsuccessful write.
    pub fn request_blocking(&mut self, region: &str, scope: MapScope) -> Result<(), PublishError> {
        self.library.set_interest_blocking(APP, region, scope)?;
        self.queue.retain(|id| id != region);
        self.queue.push_front(region.to_owned());
        Ok(())
    }

    /// Forget both desired tier and active selection. Never purge shared storage.
    ///
    /// # Errors
    ///
    /// Fails for an invalid region, a busy library or an unsuccessful removal.
    pub fn remove_blocking(&mut self, region: &str) -> Result<bool, PublishError> {
        let removed = self.library.remove_blocking(APP, region)?;
        self.queue.retain(|id| id != region);
        Ok(removed)
    }

    /// Allow an authenticated local mirror for one named queued region only.
    /// A change in queue order cannot redirect this permission to another region.
    /// The signed publisher remains responsible for metadata and fallback.
    /// Returns None when the region is not queued. The next step defaults to offline.
    pub fn step_with_mirror_blocking(
        &mut self,
        region: &str,
        base: &str,
        transfer_bytes: u64,
        mirror: &mut dyn LocalMirror,
    ) -> Option<ResourceStep<MirrorProgress>> {
        let index = self.queue.iter().position(|id| id == region)?;
        let region = self.queue.remove(index)?;
        let result =
            self.library
                .refresh_with_mirror_blocking(APP, &region, base, transfer_bytes, mirror);
        Some(ResourceStep { region, result })
    }

    /// Check at most one region, returning None at the end of this pass.
    /// Each check consumes its queue entry even on error so one broken
    /// publisher or oversized archive cannot starve other requests.
    pub fn step_blocking(&mut self, access: ResourceAccess<'_>) -> Option<ResourceStep> {
        let region = self.queue.pop_front()?;
        let (source, limit) = match access {
            ResourceAccess::Offline => (RefreshSource::Shared, 0),
            #[cfg(feature = "lan")]
            ResourceAccess::LocalDevices => (RefreshSource::Shared, 0),
            ResourceAccess::Publisher {
                base,
                transfer_bytes,
            } => (RefreshSource::Publisher(base), transfer_bytes),
        };
        let result = self.library.refresh_blocking(APP, &region, source, limit);
        Some(ResourceStep { region, result })
    }
}

#[cfg(test)]
mod tests;
