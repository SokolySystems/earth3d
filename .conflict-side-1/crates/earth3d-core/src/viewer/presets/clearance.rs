//! Keeps preset cameras out of buildings: the eye must sit outside every footprint (with
//! clearance) or above its roof, and the first half of the sight line must not pass through
//! a building volume.

use alloc::vec::Vec;

use super::{delta_m, look_at};
use crate::building::{BuildingRecord, GeoBbox, LonLat};
use crate::viewer::CameraPreset;

/// Horizontal clearance from walls and vertical clearance above roofs (metres).
pub(super) const CLEARANCE_M: f64 = 4.0;
/// Sight-line sample spacing (metres).
const RAY_STEP_M: f64 = 5.0;
/// Fraction of the sight line (from the eye) that must be unobstructed; the far part may
/// legitimately enter the framed building.
const RAY_CHECK_FRACTION: f64 = 0.5;
/// Height gained above the tallest obstacle when no orbit position is free.
const RAISE_ABOVE_M: f64 = 25.0;
const ORBIT_STEPS: u32 = 24;
/// Eye distances tried (fractions of the preset's own) before lifting the eye.
const DISTANCE_FRACTIONS: [f64; 4] = [1.0, 0.7, 0.45, 0.25];
/// Search spacing and radius for an open ground spot (metres).
const OPEN_STEP_M: f64 = 8.0;
const OPEN_RADIUS_M: f64 = 160.0;

/// Even-odd point-in-ring test in lon/lat.
pub(super) fn ring_contains(ring: &[LonLat], p: LonLat) -> bool {
    let Some(&last) = ring.last() else {
        return false;
    };
    let mut inside = false;
    let mut prev = last;
    for &q in ring {
        if (q.lat > p.lat) != (prev.lat > p.lat)
            && p.lon < (prev.lon - q.lon) * (p.lat - q.lat) / (prev.lat - q.lat) + q.lon
        {
            inside = !inside;
        }
        prev = q;
    }
    inside
}

/// A building volume: footprint, its bbox and absolute roof top.
struct Volume<'a> {
    building: &'a BuildingRecord,
    bbox: GeoBbox,
    top_m: f64,
}

/// Buildings near one preset, indexed for repeated point tests.
pub(super) struct Obstacles<'a> {
    volumes: Vec<Volume<'a>>,
}

impl<'a> Obstacles<'a> {
    /// Volumes whose bbox lies within `radius_m` of `around`.
    pub(super) fn near(buildings: &'a [BuildingRecord], around: LonLat, radius_m: f64) -> Self {
        let volumes = buildings
            .iter()
            .filter_map(|b| {
                let bbox = b.footprint.bbox()?;
                let (dx, dy) = delta_m(around, bbox.center());
                let reach = radius_m + bbox.width_m().max(bbox.height_m());
                (dx * dx + dy * dy <= reach * reach).then(|| Volume {
                    building: b,
                    bbox,
                    top_m: f64::from(b.ground_elev_m) + f64::from(b.height_m),
                })
            })
            .collect();
        Self { volumes }
    }

    /// Whether `p` at height `h` is inside a volume, inflated by `pad_m` horizontally and
    /// [`CLEARANCE_M`] vertically.
    fn blocked(&self, p: LonLat, h: f64, pad_m: f64) -> bool {
        let pad_lat = pad_m / 110_574.0;
        let pad_lon = pad_m / (111_320.0 * libm::cos(p.lat.to_radians()).max(0.05));
        let probes = [
            (0.0, 0.0),
            (pad_lon, 0.0),
            (-pad_lon, 0.0),
            (0.0, pad_lat),
            (0.0, -pad_lat),
        ];
        self.volumes.iter().any(|v| {
            h < v.top_m + CLEARANCE_M
                && probes.iter().any(|(dl, dt)| {
                    let q = LonLat {
                        lon: p.lon + dl,
                        lat: p.lat + dt,
                    };
                    v.bbox.contains_point(q.lon, q.lat)
                        && ring_contains(&v.building.footprint.exterior, q)
                })
        })
    }

