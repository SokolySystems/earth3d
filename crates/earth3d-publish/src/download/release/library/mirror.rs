//! A local mirror can supply payload bytes, never release metadata or permissions.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use super::super::{ArtifactRecord, Usage, VerifiedMap, chunks::BYTES, digest};
use super::{Library, LocalShare, MapScope, Progress, PublishError, Source};

/// Optional host-provided, authenticated local transport. Keep reads bounded
/// by the supplied buffer and a short deadline. Report all received payload
/// bytes, including short responses, or zero on a miss or loss of consent.
/// Never reenter the destination library's writer from this callback.
pub trait LocalMirror {
    /// A local cancellation ends the installation step, including publisher
    /// fallback. A peer disconnect alone is a recoverable miss.
    fn cancelled(&self) -> bool {
        false
    }

    /// Restrict reusable devices to the app that selected them. By default the
    /// host supplies a single-use mirror for an already authorized step.
    fn permits_app(&self, _app: &str) -> bool {
        true
    }

    /// Filter locally before a request. A paired device may offer just one object.
    fn offers(&self, _sha256: &str) -> bool {
        true
    }

    /// Fill at most one block, identified only by archive digest and block number.
    fn read_blocking(&mut self, sha256: &str, index: u64, dst: &mut [u8]) -> usize;
}

impl LocalMirror for LocalShare<'_> {
    fn read_blocking(&mut self, sha256: &str, index: u64, dst: &mut [u8]) -> usize {
        let Ok(bytes) = self.read_chunk_blocking(sha256, index) else {
            return 0;
        };
        if bytes.len() != dst.len() {
            return 0;
        }
        dst.copy_from_slice(&bytes);
        bytes.len()
    }
}

/// One installation step. Transferred bytes include rejected mirror data.
/// Publisher payload equals total transferred minus both mirror counters.
#[derive(Debug, serde::Serialize)]
pub struct MirrorProgress {
    /// Effective tier read under the library writer lock.
    pub scope: MapScope,
    /// Selection and transfer progress including any fallback.
    pub progress: Progress,
    /// Mirror bytes matching the independently verified release.
    pub accepted_bytes: u64,
    /// Unusable mirror bytes charged to the same download allowance.
    pub rejected_bytes: u64,
    /// Block lookups, including misses, short responses and rejected data.
    pub mirror_requests: u64,
    /// Independently verified responses to mirror lookups.
    pub mirror_hits: u64,
    /// Archive reads opened at the publisher. Excludes release metadata.
    pub publisher_requests: u64,
    /// Bytes served by the publisher, excluding release metadata.
    pub publisher_bytes: u64,
    /// Combined wall time spent waiting on local mirror responses, in microseconds.
    pub mirror_us: u128,
    /// Whole step including planning, rehashing, metadata and activation, in microseconds.
    pub elapsed_us: u128,
}

impl Library {
    /// Try an explicitly selected local mirror for eligible missing blocks
    /// before the publisher. Metadata always comes from the publisher. A
    /// failed block disables the mirror for the rest of this archive in this
    /// step. Resume with the publisher alone if the mirror stays unreliable.
    /// Regular offline adoption and refresh never consult this transport.
    ///
    /// # Errors
    ///
    /// Same as [Self::sync_limited_blocking]. Invalid mirror data can only
    /// consume the bounded allowance, never activate an unverified object.
    pub fn sync_with_mirror_blocking(
        &self,
        app: &str,
        region: &str,
        scope: MapScope,
        publisher: &str,
        limit: u64,
        mirror: &mut dyn LocalMirror,
    ) -> Result<MirrorProgress, PublishError> {
        self.mirror_step_blocking(app, region, Some(scope), publisher, limit, mirror)?
            .ok_or_else(|| super::reject("missing explicit subscription target"))
    }

    /// Check one saved region with a host-selected mirror for this call only.
    /// Read the latest tier under the writer lock. Removed targets return None
    /// without contacting either source. No peer or publisher address is stored.
    ///
    /// # Errors
    ///
    /// Same as [Self::sync_with_mirror_blocking], plus invalid preferences.
    pub fn refresh_with_mirror_blocking(
        &self,
        app: &str,
        region: &str,
        publisher: &str,
        limit: u64,
        mirror: &mut dyn LocalMirror,
    ) -> Result<Option<MirrorProgress>, PublishError> {
        self.mirror_step_blocking(app, region, None, publisher, limit, mirror)
    }

