//! Queue only the cost of a pending payload. Holding a range permit while
//! waiting for a frame can starve metadata and ground reads on the same pool.
mod batch;
mod cache;
mod departure;
pub use departure::Departure;
mod stream;
use super::{ByteRange, SourceFetchError};
use crate::{BuildingFormat, SceneryBudget};
use batch::Batch;
use std::{
    collections::VecDeque,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
pub use stream::{CityStreaming, SkylineReserve};
use tokio::sync::{mpsc, oneshot};

/// Building payloads released ahead of a native scenery submission. Decoding
/// is asynchronous. See SceneryStats for actual GPU writes across both eyes.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct CityAdmission {
    /// Cumulative compressed bytes requested from city archives, including
    /// cancelled and unpaced requests. Sampled before releasing this frame's queue.
    pub payload_bytes: u64,
    /// Cumulative header and directory bytes requested from those archives.
    pub metadata_bytes: u64,
    /// Jobs released for delivery, including hits that still require a copy permit.
    pub released: usize,
    /// Compressed bytes admitted for archive I/O, excluding cache hits.
    pub released_bytes: u64,
    /// Already resident jobs admitted under the same GPU allowance.
    pub reused: usize,
    /// Compressed bytes delivered from the flight cache instead of the archive.
    pub reused_bytes: u64,
    /// Subset of reused bytes admitted while an earlier read lacked credit.
    pub stalled_reuse_bytes: u64,
    /// Compressed CPU bytes reserved for cached and outstanding payloads.
    pub cache_bytes: u64,
    /// Closed requests removed from the queue in this submission.
    pub cancelled: usize,
    /// Requests released ahead of older queued work.
    pub promoted: usize,
    /// A tile needs more credit or is protecting an upcoming skyline read.
    pub rate_limited: bool,
    /// A detail payload fits the current credit but is waiting for skyline coverage.
    pub skyline_hold: bool,
    /// Estimated expanded payload for those requests.
    pub estimated_bytes: u64,
    /// Requests still in the bounded queue at the end of admission.
    pub waiting: usize,
    /// One indivisible payload exceeded the available frame allowance.
    pub oversized: bool,
    /// Admission deferred to separate expensive geometry uploads.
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

#[derive(Default)]
pub(super) struct Grant {
    pub(super) batch: Option<Arc<Batch>>,
    pub(super) slot: Option<Arc<cache::Slot>>,
}

struct Request {
    tile: Option<(u8, u32, u32)>,
    length: u64,
    fifo_at: Duration,
    yielded_to_coverage: bool,
    order: usize,
    priority: (u16, u64),
    approach: stream::Approach,
    bytes: u64,
    offset: u64,
    archive: String,
    limit: u64,
    release: Option<String>,
    grant: Grant,
    ready: oneshot::Sender<Grant>,
}

#[derive(Default)]
struct Traffic {
    enabled: std::sync::atomic::AtomicBool,
    caching: std::sync::atomic::AtomicBool,
    payload: AtomicU64,
    metadata: AtomicU64,
}

#[derive(Clone)]
pub(crate) struct Sender {
    tx: mpsc::Sender<Request>,
    traffic: Arc<Traffic>,
}

pub(crate) struct Gate<'a> {
    sender: &'a Sender,
    factor: u64,
    payload: Range<u64>,
    release: Option<&'a str>,
}

impl Sender {
    pub(crate) fn gate(&self, format: BuildingFormat, payload: Range<u64>) -> Gate<'_> {
        Gate {
            sender: self,
            factor: expansion(format),
            payload,
            release: None,
        }
    }
}

impl<'a> Gate<'a> {
    pub(super) fn licensed(
        mut self,
        release: &'a earth3d_publish::download::release::VerifiedMap,
        kind: earth3d_core::ArtifactKind,
    ) -> Self {
        if self.sender.traffic.caching.load(Ordering::Acquire)
            && release.allows(kind, earth3d_publish::download::release::Usage::Cache)
        {
            self.release = Some(release.id());
        }
        self
    }

    #[cfg(test)]
    pub(crate) async fn wait(&self, range: ByteRange) -> Result<(), SourceFetchError> {
        self.admit(range, "", 0).await.map(drop)
    }