    /// Eye outside all volumes (with clearance) and the near half of the sight line free.
    pub(super) fn preset_clear(&self, p: &CameraPreset) -> bool {
        let [cl, ct, ch] = p.camera;
        let [tl, tt, th] = p.target;
        let eye = LonLat { lon: cl, lat: ct };
        if self.blocked(eye, ch, CLEARANCE_M) {
            return false;
        }
        let (dx, dy) = delta_m(eye, LonLat { lon: tl, lat: tt });
        let len = libm::sqrt(dx * dx + dy * dy + (th - ch) * (th - ch));
        let n = libm::ceil(len * RAY_CHECK_FRACTION / RAY_STEP_M).clamp(1.0, 400.0) as u32;
        (1..=n).all(|k| {
            let t = RAY_CHECK_FRACTION * f64::from(k) / f64::from(n);
            let q = LonLat {
                lon: cl + (tl - cl) * t,
                lat: ct + (tt - ct) * t,
            };
            !self.blocked(q, ch + (th - ch) * t, 0.0)
        })
    }

    fn tallest_top(&self) -> Option<f64> {
        self.volumes.iter().map(|v| v.top_m).reduce(f64::max)
    }
}

/// Returns `p` unchanged when clear; otherwise orbits the camera around its target (same
/// distance and height) to the nearest free bearing, and as a last resort lifts the eye above
/// every nearby roof.
#[must_use]
pub(super) fn ensure_clear(p: CameraPreset, buildings: &[BuildingRecord]) -> CameraPreset {
    let target = LonLat {
        lon: p.target[0],
        lat: p.target[1],
    };
    let (ex, ey) = delta_m(
        target,
        LonLat {
            lon: p.camera[0],
            lat: p.camera[1],
        },
    );
    let dist = libm::sqrt(ex * ex + ey * ey).max(1.0);
    let obstacles = Obstacles::near(buildings, target, dist + 50.0);
    if obstacles.preset_clear(&p) {
        return p;
    }
    let base = libm::atan2(ey, ex);
    let step = core::f64::consts::TAU / f64::from(ORBIT_STEPS);
    let ids = (p.id.as_str(), p.label.as_str());
    for frac in DISTANCE_FRACTIONS {
        for k in 0..=ORBIT_STEPS / 2 {
            for sign in [1.0, -1.0] {
                let a = base + sign * step * f64::from(k);
                let dir = (libm::cos(a), libm::sin(a));
                let c = look_at(ids, target, p.target[2], dir, dist * frac, p.camera[2]);
                if obstacles.preset_clear(&c) {
                    return c;
                }
            }
        }
    }
    let top = obstacles.tallest_top().unwrap_or(p.camera[2]);
    let mut lifted = p.clone();
    lifted.camera[2] = lifted.camera[2].max(top + RAISE_ABOVE_M);
    lifted
}

/// Nearest point to `at` (within [`OPEN_RADIUS_M`]) that is outside every footprint by at
/// least [`CLEARANCE_M`], e.g. a street or square for a ground-level view.
#[must_use]
pub(super) fn open_ground_near(at: LonLat, buildings: &[BuildingRecord]) -> Option<LonLat> {
    let obstacles = Obstacles::near(buildings, at, OPEN_RADIUS_M + CLEARANCE_M);
    let n = (OPEN_RADIUS_M / OPEN_STEP_M) as i32;
    let m_lon = 111_320.0 * libm::cos(at.lat.to_radians()).max(0.05);
    let mut best: Option<(f64, LonLat)> = None;
    for i in -n..=n {
        for j in -n..=n {
            let (dx, dy) = (f64::from(i) * OPEN_STEP_M, f64::from(j) * OPEN_STEP_M);
            let d2 = dx * dx + dy * dy;
            if d2 > OPEN_RADIUS_M * OPEN_RADIUS_M || best.is_some_and(|(b, _)| b <= d2) {
                continue;
            }
            let q = LonLat {
                lon: at.lon + dx / m_lon,
                lat: at.lat + dy / 110_574.0,
            };
            if !obstacles.blocked(q, f64::NEG_INFINITY, CLEARANCE_M) {
                best = Some((d2, q));
            }
        }
    }
    best.map(|(_, q)| q)
}
