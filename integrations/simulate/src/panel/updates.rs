//! Per-region timers run only when the host grants background access.
//! The clock and queue never touch the archive store on the render thread.

#[cfg(test)]
mod tests;
use super::*;
use crate::resources::APP;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub(super) const BACKOFF: Duration = Duration::from_secs(300);
const REGULAR: Duration = Duration::from_secs(6 * 3600);
const RESUME: Duration = Duration::from_secs(2);

/// Next event for an idle host. A game can suspend checks during flight without
/// discarding the user's choices.
pub enum UpdatePoll {
    /// Nothing to schedule until another panel or host event.
    Idle,
    /// Wake the host at this time without polling each frame.
    Wake(Instant),
    /// Send this job to the same worker as a button click.
    Run(PanelJob),
}

pub(super) enum Task {
    Follow(String, MapScope),
    Pause(String),
    Check(String, Check),
}

pub(super) struct Check {
    cancel: Arc<AtomicBool>,
    #[cfg(feature = "lan")]
    nas: Option<(std::path::PathBuf, Arc<rustls::crypto::CryptoProvider>)>,
}

impl Check {
    fn run_blocking(
        &self,
        lib: &Library,
        region: &str,
        base: &str,
        limit: u64,
    ) -> Result<Option<earth3d_publish::library::MirrorProgress>, PublishError> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(PublishError::DownloadCancelled);
        }
        #[cfg(feature = "lan")]
        let mut local = self.nas.as_ref().and_then(|(dir, provider)| {
            crate::lan::DeviceRegistry::open_blocking(dir, false)
                .ok()?
                .preferred_blocking(APP, provider.clone(), Duration::from_secs(3))
                .ok()
        });
        #[cfg(feature = "lan")]
        let mirror = local
            .as_mut()
            .map(|m| m as &mut dyn earth3d_publish::library::LocalMirror);
        #[cfg(not(feature = "lan"))]
        let mirror = None;
        lib.update_followed_with_mirror_blocking(APP, region, base, limit, &self.cancel, mirror)
    }
}

fn delivery(report: &earth3d_publish::library::MirrorProgress) -> String {
    if report.mirror_requests == 0 {
        format!(
            "{} TRANSFERRED",
            paint::size(report.progress.transferred_bytes)
        )
    } else {
        format!(
            "STEP   NAS {}   ORIGIN {}",
            paint::size(report.accepted_bytes),
            paint::size(report.publisher_bytes)
        )
    }
}

impl Task {
    pub(super) fn run_blocking(
        self,
        lib: &Library,
        access: ResourceAccess<'_>,
        delay: &mut Duration,
        #[cfg(feature = "lan")] device_transfer: &mut Option<
            Box<earth3d_publish::library::MirrorProgress>,
        >,
    ) -> Result<String, PublishError> {
        let (region, check, base, transfer_bytes) = match (self, access) {
            (Self::Pause(region), _) => {
                lib.unfollow_blocking(APP, &region)?;
                return Ok("AUTOMATIC UPDATES OFF   LOCAL DATA KEPT".into());
            }
            (Self::Follow(region, scope), ResourceAccess::Publisher { base, .. }) => {
                lib.follow_blocking(APP, &region, scope, base)?;
                return Ok("AUTO UPDATE ON   CHECKING SAVED LAYERS".into());
            }
            (
                Self::Check(region, check),
                ResourceAccess::Publisher {
                    base,
                    transfer_bytes,
                },
            ) => (region, check, base, transfer_bytes),
            _ => return Ok("AUTOMATIC UPDATES PAUSED BY HOST".into()),
        };
        let result = check.run_blocking(lib, &region, base, transfer_bytes);
        let report = match result {
            Err(PublishError::DownloadCancelled) => return Ok("UPDATE INTERRUPTED".into()),
            Ok(None) => return Ok("NO AUTOMATIC TRANSFER".into()),
            Err(e) => return Err(e),
            Ok(Some(p)) => p,
        };
        let message = Self::notice(&report, &region, transfer_bytes, delay);
        #[cfg(feature = "lan")]
        if report.mirror_requests > 0 {
            *device_transfer = Some(Box::new(report));
        }
        Ok(message)
    }

    fn notice(
        report: &earth3d_publish::library::MirrorProgress,
        region: &str,
        transfer_bytes: u64,
        delay: &mut Duration,
    ) -> String {
        let name = paint::title(region, 21);
        let bytes = delivery(report);
        let p = &report.progress;
        if let Some(required) = p.next_bytes {
            if report.rejected_bytes > 0 && required <= transfer_bytes {
                *delay = RESUME;
                return format!("{name}   NAS BLOCK REJECTED   RESUMING FROM ORIGIN");
            }
            if required > transfer_bytes || p.transferred_bytes == 0 {
                return format!("{name}   PAUSED   NEXT PART NEEDS {required} BYTES");
            }
            *delay = RESUME;
            return format!("{name}   {bytes}   RESUMING SHORTLY");
        }
        *delay = REGULAR;
        format!("{name}   REV {} VERIFIED   {bytes}", p.plan.revision)
    }
}

