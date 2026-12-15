//! Frame feedback for a background publisher worker. This never grants
//! network access or changes the renderer's own archive admission policy.
use crate::NativeScenery;
use earth3d_publish::library::{DownloadBandwidth, Library};
use std::{num::NonZeroU64, time::Duration};

#[cfg(test)]
mod tests;

const BUSY: u64 = 62_500;
const START: u64 = 250_000;
const MAX: u64 = 625_000;
const RECOVERY: Duration = Duration::from_millis(500);

/// One controller per library, shared across both eyes and all regions.
/// Keep it for the flight and drop it to restore the configured user ceiling.
/// The 0.5–5 Mbps window applies to HTTP archive bodies. Local tiles,
/// metadata and authenticated LAN transfers have independent budgets.
pub struct FlightDownloads {
    bandwidth: DownloadBandwidth,
    target: Duration,
    healthy: Duration,
    requested: u64,
}

impl FlightDownloads {
    /// Begin at 2 Mbps or the user's lower ceiling. A zero target selects
    /// the nominal desktop frame duration.
    #[must_use]
    pub fn new(library: &Library, target: Duration) -> Self {
        let bandwidth = library.download_bandwidth();
        bandwidth.set_background_limit(NonZeroU64::new(START));
        Self {
            bandwidth,
            target: if target.is_zero() {
                Duration::from_nanos(16_666_667)
            } else {
                target
            },
            healthy: Duration::ZERO,
            requested: START,
        }
    }

    /// Submit once per completed frame or stereo pair, using host work time
    /// including GPU work but excluding deliberate presentation waits.
    /// Defer recovery until the scene has spare time and no waiting tiles.
    pub fn after_frame(&mut self, scene: &NativeScenery, work: Duration) {
        let busy = scene
            .city_admission()
            .is_some_and(|c| c.waiting != 0 || c.oversized || c.recovery || c.rate_limited)
            || scene
                .scenery_stats()
                .is_some_and(|s| s.resident_overage != 0 || s.upload_overage != 0);
        self.update(work, busy);
    }

    fn update(&mut self, work: Duration, busy: bool) {
        let next = if busy || work > self.target {
            BUSY
        } else if work > self.target - self.target / 8 {
            self.healthy = Duration::ZERO;
            return;
        } else {
            // Count complete frames, so a long stall or suspended game can
            // never count as spare time and abruptly restart a large transfer.
            self.healthy = self.healthy.saturating_add(self.target.min(RECOVERY / 2));
            if self.healthy < RECOVERY {
                return;
            }
            (self.requested * 2).min(MAX)
        };
        self.healthy = Duration::ZERO;
        if self.requested != next {
            self.requested = next;
            self.bandwidth.set_background_limit(NonZeroU64::new(next));
        }
    }
}

impl Drop for FlightDownloads {
    fn drop(&mut self) {
        self.bandwidth.set_background_limit(None);
    }
}