    pub(super) async fn admit(
        &self,
        range: ByteRange,
        archive: &str,
        capacity: u32,
    ) -> Result<Grant, SourceFetchError> {
        let traffic = &self.sender.traffic;
        if !self.payload.contains(&range.offset) {
            traffic.metadata.fetch_add(range.length, Ordering::Relaxed);
            return Ok(Grant::default());
        }
        traffic.payload.fetch_add(range.length, Ordering::Relaxed);
        if !traffic.enabled.load(Ordering::Acquire) {
            return Ok(Grant::default());
        }
        // MapLibre owns each returned Vec. Budget the shared read and all
        // slices together and never coalesce across the end of tile data.
        let limit = if range.length <= self.payload.end - range.offset {
            u64::from(capacity / 2).min(super::MAX_RANGE)
        } else {
            0
        };
        let (ready, rx) = oneshot::channel();
        let bytes = range.length.saturating_mul(self.factor);
        let closed = || SourceFetchError::temporary(std::io::Error::other("city view closed"));
        self.sender
            .tx
            .send(Request {
                bytes,
                ready,
                grant: Grant::default(),
                release: self
                    .release
                    .filter(|_| {
                        range.length <= self.payload.end - range.offset
                            && range.length <= u64::from(capacity)
                    })
                    .map(str::to_owned),
                offset: range.offset,
                archive: archive.to_owned(),
                limit,
                tile: TILE.try_with(|t| *t).ok(),
                length: range.length,
                fifo_at: Duration::ZERO,
                yielded_to_coverage: false,
                order: 0,
                priority: (0, 0),
                approach: stream::Approach::default(),
            })
            .await
            .map_err(|_| closed())?;
        rx.await.map_err(|_| closed())
    }
}

pub(crate) struct Controller {
    traffic: Arc<Traffic>,
    rx: mpsc::Receiver<Request>,
    queue: VecDeque<Request>,
    multilevel: bool,
    started: bool,
    submitted: bool,
    pub(crate) reserve_skyline: SkylineReserve,
    stream: stream::Stream,
    cache: cache::Cache,
    pub(crate) last: CityAdmission,
}

impl Controller {
    pub(crate) fn new() -> (Self, Sender) {
        let (tx, rx) = mpsc::channel(MAX_PENDING);
        let traffic = Arc::new(Traffic::default());
        let sender = Sender {
            tx,
            traffic: traffic.clone(),
        };
        (
            Self {
                traffic,
                rx,
                queue: VecDeque::new(),
                multilevel: false,
                started: false,
                submitted: false,
                reserve_skyline: SkylineReserve::Off,
                stream: stream::Stream::default(),
                cache: cache::Cache::default(),
                last: CityAdmission::default(),
            },
            sender,
        )
    }

    // A constrained mount can pin a multi-level archive to a single zoom.
    // Only the mounted source determines whether parent coverage can help.
    pub(crate) fn with_levels(mut self, levels: Option<(u8, u8)>) -> Self {
        self.multilevel = levels.is_some_and(|(min, max)| min < max);
        self
    }

    pub(crate) fn waiting(&self) -> usize {
        self.rx.len() + self.queue.len()
    }