#[derive(Default)]
pub(super) struct Schedule {
    pub enabled: bool,
    #[cfg(feature = "lan")]
    registry: Option<std::path::PathBuf>,
    #[cfg(feature = "lan")]
    direct: std::collections::BTreeSet<String>,
    pub active: Option<(String, Arc<AtomicBool>)>,
    pub pause: Option<String>,
    due: BTreeMap<String, Instant>,
    next: Option<(String, Instant)>,
}

impl Schedule {
    pub(super) fn finish(&mut self, result: &Result<PanelSnapshot, PublishError>) {
        let Some((region, _)) = self.active.take() else {
            return;
        };
        let delay = result.as_ref().map_or(BACKOFF, |s| s.delay);
        // A bad block can consume an entire step. Do not keep paying for
        // that same miss on every resume while a publisher is available.
        #[cfg(feature = "lan")]
        if delay == REGULAR {
            self.direct.remove(&region);
        } else if result
            .as_ref()
            .ok()
            .and_then(|s| s.device_transfer.as_ref())
            .is_some_and(|r| r.mirror_requests > r.mirror_hits)
        {
            self.direct.insert(region.clone());
        }
        self.due.insert(region, Instant::now() + delay);
    }

    // Rebuild on inventory changes, keeping normal dispatch independent of the
    // number of subscriptions and allocations out of pointer motion events.
    pub(super) fn reconcile(&mut self, rows: &BTreeMap<String, Entry>) {
        let now = Instant::now();
        let mut previous = std::mem::take(&mut self.due);
        self.due = rows
            .iter()
            .filter(|(_, entry)| entry.saved.as_ref().is_some_and(|s| s.interest.automatic))
            .map(|(id, _)| (id.clone(), previous.remove(id).unwrap_or(now)))
            .collect();
        #[cfg(feature = "lan")]
        self.direct.retain(|region| self.due.contains_key(region));
        self.next = self
            .due
            .iter()
            .min_by_key(|(_, due)| **due)
            .map(|(id, due)| (id.clone(), *due));
    }

    pub(super) fn cancel(&self) {
        if let Some((_, stop)) = &self.active {
            stop.store(true, Ordering::Release);
        }
    }

    pub(super) fn pause_active(&mut self) {
        self.cancel();
        self.pause = self.active.as_ref().map(|(region, _)| region.clone());
    }

    pub(super) fn reset(&mut self, region: &str) {
        self.due.remove(region);
        #[cfg(feature = "lan")]
        self.direct.remove(region);
    }
}

impl Drop for Schedule {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl ResourcePanel {
    /// Allow the worker to read a local NAS preference for Simulate. A device
    /// must also be enrolled, selected for this app, and permitted by the host.
    /// No directory is created and no automatic update is enabled here.
    #[cfg(feature = "lan")]
    pub fn set_update_registry(&mut self, registry: Option<std::path::PathBuf>) {
        if self.updates.registry != registry {
            self.updates.cancel();
            self.updates.registry = registry;
            self.updates.direct.clear();
        }
    }

    /// Enable recurring checks for explicitly opted-in tiers. Revoke on offline,
    /// metered, low-power or flight transitions. Revocation stops the current
    /// job at a transfer boundary without clearing saved preferences.
    pub fn set_update_access(&mut self, allowed: bool) {
        if !allowed {
            self.updates.cancel();
        }
        if self.updates.enabled != allowed {
            self.hits.clear();
            self.updates.enabled = allowed;
        }
    }

    /// Persist an explicit stop if the window closed before the event loop
    /// could dispatch it. Revoke access and join the worker before calling.
    ///
    /// # Errors
    ///
    /// Returns storage errors if the user's pause could not be saved.
    pub fn flush_update_stop_blocking(&mut self, library: &Library) -> Result<(), PublishError> {
        if let Some(region) = &self.updates.pause {
            library.unfollow_blocking(APP, region)?;
            self.updates.pause = None;
        }
        Ok(())
    }

    /// Called from the host event loop after input or worker completion. Only
    /// one step can be outstanding. A pause takes priority even when offline.
    pub fn poll_updates(&mut self, now: Instant) -> UpdatePoll {
        if self.busy || self.confirm {
            return UpdatePoll::Idle;
        }
        #[cfg(feature = "lan")]
        if self.devices.open() {
            return UpdatePoll::Idle;
        }
        if let Some(region) = self.updates.pause.take() {
            return self
                .start(Request::Updates(Task::Pause(region)))
                .map_or(UpdatePoll::Idle, UpdatePoll::Run);
        }
        if !self.updates.enabled || self.status.is_none() {
            return UpdatePoll::Idle;
        }
        let Some((id, due)) = &self.updates.next else {
            return UpdatePoll::Idle;
        };
        let due = *due;
        if due > now {
            return UpdatePoll::Wake(due);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.updates.active = Some((id.to_owned(), cancel.clone()));
        let check = Check {
            cancel,
            #[cfg(feature = "lan")]
            nas: self
                .updates
                .registry
                .as_ref()
                .filter(|_| !self.updates.direct.contains(id))
                .zip(self.devices.host.as_ref().filter(|n| n.conditions.idle))
                .map(|(dir, host)| (dir.clone(), host.provider.clone())),
        };
        self.start(Request::Updates(Task::Check(id.to_owned(), check)))
            .map_or(UpdatePoll::Idle, UpdatePoll::Run)
    }
}
