//! One compressed-byte allowance for the whole route, shared by both eyes.
mod motion;
use super::{Request, cache::Cache};
use earth3d_core::vector_layer::{DETAIL_ZOOM, SKYLINE_ZOOM};
use glam::{DMat4, DVec2};
pub(super) use motion::Approach;
use sim_geo::Geodetic;
use sim_maplibre::{ConformalFrameStamp, clip_from_anchor_enu, local_enu_from_geodetic};
use std::{collections::VecDeque, num::NonZeroU64, time::Duration};

/// Optional scheduling for native route archives. Applies to buildings and
/// lighting in the same payload. Headers, directories and ground bypass it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CityStreaming {
    /// Compressed bytes per second of monotonic presentation time. The
    /// initial and idle burst is a quarter second. Larger pending tiles can
    /// accumulate enough credit for one whole read. None removes the limit.
    pub bytes_per_second: Option<NonZeroU64>,
    /// Prefer the current view in either eye over overscan. Fixed zooms
    /// use screen coverage and restore arrival priority after one second.
    /// Multi-level sources favor visible parents and sample ground coverage.
    /// On a cold start, one visible skyline tile of comparable coverage
    /// may lead if it cuts transfer time by at least a quarter second
    /// and the current head still needs at least 125 ms of credit.
    /// Equally due skyline tiles favor the view within their queue group.
    /// Their priority window scales with queued bytes from one to eight seconds.
    /// At the head of the queue, an aged detail may yield once to new
    /// visible coverage at a coarser zoom. When a read is rate limited,
    /// one visible cache hit can use spare upload space per submission.
    pub prioritize_view: bool,
}

/// How view-prioritized routes protect queued skyline reads during turns.
/// No mode requests extra tiles or increases the configured transfer rate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkylineReserve {
    /// Spend available credit on visible detail first.
    #[default]
    Off,
    /// Protect parents closing on either eye within their transfer time,
    /// looking at most one second ahead.
    Approaching,
    /// Protect every eligible parent nearing its FIFO deadline.
    All,
}

// Fixed point preserves fractional bytes for low rates and high frame rates.
const UNIT: u128 = 1_000_000_000;

fn sampled_rank(zoom: u8) -> u16 {
    1 + 2 * u16::from(zoom)
}

// Conservative frustum intersections do not establish visible coverage.
// A zero rank on a fixed mount means that the request has aged out.
pub(super) fn sampled(request: &Request) -> bool {
    let rank = request.priority.0;
    rank != u16::MAX && rank % 2 == 1
}

#[derive(Default)]
pub(super) struct Stream {
    pub policy: CityStreaming,
    last: Option<Duration>,
    credit: u128,
}

impl Stream {
    pub fn set(&mut self, policy: CityStreaming) {
        if self.policy.bytes_per_second != policy.bytes_per_second {
            let rate = policy.bytes_per_second.map_or(0, NonZeroU64::get);
            let burst = u128::from(rate) * UNIT / 4;
            self.credit = if self.policy.bytes_per_second.is_some() {
                self.credit.min(burst)
            } else {
                burst
            };
            self.last = None;
        }
        self.policy = policy;
    }

    pub fn refill(&mut self, now: Duration, largest: u64) {
        if let Some(rate) = self.policy.bytes_per_second {
            let rate = u128::from(rate.get());
            let last = self.last.get_or_insert(now);
            let elapsed = now.saturating_sub(*last).as_nanos();
            *last = now.max(*last);
            let capacity = (rate * UNIT / 4).max(u128::from(largest) * UNIT);
            self.credit = self
                .credit
                .saturating_add(rate.saturating_mul(elapsed))
                .min(capacity);
        }
    }

    // Freeze the grace period at admission so subsequent bursts cannot
    // indefinitely push back the same overscan request.
    pub fn view_window(&self, bytes: u64) -> Duration {
        let Some(rate) = self.policy.bytes_per_second else {
            return Duration::from_secs(1);
        };
        let nanos = u128::from(bytes) * UNIT / u128::from(rate.get());
        Duration::from_nanos(nanos.clamp(UNIT, 8 * UNIT) as u64)
    }

