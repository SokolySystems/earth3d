//! Pace the publisher's archive bodies at the reader. TLS and TCP can read
//! ahead. Do not hold a budget lock over a socket read or an archive write.

use super::Library;
use std::{
    io::{self, Read},
    num::NonZeroU64,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

const UNIT: u128 = 1_000_000_000;
const POLL: Duration = Duration::from_millis(50);

/// Shared HTTP archive budget. Clones control the same library session.
/// Metadata, local files and independently governed LAN mirrors bypass it.
#[derive(Default, Clone)]
pub struct DownloadBandwidth(Arc<Shared>);

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    ceiling: Option<NonZeroU64>,
    rate: Option<NonZeroU64>,
    last: Option<Instant>,
    credit: u128,
    closed: bool,
    waited: Duration,
}

impl Library {
    /// Set a user ceiling in archive body bytes per second. Call before
    /// sharing this instance or attaching a frame controller.
    #[must_use]
    pub fn with_download_limit(self, ceiling: NonZeroU64) -> Self {
        let mut s = self.publisher.bandwidth.lock();
        s.ceiling = Some(ceiling);
        s.set(Some(ceiling), Instant::now());
        drop(s);
        self
    }

    /// Control active and subsequent HTTP archive reads from any worker.
    #[must_use]
    pub fn download_bandwidth(&self) -> DownloadBandwidth {
        self.publisher.bandwidth.clone()
    }
}

impl State {
    // At most 1/16 second of idle credit, bounded even on a fast link.
    fn burst(rate: NonZeroU64) -> u128 {
        u128::from(rate.get().div_ceil(16).min(16384)) * UNIT
    }

    fn refill(&mut self, now: Instant) {
        if let Some(rate) = self.rate {
            let last = self.last.replace(now).unwrap_or(now);
            let amount = now
                .saturating_duration_since(last)
                .as_nanos()
                .saturating_mul(u128::from(rate.get()));
            self.credit = self.credit.saturating_add(amount).min(Self::burst(rate));
        }
    }

    fn set(&mut self, rate: Option<NonZeroU64>, now: Instant) {
        self.refill(now);
        self.last = Some(now);
        if let Some(rate) = rate {
            let cap = Self::burst(rate);
            self.credit = if self.rate.is_some() {
                self.credit.min(cap)
            } else {
                cap
            };
        }
        self.rate = rate;
    }

    fn claim(&mut self, requested: usize, now: Instant) -> Result<usize, Duration> {
        let Some(rate) = self.rate else {
            return Ok(requested);
        };
        self.refill(now);
        // Amortize worker wakeups without waiting for a full TLS record.
        let batch = (requested as u128).min(u128::from(rate.get().div_ceil(64).min(8192)));
        if self.credit < batch * UNIT {
            let ns = (batch * UNIT - self.credit).div_ceil(u128::from(rate.get()));
            return Err(Duration::from_nanos(ns as u64).min(POLL));
        }
        let bytes = requested.min((self.credit / UNIT) as usize);
        self.credit -= bytes as u128 * UNIT;
        Ok(bytes)
    }
}

impl DownloadBandwidth {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Effective read rate in bytes per second, or None for unlimited.
    #[must_use]
    pub fn limit(&self) -> Option<NonZeroU64> {
        self.lock().rate
    }

    /// Apply temporary backpressure, clamped by the user ceiling. None
    /// restores that ceiling. Rate changes do not grant fresh burst credit.
    pub fn set_background_limit(&self, rate: Option<NonZeroU64>) {
        let mut s = self.lock();
        let rate = match (s.ceiling, rate) {
            (Some(cap), Some(value)) => Some(value.min(cap)),
            _ => s.ceiling.or(rate),
        };
        if s.rate != rate {
            s.set(rate, Instant::now());
            self.0.changed.notify_all();
        }
    }

    /// Accumulated time spent waiting for credit, separate from socket I/O.
    #[must_use]
    pub fn wait_time(&self) -> Duration {
        self.lock().waited
    }

    /// Permanently stop this session's HTTP archive workers at a read
    /// boundary. This does not cancel an already blocking socket operation.
    pub fn close(&self) {
        self.lock().closed = true;
        self.0.changed.notify_all();
    }

    pub(super) fn closed(&self) -> bool {
        self.lock().closed
    }

    pub(super) fn pace<'a, R: Read + 'a>(
        &self,
        input: R,
        cancel: Option<&'a AtomicBool>,
    ) -> impl Read + 'a + use<'a, R> {
        Paced {
            input,
            bandwidth: self.clone(),
            cancel,
        }
    }

    fn claim_blocking(&self, len: usize, cancel: Option<&AtomicBool>) -> io::Result<(usize, bool)> {
        let mut s = self.lock();
        loop {
            if s.closed || cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                return Err(io::Error::other("archive download cancelled"));
            }
            let now = Instant::now();
            let delay = match s.claim(len, now) {
                Ok(bytes) => return Ok((bytes, s.rate.is_some())),
                Err(delay) => delay,
            };
            (s, _) = self
                .0
                .changed
                .wait_timeout(s, delay)
                .unwrap_or_else(|e| e.into_inner());
            s.waited = s.waited.saturating_add(now.elapsed());
        }
    }
}

struct Paced<'a, R> {
    input: R,
    bandwidth: DownloadBandwidth,
    cancel: Option<&'a AtomicBool>,
}

impl<R: Read> Read for Paced<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let (allowed, reserved) = self.bandwidth.claim_blocking(buf.len(), self.cancel)?;
        let chunk = buf
            .get_mut(..allowed)
            .ok_or_else(|| io::Error::other("invalid bandwidth allowance"))?;
        let result = self.input.read(chunk);
        let unused = allowed - result.as_ref().copied().unwrap_or(0);
        if reserved && unused > 0 {
            let mut s = self.bandwidth.lock();
            if let Some(rate) = s.rate {
                s.credit = (s.credit + unused as u128 * UNIT).min(State::burst(rate));
            }
        }
        result
    }
}
