//! Queue only the cost of a pending payload. Holding a range permit while
//! waiting for a frame can starve metadata and ground reads on the same pool.
use super::{ByteRange, SourceFetchError};
use crate::{BuildingFormat, SceneryBudget};
use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::{mpsc, oneshot};

/// Building payloads released ahead of a native route submission. Decoding
/// is asynchronous. See SceneryStats for actual GPU writes across both eyes.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct CityAdmission {
    /// Cumulative compressed bytes requested from city archives, including
    /// unpaced requests. Sampled before releasing this frame's queue.
    pub payload_bytes: u64,
    /// Cumulative header and directory bytes requested from those archives.
    pub metadata_bytes: u64,
    /// Requests released to compete for read permits.
    pub released: usize,
    /// Estimated expanded payload for those requests.
    pub estimated_bytes: u64,
    /// Requests still in the bounded queue at the end of admission.
    pub waiting: usize,
    /// One indivisible payload exceeded the available frame allowance.
    pub oversized: bool,
    /// Admission deferred to separate expensive footprint expansions.
    pub spacing: bool,
    /// One recovery frame after a measured upload overage.
    pub recovery: bool,
}

// Conservative starting estimates from dense Midtown blocks. Footprints
// expand into walls, roofs and lighting geometry inside the renderer.
pub(crate) fn expansion(format: BuildingFormat) -> u64 {
    match format {
        BuildingFormat::Mvt => 32,
        BuildingFormat::Mlt => 16,
    }
}

pub(crate) fn allowance(budget: SceneryBudget) -> u64 {
    budget
        .upload_bytes
        .saturating_sub(budget.late_upload_reserve)
}

struct Request {
    bytes: u64,
    ready: oneshot::Sender<()>,
}

#[derive(Default)]
struct Traffic {
    enabled: std::sync::atomic::AtomicBool,
    payload: AtomicU64,
    metadata: AtomicU64,
}

#[derive(Clone)]
pub(crate) struct Sender {
    tx: mpsc::Sender<Request>,
    traffic: Arc<Traffic>,
    factor: u64,
}

#[derive(Clone)]
pub(crate) struct Gate {
    sender: Sender,
    payload: Range<u64>,
}

impl Sender {
    pub(crate) fn gate(&self, payload: Range<u64>) -> Gate {
        Gate {
            sender: self.clone(),
            payload,
        }
    }
}

impl Gate {
    pub(crate) async fn wait(&self, range: ByteRange) -> Result<(), SourceFetchError> {
        let traffic = &self.sender.traffic;
        if !self.payload.contains(&range.offset) {
            traffic.metadata.fetch_add(range.length, Ordering::Relaxed);
            return Ok(());
        }
        traffic.payload.fetch_add(range.length, Ordering::Relaxed);
        if !traffic.enabled.load(Ordering::Acquire) {
            return Ok(());
        }
        let (ready, rx) = oneshot::channel();
        let bytes = range.length.saturating_mul(self.sender.factor);
        let closed = || SourceFetchError::temporary(std::io::Error::other("city view closed"));
        self.sender
            .tx
            .send(Request { bytes, ready })
            .await
            .map_err(|_| closed())?;
        rx.await.map_err(|_| closed())
    }
}

pub(crate) struct Controller {
    traffic: Arc<Traffic>,
    footprints: bool,
    rx: mpsc::Receiver<Request>,
    head: Option<Request>,
    pub(crate) last: CityAdmission,
}

impl Controller {
    pub(crate) fn new(format: BuildingFormat) -> (Self, Sender) {
        let (tx, rx) = mpsc::channel(128);
        let traffic = Arc::new(Traffic::default());
        let sender = Sender {
            tx,
            traffic: traffic.clone(),
            factor: expansion(format),
        };
        (
            Self {
                traffic,
                footprints: format == BuildingFormat::Mvt,
                rx,
                head: None,
                last: CityAdmission::default(),
            },
            sender,
        )
    }

    pub(crate) fn waiting(&self) -> usize {
        self.rx.len() + usize::from(self.head.is_some())
    }

    pub(crate) fn advance(&mut self, budget: Option<SceneryBudget>, overage: u64) {
        self.traffic
            .enabled
            .store(budget.is_some(), Ordering::Release);
        let mut stats = CityAdmission {
            payload_bytes: self.traffic.payload.load(Ordering::Relaxed),
            metadata_bytes: self.traffic.metadata.load(Ordering::Relaxed),
            ..Default::default()
        };
        let mut room = budget.map_or(u64::MAX, allowance);
        // Bound recovery to one consecutive frame even when ground alone
        // overruns the target. A zero allowance still permits one tile.
        stats.recovery = budget.is_some() && overage > 0 && !self.last.recovery;
        // Footprint jobs can finish together even when admitted a frame
        // apart. Keep the previous estimate for one extra submission.
        let prior = if self.footprints && budget.is_some() {
            self.last.estimated_bytes
        } else {
            0
        };
        for _ in 0..self.waiting() {
            let Some(request) = self.head.take().or_else(|| self.rx.try_recv().ok()) else {
                break;
            };
            if request.ready.is_closed() {
                continue;
            }
            let oversized = request.bytes > room;
            if prior > 0 && request.bytes > room.saturating_sub(prior) {
                stats.spacing = true;
            }
            if stats.recovery || stats.spacing || (oversized && stats.released > 0) {
                self.head = Some(request);
                break;
            }
            if request.ready.send(()).is_ok() {
                stats.released = stats.released.wrapping_add(1);
                stats.estimated_bytes = stats.estimated_bytes.saturating_add(request.bytes);
                stats.oversized = oversized;
                room = room.saturating_sub(request.bytes);
            }
        }
        stats.waiting = self.waiting();
        self.last = stats;
    }
}

#[cfg(test)]
mod tests;
