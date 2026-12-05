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

#[cfg(test)]
mod tests;