    pub fn fits(&self, bytes: u64) -> bool {
        self.policy.bytes_per_second.is_none() || self.credit >= u128::from(bytes) * UNIT
    }

    // On a cold view a dense block can keep the whole skyline blank.
    // Allow one comparable visible parent through with at most a quarter
    // second of additional credit beyond the initial burst.
    pub(super) fn first_view(&self, queue: &mut [Request]) {
        let (Some(head), Some(rate)) = (queue.first(), self.policy.bytes_per_second) else {
            return;
        };
        let (rank, cost) = head.priority;
        let half = rate.get() / 2;
        // A compressed parent can fit in half a second and still stall the
        // view. Keep its priority when the credit already covers most of it.
        let remaining = (u128::from(head.length) * UNIT).saturating_sub(self.credit);
        if rank != sampled_rank(SKYLINE_ZOOM) || remaining < u128::from(rate.get()) * UNIT / 8 {
            return;
        }
        // Demand at least four fifths of the best sampled footprint.
        let minimum = ((u64::MAX - cost) * 4).div_ceil(5);
        let candidate = queue.iter().position(|r| {
            r.priority.0 == rank
                && u64::MAX - r.priority.1 >= minimum
                && r.length <= half
                && head.length.saturating_sub(r.length) >= rate.get().div_ceil(4)
        });
        if let Some(prefix) = candidate.and_then(|i| queue.get_mut(..=i)) {
            prefix.rotate_right(1);
        }
    }

    // In a turn, parents can briefly leave both eyes. A burst of fine
    // reads can drain their credit just before they return to view. Leave
    // one burst of slack so nearby detail still makes progress. Protect
    // only the largest shortfall, never the sum of all offscreen requests.
    pub(super) fn hold_for_skyline(
        &self,
        request: &Request,
        queue: &VecDeque<Request>,
        cache: &Cache,
        now: Duration,
        reserve: SkylineReserve,
    ) -> bool {
        let Some(rate) = self.policy.bytes_per_second else {
            return false;
        };
        if !self.policy.prioritize_view
            || now >= request.fifo_at
            || request.priority.0 == u16::MAX
            || !matches!(request.tile, Some((DETAIL_ZOOM, _, _)))
        {
            return false;
        }
        let rate = u128::from(rate.get());
        let residual = self
            .credit
            .saturating_sub(u128::from(request.length) * UNIT);
        queue.iter().any(|r| {
            let until_due = r.fifo_at.saturating_sub(now);
            if r.priority.0 != u16::MAX
                || !matches!(r.tile, Some((SKYLINE_ZOOM, _, _)))
                || r.fifo_at >= request.fifo_at
                || until_due > Duration::from_secs(1)
                || (reserve == SkylineReserve::Approaching && !r.approach.arriving)
                || r.archive != request.archive
            {
                return false;
            }
            let available = residual + rate * (until_due.as_nanos() + UNIT / 4);
            available < u128::from(r.length) * UNIT && !r.ready.is_closed() && !cache.ready(r)
        })
    }

    pub fn spend(&mut self, bytes: u64) {
        self.credit = self.credit.saturating_sub(u128::from(bytes) * UNIT);
    }
}

pub(super) type Eyes<'a> = [Option<&'a ConformalFrameStamp>; 2];
struct Eye<'a> {
    frame: &'a ConformalFrameStamp,
    projection: DMat4,
    samples: [Option<DVec2>; 63],
}

