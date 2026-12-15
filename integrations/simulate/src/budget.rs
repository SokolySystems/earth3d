//! Admission control for local PMTiles reads, shared across regions and views.

use std::sync::{
    Arc,
    atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
};

use sim_maplibre::CockpitDeviceTier;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Snapshot of archive work since this budget was created. Fields are sampled
/// independently. Decoded tiles and GPU allocations belong to the renderer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadStats {
    /// Completed reads, including headers and directories.
    pub reads: u64,
    /// Compressed and metadata bytes successfully read from disk or the OS cache.
    pub bytes: u64,
    /// Requests refused by this budget or failed disk reads.
    pub failed: u64,
    /// Maximum simultaneous admitted read tasks.
    pub peak_reads: usize,
    /// Maximum reserved buffer bytes, including copies for batched delivery.
    pub peak_bytes: usize,
}

struct State {
    #[cfg(test)]
    ranges: std::sync::OnceLock<std::sync::mpsc::SyncSender<(String, u64, u64)>>,
    workers: Arc<Semaphore>,
    bytes: Arc<Semaphore>,
    capacity: u32,
    reads: AtomicU64,
    transferred: AtomicU64,
    failed: AtomicU64,
    active_reads: AtomicUsize,
    active_bytes: AtomicUsize,
    peak_reads: AtomicUsize,
    peak_bytes: AtomicUsize,
}

/// Clone this handle into each preview sharing a disk and memory budget.
/// Requests wait asynchronously before spawning workers or allocating buffers.
#[derive(Clone)]
pub struct ReadBudget(Arc<State>);

impl ReadBudget {
    /// Returns `None` for zero limits or limits unsupported on the host.
    #[must_use]
    pub fn new(max_reads: usize, max_bytes: u32) -> Option<Self> {
        if !(1..=Semaphore::MAX_PERMITS).contains(&max_reads)
            || !(1..=Semaphore::MAX_PERMITS).contains(&(max_bytes as usize))
        {
            return None;
        }
        Some(Self::create(max_reads, max_bytes))
    }

    /// Default per-device limits. A single range still cannot exceed 8 MiB.
    #[must_use]
    pub fn for_tier(tier: CockpitDeviceTier) -> Self {
        match tier {
            CockpitDeviceTier::Desktop => Self::create(8, 16 << 20),
            CockpitDeviceTier::Browser | CockpitDeviceTier::Handheld => Self::create(3, 8 << 20),
        }
    }

    fn create(max_reads: usize, capacity: u32) -> Self {
        Self(Arc::new(State {
            #[cfg(test)]
            ranges: Default::default(),
            workers: Arc::new(Semaphore::new(max_reads)),
            bytes: Arc::new(Semaphore::new(capacity as usize)),
            capacity,
            reads: AtomicU64::new(0),
            transferred: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            active_reads: AtomicUsize::new(0),
            active_bytes: AtomicUsize::new(0),
            peak_reads: AtomicUsize::new(0),
            peak_bytes: AtomicUsize::new(0),
        }))
    }

    /// Maximum combined buffer bytes for archive reads.
    #[must_use]
    pub fn capacity_bytes(&self) -> u32 {
        self.0.capacity
    }

    /// Sample cumulative disk activity without locking the render thread.
    #[must_use]
    pub fn stats(&self) -> ReadStats {
        ReadStats {
            reads: self.0.reads.load(Relaxed),
            bytes: self.0.transferred.load(Relaxed),
            failed: self.0.failed.load(Relaxed),
            peak_reads: self.0.peak_reads.load(Relaxed),
            peak_bytes: self.0.peak_bytes.load(Relaxed),
        }
    }

    pub(crate) async fn reserve(&self, size: u32) -> Option<Reservation> {
        let state = &self.0;
        if size == 0 || size > state.capacity {
            state.failed.fetch_add(1, Relaxed);
            return None;
        }
        let worker = state.workers.clone().acquire_owned().await.ok()?;
        let bytes = state.bytes.clone().acquire_many_owned(size).await.ok()?;
        let count = state.active_reads.fetch_add(1, Relaxed).wrapping_add(1);
        let active = state.active_bytes.fetch_add(size as usize, Relaxed) + size as usize;
        state.peak_reads.fetch_max(count, Relaxed);
        state.peak_bytes.fetch_max(active, Relaxed);
        Some(Reservation {
            state: state.clone(),
            _worker: worker,
            bytes,
        })
    }
}

// The worker owns both permits. Dropping the awaiting future does not stop
// a blocking read, so it must not return those permits to another view.
pub(crate) struct Reservation {
    state: Arc<State>,
    _worker: OwnedSemaphorePermit,
    bytes: OwnedSemaphorePermit,
}

impl Reservation {
    pub(crate) fn read_blocking<E>(
        self,
        read: impl FnOnce(&mut [u8]) -> Result<(), E>,
    ) -> Result<(Vec<u8>, Self), E> {
        let length = self.bytes.num_permits();
        self.fill_blocking(length, read)
    }

    pub(crate) fn read_batch_blocking<E>(
        self,
        read: impl FnOnce(&mut [u8]) -> Result<(), E>,
    ) -> Result<(Vec<u8>, Self), E> {
        let length = self.bytes.num_permits() / 2;
        self.fill_blocking(length, read)
    }

    fn fill_blocking<E>(
        self,
        length: usize,
        read: impl FnOnce(&mut [u8]) -> Result<(), E>,
    ) -> Result<(Vec<u8>, Self), E> {
        let mut data = vec![0; length];
        if let Err(error) = read(&mut data) {
            self.state.failed.fetch_add(1, Relaxed);
            return Err(error);
        }
        self.state.transferred.fetch_add(data.len() as u64, Relaxed);
        self.state.reads.fetch_add(1, Relaxed);
        // A completed job can sit in the executor queue before the caller
        // runs again. Keep its buffer charged until delivery to MapLibre.
        Ok((data, self))
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.state
            .active_bytes
            .fetch_sub(self.bytes.num_permits(), Relaxed);
        self.state.active_reads.fetch_sub(1, Relaxed);
    }
}

#[cfg(test)]
impl ReadBudget {
    pub(crate) fn observe_ranges(&self, tx: std::sync::mpsc::SyncSender<(String, u64, u64)>) {
        assert!(self.0.ranges.set(tx).is_ok());
    }

    pub(crate) fn record_range(&self, url: &str, offset: u64, length: u64) {
        if let Some(tx) = self.0.ranges.get() {
            // The observer checks both totals against completed disk reads.
            tx.try_send((url.to_owned(), offset, length)).ok();
        }
    }
}

#[cfg(test)]
mod tests;
