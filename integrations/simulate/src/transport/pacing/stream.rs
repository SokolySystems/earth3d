//! One compressed-byte allowance for the whole route, shared by both eyes.
use super::Request;
use glam::{DMat4, DVec2};
use sim_geo::Geodetic;
use sim_maplibre::{ConformalFrameStamp, clip_from_anchor_enu, local_enu_from_geodetic};
use std::{num::NonZeroU64, time::Duration};

/// Optional scheduling for native route archives. Applies to buildings and
/// lighting in the same payload. Headers, directories and ground bypass it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CityStreaming {
    /// Compressed bytes per second of monotonic presentation time. The
    /// initial and idle burst is a quarter second. Larger pending tiles can
    /// accumulate enough credit for one whole read. None removes the limit.
    pub bytes_per_second: Option<NonZeroU64>,
    /// Prefer the current view over the overscan margin. Requests waiting
    /// at least one second regain priority in arrival order.
    pub prioritize_view: bool,
}

// Fixed point preserves fractional bytes for low rates and high frame rates.
const UNIT: u128 = 1_000_000_000;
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

    pub fn fits(&self, bytes: u64) -> bool {
        self.policy.bytes_per_second.is_none() || self.credit >= u128::from(bytes) * UNIT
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
    fn score(&self, center: &Geodetic, width_rad: f64) -> Option<(u8, u64)> {
        let offset = local_enu_from_geodetic(self.frame, center, 0.)?;
        let half = width_rad * self.frame.render_body.radius_meters * 0.5;
        let clip = self.projection * offset.extend(1.);
        let f = self.frame.external_view.frustum;
        let distance = offset.length() as u64;
        let radius = half * 1.5;
        if clip.w + radius < f.near || clip.w - radius > f.far {
            return None;
        }
        let hits = self
            .samples
            .iter()
            .flatten()
            .filter(|p| (p.x - offset.x).abs() <= half && (p.y - offset.y).abs() <= half)
            .count();
        if hits > 0 {
            return Some((1, u64::MAX - hits as u64));
        }
        let intersects = clip.x.abs() - clip.w
            <= radius * (self.projection.row(0).truncate().length() + 1.)
            && clip.y.abs() - clip.w <= radius * (self.projection.row(1).truncate().length() + 1.);
        intersects.then_some((2, distance))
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

pub(super) fn prioritize(queue: &mut [Request], now: Duration, eyes: Eyes<'_>) {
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
        request.priority = if now.saturating_sub(request.arrived) >= Duration::from_secs(1) {
            (0, 0)
        } else if let Some((z, x, y)) = request.tile {
            let b = earth3d_core::tile_bounds(z, x, y);
            let lat = (b.max_lat + b.min_lat) * 0.5;
            let center = Geodetic::from_degrees(lat, (b.max_lon + b.min_lon) * 0.5, 0.);
            let width_rad = (b.max_lon - b.min_lon).to_radians() * lat.to_radians().cos();
            eyes.iter()
                .flatten()
                .filter_map(|e| e.score(&center, width_rad))
                .min()
                .unwrap_or((3, 0))
        } else {
            (3, 0)
        };
    }
    queue.sort_unstable_by_key(|r| (r.priority, r.order));
}
