//! Deck surface elevation along a bridge: the one profile both the deck meshes and the road
//! ribbons seated on them are built from.

use earth3d_core::{BridgeSpec, BridgeStyle, geodetic_to_enu};
use glam::Vec3;

use super::generic;

/// Stations along a tower-and-cable or truss deck `total` metres long.
pub(super) fn arch_station_count(br: &BridgeSpec, total: f32) -> usize {
    if br.style == BridgeStyle::Beam {
        (total / 36.0).ceil().clamp(6.0, 28.0) as usize
    } else {
        (total / 24.0).ceil().clamp(24.0, 110.0) as usize
    }
}

/// Deck elevation (metres above datum) at normalized distance `t`: a parabola from the approach
/// level at both abutments to the clearance level at mid-span.
pub(super) fn arch_elevation_m(br: &BridgeSpec, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    br.approach_elev_m + (br.deck_clearance_m - br.approach_elev_m) * 4.0 * t * (1.0 - t)
}

/// Horizontal length of the centreline in metres.
#[must_use]
pub fn deck_axis_length_m(br: &BridgeSpec) -> f32 {
    let Some(first) = br.centerline.first() else {
        return 0.0;
    };
    let origin = (first.lon, first.lat, 0.0);
    let pts: Vec<Vec3> = br
        .centerline
        .iter()
        .map(|p| super::to_yup(geodetic_to_enu(p.lon, p.lat, 0.0, origin)))
        .collect();
    super::polyline_lengths(&pts).1
}

/// Elevation (metres above datum) of the main deck surface at normalized distance `frac` along
/// the centreline, as meshed: linear between the deck's stations. `None` for spans too short to
/// be meshed.
#[must_use]
pub fn deck_surface_elevation_m(br: &BridgeSpec, frac: f32) -> Option<f32> {
    let total = deck_axis_length_m(br);
    let stations: Vec<f32> = if br.ground_profile_m.is_empty() {
        if total < super::MIN_ARCH_SPAN_M {
            return None;
        }
        let steps = arch_station_count(br, total);
        (0..=steps)
            .map(|i| arch_elevation_m(br, i as f32 / steps as f32))
            .collect()
    } else {
        generic::deck_profile_abs(br, total)?.1
    };
    let n = stations.len();
    if n < 2 {
        return None;
    }
    let f = frac.clamp(0.0, 1.0) * ((n - 1) as f32);
    let i = (f as usize).min(n - 2);
    let (a, b) = (*stations.get(i)?, *stations.get(i + 1)?);
    Some(a + (b - a) * (f - i as f32))
}
