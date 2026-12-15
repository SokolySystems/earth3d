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
    Check(String, Arc<AtomicBool>),
}

impl Task {
    pub(super) fn run_blocking(
        self,
        lib: &Library,
        access: ResourceAccess<'_>,
        delay: &mut Duration,
    ) -> Result<String, PublishError> {
        let (region, cancel, base, transfer_bytes) = match (self, access) {
            (Self::Pause(region), _) => {
                lib.unfollow_blocking(APP, &region)?;
                return Ok("AUTOMATIC UPDATES OFF   LOCAL DATA KEPT".into());
            }
            (Self::Follow(region, scope), ResourceAccess::Publisher { base, .. }) => {
                lib.follow_blocking(APP, &region, scope, base)?;
                return Ok("AUTO UPDATE ON   CHECKING SAVED LAYERS".into());
            }
            (
                Self::Check(region, cancel),
                ResourceAccess::Publisher {
                    base,
                    transfer_bytes,
                },
            ) => (region, cancel, base, transfer_bytes),
            _ => return Ok("AUTOMATIC UPDATES PAUSED BY HOST".into()),
        };
        let result = lib.update_followed_blocking(APP, &region, base, transfer_bytes, &cancel);
        let p = match result {
            Err(PublishError::DownloadCancelled) => return Ok("UPDATE INTERRUPTED".into()),
            Ok(None) => return Ok("NO AUTOMATIC TRANSFER".into()),
            Err(e) => return Err(e),
            Ok(Some(p)) => p,
        };
        let name = paint::title(&region, 24);
        let bytes = paint::size(p.transferred_bytes);
        if let Some(required) = p.next_bytes {
            if required > transfer_bytes || p.transferred_bytes == 0 {
                return Ok(format!(
                    "{name}   PAUSED   NEXT PART NEEDS {required} BYTES"
                ));
            }
            *delay = RESUME;
            return Ok(format!("{name}   {bytes} RECEIVED   RESUMING SHORTLY"));
        }
        *delay = REGULAR;
        Ok(format!(
            "{name}   REV {} VERIFIED   {bytes} TRANSFERRED",
            p.plan.revision
        ))
    }
}

#[derive(Default)]
pub(super) struct Schedule {
    pub enabled: bool,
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
        self.next = self
            .due
            .iter()
            .min_by_key(|(_, due)| **due)
            .map(|(id, due)| (id.clone(), *due));
    }

    fn cancel(&self) {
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
    }
}

impl Drop for Schedule {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl ResourcePanel {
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
        self.start(Request::Updates(Task::Check(id.to_owned(), cancel)))
            .map_or(UpdatePoll::Idle, UpdatePoll::Run)
    }
}