    fn mirror_step_blocking(
        &self,
        app: &str,
        region: &str,
        requested: Option<MapScope>,
        publisher: &str,
        limit: u64,
        mirror: &mut dyn LocalMirror,
    ) -> Result<Option<MirrorProgress>, PublishError> {
        let started = Instant::now();
        let _writer = self.writer_blocking()?;
        let slot = self.slot_blocking(app, region)?;
        let scope = if let Some(scope) = requested {
            scope
        } else if let Some(target) = super::interest::interest_blocking(&slot, app, region)? {
            target.scope
        } else {
            return Ok(None);
        };
        let mut transfer = Transfer::publisher(limit);
        transfer.mirror = Some(mirror).filter(|device| device.permits_app(app));
        transfer.check()?;
        let update = self.prepare_blocking(app, region, scope, Source::Publisher(publisher))?;
        let progress = self.apply_blocking(&slot, region, update, &mut transfer)?;
        Ok(Some(transfer.finish(scope, progress, started)))
    }
}

pub(super) struct Transfer<'a> {
    pub remaining: u64,
    pub(super) cancel: Option<&'a AtomicBool>,
    mirror: Option<&'a mut dyn LocalMirror>,
    eligible: bool,
    accepted: u64,
    rejected: u64,
    requests: u64,
    hits: u64,
    publisher_requests: u64,
    wait: Duration,
}

impl<'a> Transfer<'a> {
    pub fn finish(self, scope: MapScope, progress: Progress, started: Instant) -> MirrorProgress {
        MirrorProgress {
            scope,
            publisher_bytes: progress.transferred_bytes - self.accepted - self.rejected,
            mirror_requests: self.requests,
            mirror_hits: self.hits,
            publisher_requests: self.publisher_requests,
            mirror_us: self.wait.as_micros(),
            elapsed_us: started.elapsed().as_micros(),
            progress,
            accepted_bytes: self.accepted,
            rejected_bytes: self.rejected,
        }
    }

    pub fn cancellable(
        remaining: u64,
        cancel: &'a AtomicBool,
        mirror: Option<&'a mut dyn LocalMirror>,
    ) -> Self {
        Self {
            cancel: Some(cancel),
            mirror,
            ..Self::publisher(remaining)
        }
    }

    pub fn publisher(remaining: u64) -> Self {
        Self {
            remaining,
            mirror: None,
            cancel: None,
            eligible: false,
            accepted: 0,
            rejected: 0,
            requests: 0,
            hits: 0,
            publisher_requests: 0,
            wait: Duration::ZERO,
        }
    }

    pub fn check(&self) -> Result<(), PublishError> {
        if self.cancel.is_some_and(|c| c.load(Ordering::Acquire))
            || self.mirror.as_ref().is_some_and(|m| m.cancelled())
        {
            return Err(PublishError::DownloadCancelled);
        }
        Ok(())
    }

    pub fn count_publisher_request(&mut self) {
        self.publisher_requests = self.publisher_requests.wrapping_add(1);
    }

    pub fn select(&mut self, map: &VerifiedMap, art: &ArtifactRecord) {
        self.eligible = self.mirror.is_some()
            && art.kind != earth3d_core::ArtifactKind::Landmark
            && map.allows(art.kind, Usage::PeerShare)
            && self
                .mirror
                .as_ref()
                .is_some_and(|m| m.offers(&art.sha256_hex));
    }

    pub fn try_blocking(
        &mut self,
        meter: &super::traffic::Meter,
        art: &ArtifactRecord,
        offset: u64,
        length: u64,
        expected: &str,
    ) -> Option<Vec<u8>> {
        if !self.eligible || length > self.remaining || length > BYTES {
            return None;
        }
        let mut bytes = vec![0; length as usize];
        let start = Instant::now();
        let n = self
            .mirror
            .as_mut()?
            .read_blocking(&art.sha256_hex, offset / BYTES, &mut bytes);
        let wait = start.elapsed();
        self.wait = self.wait.saturating_add(wait);
        self.requests = self.requests.wrapping_add(1);
        let received = (n as u64).min(length);
        self.remaining -= received;
        let accepted = n == bytes.len() && digest(&bytes) == expected;
        meter.mirror(received, accepted, wait);
        if accepted {
            self.hits = self.hits.wrapping_add(1);
            self.accepted += received;
            return Some(bytes);
        }
        self.eligible = false;
        self.rejected += received;
        None
    }
}