impl Eye<'_> {
    // This is a sorting hint at mean sea level. Height and terrain uncertainty
    // must never cause us to reject a tile the renderer considers necessary.
    fn score(
        &self,
        center: &Geodetic,
        width_rad: f64,
        level: Option<u8>,
        gap: Option<&mut f64>,
    ) -> Option<(u16, u64)> {
        let offset = local_enu_from_geodetic(self.frame, center, 0.)?;
        let half = width_rad * self.frame.render_body.radius_meters * 0.5;
        let clip = self.projection * offset.extend(1.);
        let f = self.frame.external_view.frustum;
        let distance = offset.length() as u64;
        let radius = half * 1.5;
        // Measure the gap in tile widths against the same conservative
        // planes used for visibility. Share the projection with scoring.
        if let Some(gap) = gap {
            let x = (clip.x.abs() - clip.w) / (self.projection.row(0).truncate().length() + 1.);
            let y = (clip.y.abs() - clip.w) / (self.projection.row(1).truncate().length() + 1.);
            *gap = (x.max(y).max(f.near - clip.w).max(clip.w - f.far) - radius) / (2. * half);
        }
        if clip.w + radius < f.near || clip.w - radius > f.far {
            return None;
        }
        // Each level has two ranks. Keep conservative frustum hits
        // ahead of finer detail even if a ground-plane sample misses.
        let rank = sampled_rank(level.unwrap_or_default());
        let hits = self
            .samples
            .iter()
            .flatten()
            .filter(|p| (p.x - offset.x).abs() <= half && (p.y - offset.y).abs() <= half)
            .count();
        if hits > 0 {
            if level.is_none() {
                return Some((rank, u64::MAX - hits as u64));
            }
            // Screen samples favor the foreground. A second grid on the
            // tile rewards blocks that contribute across the skyline.
            let mut visible = 0u64;
            let spacing = 2. * half / 5.;
            for x in -2..=2 {
                for y in -2..=2 {
                    let mut point = offset;
                    point.x += f64::from(x) * spacing;
                    point.y += f64::from(y) * spacing;
                    let p = self.projection * point.extend(1.);
                    if p.x.abs() < p.w && p.y.abs() < p.w && (f.near..=f.far).contains(&p.w) {
                        visible = visible.wrapping_add(1);
                    }
                }
            }
            return Some((rank, u64::MAX - visible - hits as u64));
        }
        let intersects = clip.x.abs() - clip.w
            <= radius * (self.projection.row(0).truncate().length() + 1.)
            && clip.y.abs() - clip.w <= radius * (self.projection.row(1).truncate().length() + 1.);
        intersects.then_some((rank + 1, distance))
    }
}

// Intersect a sparse NDC grid with the local ground plane once per eye.
// A block under the camera may fill the foreground with its centre offscreen.
fn samples(frame: &ConformalFrameStamp, p: DMat4) -> [Option<DVec2>; 63] {
    let z = -frame.anchor.altitude_msl_m;
    let f = frame.external_view.frustum;
    std::array::from_fn(|i| {
        let x = (i % 9) as f64 - 4.;
        let y = (i / 9) as f64 - 3.;
        let u = p.row(0) - (x / 4.5) * p.row(3);
        let v = p.row(1) - (y / 3.5) * p.row(3);
        let det = u.x * v.y - v.x * u.y;
        if det.abs() < 1e-12 {
            return None;
        }
        let a = -u.w - z * u.z;
        let b = -v.w - z * v.z;
        let point = DVec2::new(a * v.y - b * u.y, b * u.x - a * v.x) / det;
        let depth = p.row(3).dot(point.extend(z).extend(1.));
        (f.near..=f.far).contains(&depth).then_some(point)
    })
}

// Bound work independently of the size of a country archive. Both eyes
// contribute to one set, ordered by the same footprint as flight admission.
pub(super) fn departure(eyes: Eyes<'_>, window: earth3d_core::ground::Window) -> Vec<(u32, u32)> {
    use std::collections::BTreeMap;
    let mut cells = BTreeMap::new();
    let side = 1_i32 << SKYLINE_ZOOM;
    for frame in eyes.into_iter().flatten() {
        let projection = clip_from_anchor_enu(frame);
        let eye = Eye {
            frame,
            projection,
            samples: samples(frame, projection),
        };
        let (x, y) = earth3d_core::lon_lat_to_tile_xy(
            frame.anchor.lon_deg,
            frame.anchor.lat_deg,
            SKYLINE_ZOOM,
        );
        for row in y.saturating_sub(4)..=(y + 4).min(side as u32 - 1) {
            for dx in -4..=4 {
                let col = (x as i32 + dx).rem_euclid(side) as u32;
                if window.around(col, row, 0).is_none() {
                    continue;
                }
                let (center, width) = footprint(SKYLINE_ZOOM, col, row);
                if let Some((rank, cost)) = eye.score(&center, width, Some(SKYLINE_ZOOM), None)
                    && rank == sampled_rank(SKYLINE_ZOOM)
                {
                    let best = cells.entry((col, row)).or_insert(cost);
                    *best = (*best).min(cost);
                }
            }
        }
    }
    let mut order: Vec<_> = cells.into_iter().collect();
    order.sort_unstable_by_key(|&(cell, cost)| (cost, cell));
    order.into_iter().take(32).map(|(cell, _)| cell).collect()
}

