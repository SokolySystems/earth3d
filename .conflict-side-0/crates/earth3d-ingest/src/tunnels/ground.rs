//! Portal grade from a neighbourhood of DEM samples instead of the single cell under the mouth.

use earth3d_core::LonLat;

use crate::local_frame::LocalFrame;

const RING_RADII_M: [f64; 3] = [18.0, 36.0, 54.0];
const RING_POINTS: usize = 8;
/// Elevation models carry buildings and decks as terrain, which only ever raise a cell, so the
/// grade is a low quantile of the neighbourhood rather than its median.
const QUANTILE: f64 = 0.2;

/// Low-quantile elevation around `at`, or `None` when no sample is available.
pub(super) fn robust_ground_m(sample: &dyn Fn(LonLat) -> Option<f32>, at: LonLat) -> Option<f32> {
    let frame = LocalFrame::new(at);
    let mut values: Vec<f32> = sample(at).into_iter().collect();
    for r in RING_RADII_M {
        for k in 0..RING_POINTS {
            let a = std::f64::consts::TAU * (k as f64) / (RING_POINTS as f64);
            let p = frame.to_lonlat(r * a.cos(), r * a.sin());
            values.extend(sample(p));
        }
    }
    values.sort_by(f32::total_cmp);
    let idx = ((values.len().saturating_sub(1)) as f64 * QUANTILE).round() as usize;
    values.get(idx).copied()
}

/// Distance behind the headwall at which the hillside the cutting retains is sampled.
const HILLSIDE_BEHIND_M: f64 = 8.0;
/// Rises below this are DEM noise, not a cutting.
const MIN_RISE_M: f32 = 0.75;

/// Height of the ground at the headwall above the ground at `outer`, the approach's street end,
/// sampled on the centreline and at both wall lines. Buildings and decks only raise DEM cells, so
/// each station takes its lowest sample. Zero when the DEM is flat, falls toward the mouth, or is
/// missing.
pub(super) fn cutting_rise_m(
    sample: &dyn Fn(LonLat) -> Option<f32>,
    at: LonLat,
    heading_deg: f32,
    width_m: f32,
    outer: LonLat,
) -> f32 {
    let frame = LocalFrame::new(at);
    let (s, c) = f64::from(heading_deg).to_radians().sin_cos();
    let half = f64::from(width_m) * 0.5;
    let station = |centre: (f64, f64)| -> Option<f32> {
        [-half, 0.0, half]
            .iter()
            .filter_map(|&lat| sample(frame.to_lonlat(centre.0 + c * lat, centre.1 - s * lat)))
            .min_by(f32::total_cmp)
    };
    match (
        station((s * HILLSIDE_BEHIND_M, c * HILLSIDE_BEHIND_M)),
        station(frame.to_xy(outer)),
    ) {
        (Some(head), Some(start)) if head - start >= MIN_RISE_M => head - start,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests;
