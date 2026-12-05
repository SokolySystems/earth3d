//! Terrain sampling and typology selection for footprint-derived (non-curated) bridges.

use earth3d_core::{BridgeSpec, BridgeStyle, LonLat};

use super::osm::Alignment;
use crate::raster::TerrariumDemSampler;

#[cfg(test)]
mod tests;

/// Terrarium zoom matching the terrain mesh the viewer drapes under bridge decks.
pub(super) const DEM_ZOOM: u8 = 12;

const STATION_SPACING_M: f64 = 20.0;
const MAX_STATIONS: usize = 240;
/// Elevation at or below which a DEM sample is treated as a water surface.
const WATER_LEVEL_M: f32 = 1.5;

/// Samples terrain along the centerline.
///
/// `classify` picks the typology from the profile when tags and pylons did not decide it. Spans
/// that rely on the terrain-following generic path (beam, arch, cable-stayed) keep the full
/// profile; tower-and-cable spans only take their approach elevation from it.
pub(super) fn apply_terrain(spec: &mut BridgeSpec, dem: &TerrariumDemSampler, classify: bool) {
    let (Some(&a), Some(&b)) = (spec.centerline.first(), spec.centerline.last()) else {
        return;
    };
    let span_m = approx_dist_m(a, b);
    let stations = ((span_m / STATION_SPACING_M).ceil() as usize).clamp(8, MAX_STATIONS);
    let mut profile = Vec::with_capacity(stations.wrapping_add(1));
    for i in 0..=stations {
        let t = (i as f64) / (stations as f64);
        let lon = a.lon + (b.lon - a.lon) * t;
        let lat = a.lat + (b.lat - a.lat) * t;
        let Some(h) = dem.sample_elevation_m(lon, lat) else {
            return;
        };
        profile.push(h);
    }
    if classify {
        spec.style = classify_style(&profile, span_m as f32);
    }
    if let (Some(&g0), Some(&g1)) = (profile.first(), profile.last()) {
        spec.approach_elev_m = (0.5 * (g0 + g1)).max(0.0) + 0.35;
    }
    if matches!(
        spec.style,
        BridgeStyle::Beam | BridgeStyle::Arch | BridgeStyle::CableStayed
    ) {
        spec.ground_profile_m = profile;
    }
}

/// Lays a girder deck on `alignment` instead of the straight axis, with the terrain sampled
/// under the line it follows.
pub(super) fn follow_alignment(
    spec: &mut BridgeSpec,
    alignment: Alignment,
    dem: Option<&TerrariumDemSampler>,
) {
    spec.centerline = alignment.line;
    spec.deck_width_m = alignment.width_m;
    let Some(profile) = dem.and_then(|dem| profile_along(&spec.centerline, dem)) else {
        return;
    };
    if let (Some(&g0), Some(&g1)) = (profile.first(), profile.last()) {
        spec.approach_elev_m = (0.5 * (g0 + g1)).max(0.0) + 0.35;
    }
    spec.ground_profile_m = profile;
}

/// Terrain at stations evenly spaced by distance along `line`, endpoints included.
fn profile_along(line: &[LonLat], dem: &TerrariumDemSampler) -> Option<Vec<f32>> {
    let mut cum = vec![0.0];
    for pair in line.windows(2) {
        let [a, b] = pair else { continue };
        cum.push(cum.last().copied().unwrap_or(0.0) + approx_dist_m(*a, *b));
    }
    let total = cum.last().copied().filter(|t| *t > 0.0)?;
    let stations = ((total / STATION_SPACING_M).ceil() as usize).clamp(8, MAX_STATIONS);
    (0..=stations)
        .map(|i| {
            let s = total * (i as f64) / (stations as f64);
            let seg = cum
                .partition_point(|c| *c <= s)
                .clamp(1, line.len().saturating_sub(1));
            let (a, b) = (line.get(seg - 1)?, line.get(seg)?);
            let (s0, s1) = (*cum.get(seg - 1)?, *cum.get(seg)?);
            let t = if s1 > s0 {
                ((s - s0) / (s1 - s0)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            dem.sample_elevation_m(a.lon + (b.lon - a.lon) * t, a.lat + (b.lat - a.lat) * t)
        })
        .collect()
}

/// Chooses cable-stayed over long water crossings, deck arch over deep gorges, beam on piers otherwise.
pub(super) fn classify_style(profile: &[f32], span_m: f32) -> BridgeStyle {
    let n = profile.len();
    if n < 8 {
        return BridgeStyle::Beam;
    }
    let lo = n / 10;
    let hi = n - lo;
    let interior = profile.get(lo..hi).unwrap_or(&[]);
    let (Some(&g0), Some(&g1)) = (profile.first(), profile.last()) else {
        return BridgeStyle::Beam;
    };
    let interior_min = interior.iter().copied().fold(f32::INFINITY, f32::min);
    let depth = g0.min(g1) - interior_min;
    let wet = interior.iter().filter(|&&h| h <= WATER_LEVEL_M).count();
    let wet_frac = (wet as f32) / (interior.len().max(1) as f32);
    if (480.0..=3000.0).contains(&span_m) && depth >= 2.0 && wet_frac >= 0.3 {
        BridgeStyle::CableStayed
    } else if (150.0..=600.0).contains(&span_m) && depth >= 25.0 {
        BridgeStyle::Arch
    } else {
        BridgeStyle::Beam
    }
}

fn approx_dist_m(a: LonLat, b: LonLat) -> f64 {
    let mid_lat = (a.lat + b.lat) * 0.5;
    let dx = (a.lon - b.lon) * 111_320.0 * mid_lat.to_radians().cos().abs().max(0.1);
    let dy = (a.lat - b.lat) * 110_574.0;
    dx.hypot(dy)
}