    pub(crate) fn resize_cache(&mut self, bytes: u32) {
        self.cache.resize(bytes);
        self.traffic
            .caching
            .store(self.cache.enabled(), Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn cache_limit(&self) -> u64 {
        self.cache.limit()
    }

    pub(crate) fn cache_bytes(&self) -> u64 {
        self.cache.charged()
    }

    pub(crate) fn settle_cache(&mut self, limit: u32) -> u64 {
        self.resize_cache(limit);
        self.last.cache_bytes = self.cache.charged();
        self.last.cache_bytes
    }

    pub(crate) fn configure(&mut self, policy: CityStreaming) {
        self.stream.set(policy);
    }

    fn collect(&mut self, stats: &mut CityAdmission, now: Duration, eyes: stream::Eyes<'_>) {
        let before = self.queue.len();
        self.queue.retain(|r| !r.ready.is_closed());
        stats.cancelled = before - self.queue.len();
        let pending = self.queue.len();
        for _ in 0..self.rx.len().min(MAX_PENDING - self.queue.len()) {
            let Ok(request) = self.rx.try_recv() else {
                break;
            };
            if request.ready.is_closed() {
                stats.cancelled = stats.cancelled.wrapping_add(1);
                continue;
            }
            self.queue.push_back(request);
        }
        if self.queue.len() > pending {
            let window = if self.multilevel {
                let bytes = self
                    .queue
                    .iter()
                    .map(|r| r.length)
                    .fold(0, u64::saturating_add);
                self.stream.view_window(bytes)
            } else {
                Duration::from_secs(1)
            };
            let deadline = now.saturating_add(window);
            for request in self.queue.iter_mut().skip(pending) {
                request.fifo_at = deadline;
            }
        }
        self.stream
            .refill(now, self.queue.iter().map(|r| r.length).max().unwrap_or(0));
        if self.stream.policy.prioritize_view && self.queue.len() > 1 {
            let queue = self.queue.make_contiguous();
            let predict = self.multilevel && self.reserve_skyline == SkylineReserve::Approaching;
            let rate = self.stream.policy.bytes_per_second.filter(|_| predict);
            stream::prioritize(queue, now, eyes, self.multilevel, rate);
            if self.multilevel && !self.started && queue.iter().all(|r| now < r.fifo_at) {
                self.stream.first_view(queue);
            }
        }
    }

    pub(crate) fn advance(
        &mut self,
        budget: Option<SceneryBudget>,
        overage: u64,
        now: Duration,
        eyes: stream::Eyes<'_>,
    ) {
        self.submitted = true;
        self.cache.reclaim();
        let enabled = self.cache.enabled()
            || budget.is_some()
            || self.stream.policy != CityStreaming::default();
        self.traffic.enabled.store(enabled, Ordering::Release);
        let mut stats = CityAdmission {
            payload_bytes: self.traffic.payload.load(Ordering::Relaxed),
            metadata_bytes: self.traffic.metadata.load(Ordering::Relaxed),
            ..Default::default()
        };
        self.collect(&mut stats, now, eyes);
        self.release(&mut stats, budget, overage, now);
        if self.stream.policy.prioritize_view {
            self.queue
                .make_contiguous()
                .sort_unstable_by_key(|r| r.order);
        }
        stats.cache_bytes = self.cache.charged();
        stats.waiting = self.waiting();
        self.last = stats;
    }

    fn release(
        &mut self,
        stats: &mut CityAdmission,
        budget: Option<SceneryBudget>,
        overage: u64,
        now: Duration,
    ) {
        let mut room = budget.map_or(u64::MAX, allowance);
        // Bound recovery to one consecutive frame even when ground alone
        // overruns the target. A zero allowance still permits one tile.
        stats.recovery = budget.is_some() && overage > 0 && !self.last.recovery;
        // Mesh and footprint jobs can finish together even when admitted a frame
        // apart. Keep the previous estimate for one extra submission.
        let prior = if budget.is_some() {
            self.last.estimated_bytes
        } else {
            0
        };
        let mut admitted = Vec::new();
        while let Some(mut request) = self.queue.pop_front() {
            if request.ready.is_closed() {
                stats.cancelled = stats.cancelled.wrapping_add(1);
                continue;
            }
            let hit = self.cache.hit(&request);
            stats.rate_limited = hit.is_none() && !self.stream.fits(request.length);
            stats.skyline_hold = !stats.rate_limited
                && hit.is_none()
                && self.multilevel
                && self.reserve_skyline != SkylineReserve::Off
                && self.stream.hold_for_skyline(
                    &request,
                    &self.queue,
                    &self.cache,
                    now,
                    self.reserve_skyline,
                );
            stats.rate_limited |= stats.skyline_hold;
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
            // Charge the exception only when bytes actually leave the queue.
            // Credit stalls, recovery frames and cancellations cost no turn.
            if self.stream.policy.prioritize_view
                && self.multilevel
                && now < request.fifo_at
                && let Some(head) = self.queue.front_mut()
                && now >= head.fifo_at
            {
                head.yielded_to_coverage = true;
            }
            self.record(stats, &request);
            stats.oversized = oversized;
            room = room.saturating_sub(request.bytes);
            if let Some(slot) = hit {
                Self::reuse(stats, request, slot);
            } else {
                self.stream.spend(request.length);
                stats.released_bytes = stats.released_bytes.saturating_add(request.length);
                request.grant.slot = self.cache.reserve(&request);
                admitted.push(request);
            }
        }
        if stats.rate_limited && !stats.recovery && self.stream.policy.prioritize_view {
            self.reuse_visible(stats, room, prior);
        }
        batch::release(admitted);
    }

    // A blocked read must keep its place and all its credit. A resident
    // tile still needs room for its own upload and can overlap the next
    // submission, so protect the blocked read there too.
    fn reuse_visible(&mut self, stats: &mut CityAdmission, room: u64, prior: u64) {
        let Some(head) = self.queue.front() else {
            return;
        };
        let spare = room.saturating_sub(prior.max(head.bytes));
        if spare == 0 || !self.cache.enabled() {
            return;
        }
        let candidate = self
            .queue
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(index, request)| {
                if request.bytes > spare || !stream::sampled(request) || request.ready.is_closed() {
                    return None;
                }
                self.cache.hit(request).map(|slot| (index, slot))
            });
        if let Some((index, slot)) = candidate
            && let Some(request) = self.queue.remove(index)
        {
            stats.stalled_reuse_bytes = request.length;
            self.record(stats, &request);
            Self::reuse(stats, request, slot);
        }
    }

    fn record(&mut self, stats: &mut CityAdmission, request: &Request) {
        if self.stream.policy.prioritize_view
            && self.queue.iter().any(|other| other.order < request.order)
        {
            stats.promoted = stats.promoted.wrapping_add(1);
        }
        self.started = true;
        stats.released = stats.released.wrapping_add(1);
        stats.estimated_bytes = stats.estimated_bytes.saturating_add(request.bytes);
    }

    fn reuse(stats: &mut CityAdmission, mut request: Request, slot: Arc<cache::Slot>) {
        stats.reused = stats.reused.wrapping_add(1);
        stats.reused_bytes = stats.reused_bytes.saturating_add(request.length);
        request.grant.slot = Some(slot);
        request.ready.send(request.grant).ok();
    }
}

#[cfg(test)]
mod tests;
