//! Queue only the cost of a pending payload. Holding a range permit while
//! waiting for a frame can starve metadata and ground reads on the same pool.
mod stream;
use super::{ByteRange, SourceFetchError};
use crate::{BuildingFormat, SceneryBudget};
use std::{
    collections::VecDeque,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
pub use stream::CityStreaming;
use tokio::sync::{mpsc, oneshot};

/// Building payloads released ahead of a native route submission. Decoding
/// is asynchronous. See SceneryStats for actual GPU writes across both eyes.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct CityAdmission {
    /// Cumulative compressed bytes requested from city archives, including
    /// cancelled and unpaced requests. Sampled before releasing this frame's queue.
    pub payload_bytes: u64,
    /// Cumulative header and directory bytes requested from those archives.
    pub metadata_bytes: u64,
    /// Requests released to compete for read permits.
    pub released: usize,
    /// Compressed payload bytes admitted by this submission.
    pub released_bytes: u64,
    /// Closed requests removed from the queue in this submission.
    pub cancelled: usize,
    /// Requests released ahead of older queued work.
    pub promoted: usize,
    /// An intact tile is waiting for more compressed-byte credit.
    pub rate_limited: bool,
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

// The nested PMTiles client sees offsets only. Scope XYZ to each fetch
// future, including when the executor moves it between worker threads.
tokio::task_local! {
    pub(crate) static TILE:(u8,u32,u32);
}

const MAX_PENDING: usize = 128;

struct Request {
    tile: Option<(u8, u32, u32)>,
    length: u64,
    arrived: Duration,
    order: usize,
    priority: (u8, u64),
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
            .send(Request {
                bytes,
                ready,
                tile: TILE.try_with(|t| *t).ok(),
                length: range.length,
                arrived: Duration::ZERO,
                order: 0,
                priority: (0, 0),
            })
            .await
            .map_err(|_| closed())?;
        rx.await.map_err(|_| closed())
    }
}

pub(crate) struct Controller {
    traffic: Arc<Traffic>,
    footprints: bool,
    rx: mpsc::Receiver<Request>,
    queue: VecDeque<Request>,
    stream: stream::Stream,
    pub(crate) last: CityAdmission,
}

impl Controller {
    pub(crate) fn new(format: BuildingFormat) -> (Self, Sender) {
        let (tx, rx) = mpsc::channel(MAX_PENDING);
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
                queue: VecDeque::new(),
                stream: stream::Stream::default(),
                last: CityAdmission::default(),
            },
            sender,
        )
    }

    pub(crate) fn waiting(&self) -> usize {
        self.rx.len() + self.queue.len()
    }

    pub(crate) fn configure(&mut self, policy: CityStreaming) {
        self.stream.set(policy);
    }

    fn collect(&mut self, stats: &mut CityAdmission, now: Duration, eyes: stream::Eyes<'_>) {
        let before = self.queue.len();
        self.queue.retain(|r| !r.ready.is_closed());
        stats.cancelled = before - self.queue.len();
        for _ in 0..self.rx.len().min(MAX_PENDING - self.queue.len()) {
            let Ok(mut request) = self.rx.try_recv() else {
                break;
            };
            if request.ready.is_closed() {
                stats.cancelled = stats.cancelled.wrapping_add(1);
                continue;
            }
            request.arrived = now;

            self.queue.push_back(request);
        }
        self.stream
            .refill(now, self.queue.iter().map(|r| r.length).max().unwrap_or(0));
        if self.stream.policy.prioritize_view && self.queue.len() > 1 {
            stream::prioritize(self.queue.make_contiguous(), now, eyes);
        }
    }

    pub(crate) fn advance(
        &mut self,
        budget: Option<SceneryBudget>,
        overage: u64,
        now: Duration,
        eyes: stream::Eyes<'_>,
    ) {
        let enabled = budget.is_some() || self.stream.policy != CityStreaming::default();
        self.traffic.enabled.store(enabled, Ordering::Release);
        let mut stats = CityAdmission {
            payload_bytes: self.traffic.payload.load(Ordering::Relaxed),
            metadata_bytes: self.traffic.metadata.load(Ordering::Relaxed),
            ..Default::default()
        };
        self.collect(&mut stats, now, eyes);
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
        while let Some(request) = self.queue.pop_front() {
            if request.ready.is_closed() {
                stats.cancelled = stats.cancelled.wrapping_add(1);
                continue;
            }
            stats.rate_limited = !self.stream.fits(request.length);
            let oversized = request.bytes > room;
            if prior > 0 && request.bytes > room.saturating_sub(prior) {
                stats.spacing = true;
            }
            if stats.rate_limited
                || stats.recovery
                || stats.spacing
                || (oversized && stats.released > 0)
            {
                self.queue.push_front(request);
                break;
            }
            if request.ready.send(()).is_ok() {
                if self.stream.policy.prioritize_view
                    && self.queue.iter().any(|other| other.order < request.order)
                {
                    stats.promoted = stats.promoted.wrapping_add(1);
                }
                self.stream.spend(request.length);
                stats.released_bytes = stats.released_bytes.saturating_add(request.length);
                stats.released = stats.released.wrapping_add(1);
                stats.estimated_bytes = stats.estimated_bytes.saturating_add(request.bytes);
                stats.oversized = oversized;
                room = room.saturating_sub(request.bytes);
            }
        }
        if self.stream.policy.prioritize_view {
            self.queue
                .make_contiguous()
                .sort_unstable_by_key(|r| r.order);
        }
        stats.waiting = self.waiting();
        self.last = stats;
    }
}

#[cfg(test)]
mod tests;
