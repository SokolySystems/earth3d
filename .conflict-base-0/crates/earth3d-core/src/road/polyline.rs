//! Length-parameterised WGS84 polyline slicing and densification for road centrelines.

use alloc::vec::Vec;

use crate::building::LonLat;

const M_PER_DEG_LAT: f64 = 110_574.0;
const M_PER_DEG_LON_EQ: f64 = 111_320.0;

fn local_dist_m(a: LonLat, b: LonLat) -> f64 {
    let mid_lat = (0.5 * (a.lat + b.lat)).to_radians();
    let dx = (b.lon - a.lon) * M_PER_DEG_LON_EQ * libm::cos(mid_lat);
    let dy = (b.lat - a.lat) * M_PER_DEG_LAT;
    libm::sqrt(dx * dx + dy * dy)
}

fn lerp(a: LonLat, b: LonLat, t: f64) -> LonLat {
    LonLat {
        lon: a.lon + (b.lon - a.lon) * t,
        lat: a.lat + (b.lat - a.lat) * t,
    }
}

/// Approximate planar length of `points` in metres (local equirectangular metric).
#[must_use]
pub fn polyline_length_m(points: &[LonLat]) -> f64 {
    points.windows(2).fold(0.0, |acc, w| match w {
        [a, b] => acc + local_dist_m(*a, *b),
        _ => acc,
    })
}

/// Extracts the sub-polyline between length fractions `t0 < t1` (both clamped to `0..=1`).
///
/// Overture `between` ranges are expressed as such fractions of the feature length.
#[must_use]
pub fn slice_polyline(points: &[LonLat], t0: f64, t1: f64) -> Vec<LonLat> {
    let total = polyline_length_m(points);
    let (t0, t1) = (t0.clamp(0.0, 1.0), t1.clamp(0.0, 1.0));
    if total <= 0.0 || t1 <= t0 {
        return Vec::new();
    }
    let (d0, d1) = (t0 * total, t1 * total);
    let mut out = Vec::new();
    let mut walked = 0.0;
    for w in points.windows(2) {
        let [a, b] = w else { continue };
        let seg = local_dist_m(*a, *b);
        let (s0, s1) = (walked, walked + seg);
        walked = s1;
        if seg <= 0.0 || s1 < d0 || s0 > d1 {
            continue;
        }
        if out.is_empty() {
            out.push(lerp(*a, *b, ((d0 - s0) / seg).clamp(0.0, 1.0)));
        }
        if s1 <= d1 {
            out.push(*b);
        } else {
            out.push(lerp(*a, *b, ((d1 - s0) / seg).clamp(0.0, 1.0)));
            break;
        }
    }
    out.dedup_by(|b, a| local_dist_m(*a, *b) < 0.01);
    out
}

/// Inserts vertices so no edge exceeds `max_step_m`, and drops near-duplicate vertices.
///
/// Dense vertices let the ribbon follow the DEM instead of cutting through hills between
/// sparse upstream nodes.
#[must_use]
pub fn densify_polyline(points: &[LonLat], max_step_m: f64) -> Vec<LonLat> {
    let mut out: Vec<LonLat> = Vec::with_capacity(points.len());
    for &p in points {
        let Some(&prev) = out.last() else {
            out.push(p);
            continue;
        };
        let d = local_dist_m(prev, p);
        if d < 0.05 {
            continue;
        }
        if max_step_m > 0.0 && d > max_step_m {
            let steps = libm::ceil(d / max_step_m) as u32;
            for k in 1..steps {
                out.push(lerp(prev, p, f64::from(k) / f64::from(steps)));
            }
        }
        out.push(p);
    }
    out
}