fn footprint(z: u8, x: u32, y: u32) -> (Geodetic, f64) {
    let b = earth3d_core::tile_bounds(z, x, y);
    let lat = (b.max_lat + b.min_lat) * 0.5;
    let center = Geodetic::from_degrees(lat, (b.max_lon + b.min_lon) * 0.5, 0.);
    let width_rad = (b.max_lon - b.min_lon).to_radians() * lat.to_radians().cos();
    (center, width_rad)
}

pub(super) fn prioritize(
    queue: &mut [Request],
    now: Duration,
    eyes: Eyes<'_>,
    multilevel: bool,
    predict: Option<NonZeroU64>,
) {
    let eyes = eyes.map(|frame| {
        frame.map(|frame| {
            let projection = clip_from_anchor_enu(frame);
            Eye {
                frame,
                projection,
                samples: samples(frame, projection),
            }
        })
    });
    for (index, request) in queue.iter_mut().enumerate() {
        request.order = index;
        request.priority = if !multilevel && now >= request.fifo_at {
            (0, 0)
        } else if let Some((z, x, y)) = request.tile {
            let (center, width_rad) = footprint(z, x, y);
            let rate = predict.filter(|_| z == SKYLINE_ZOOM);
            let mut gaps = [0.; 2];
            let priority = eyes
                .iter()
                .zip(&mut gaps)
                .filter_map(|(eye, gap)| {
                    eye.as_ref()?.score(
                        &center,
                        width_rad,
                        multilevel.then_some(z),
                        rate.map(|_| gap),
                    )
                })
                .min()
                .unwrap_or((u16::MAX, 0));
            if let Some(rate) = rate {
                let horizon = (request.length as f64 / rate.get() as f64).min(1.);
                request.approach.observe(now, gaps, horizon);
            }
            priority
        } else {
            (u16::MAX, 0)
        };
    }
    queue.sort_unstable_by_key(|r| {
        if now >= r.fifo_at {
            ((0, 0), r.order)
        } else {
            (r.priority, r.order)
        }
    });
    if multilevel {
        prefer_batch(queue, now);
        prefer_coverage(queue, now);
    }
}

// A slow connection can age an entire cold batch at once. Within the
// leading group of equally old parents only, prefer the current view.
// A request that already yielded must be served before another promotion.
fn prefer_batch(queue: &mut [Request], now: Duration) {
    let Some(head) = queue.first() else { return };
    if head.yielded_to_coverage || now < head.fifo_at {
        return;
    }
    let best = queue
        .iter()
        .take_while(|r| {
            r.fifo_at == head.fifo_at && r.tile.is_some_and(|(z, _, _)| z == SKYLINE_ZOOM)
        })
        .enumerate()
        .filter(|(_, r)| r.priority.0 == sampled_rank(SKYLINE_ZOOM))
        .min_by_key(|(_, r)| r.priority)
        .map(|(index, _)| index);
    if let Some(prefix) = best.and_then(|index| queue.get_mut(..=index)) {
        prefix.rotate_right(1);
    }
}

// During a turn, detail from the departing view can age into a whole
// FIFO burst just as the next skyline enters the frustum. Let the best
// fresh coarse request through once, then pay the oldest request in full.
fn prefer_coverage(queue: &mut [Request], now: Duration) {
    let Some(head) = queue.first() else { return };
    let Some((level, _, _)) = head.tile else {
        return;
    };
    if head.yielded_to_coverage || now < head.fifo_at {
        return;
    }
    let candidate = queue.iter().position(|r| {
        now < r.fifo_at && r.priority.0 != u16::MAX && r.tile.is_some_and(|(z, _, _)| z < level)
    });
    if let Some(prefix) = candidate.and_then(|index| queue.get_mut(..=index)) {
        prefix.rotate_right(1);
    }
}
