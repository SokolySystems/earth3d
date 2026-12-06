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
/// Longest water span a girder clears between two piers; only a longer one calls for cables.
const MAX_GIRDER_WATER_SPAN_M: f32 = 300.0;
/// Distance to each side of the axis, as a fraction of the water span, at which a crossing still
/// has water on both hands. A structure following a shore has land on one of them.
const FLANK_REACH: f64 = 0.25;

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
        let flanks = |station: usize, reach_m: f64| {
            let t = (station as f64) / (stations as f64);
            let left = offset_from_axis(a, b, t, reach_m)?;
            let right = offset_from_axis(a, b, t, -reach_m)?;
            Some([
                dem.sample_elevation_m(left.lon, left.lat)?,
                dem.sample_elevation_m(right.lon, right.lat)?,
            ])
        };
        spec.style = classify_style(&profile, span_m as f32, &flanks);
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

/// Chooses cable-stayed over a long water crossing, deck arch over a deep gorge, beam on piers
/// otherwise.
///
/// `flanks` gives the ground to the left and right of a profile station at a distance from the
/// axis. Low ground under the axis is not enough to raise towers: a trestle along a river bank
/// and a causeway over tidal flats both show it, so the water must be one span between two
/// banks, too long for a girder, and lie on both sides of the structure.
pub(super) fn classify_style(
    profile: &[f32],
    span_m: f32,
    flanks: &dyn Fn(usize, f64) -> Option<[f32; 2]>,
) -> BridgeStyle {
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
    if (480.0..=3000.0).contains(&span_m) && crosses_open_water(profile, span_m, flanks) {
        BridgeStyle::CableStayed
    } else if (150.0..=600.0).contains(&span_m) && depth >= 25.0 {
        BridgeStyle::Arch
    } else {
        BridgeStyle::Beam
    }
}

/// Whether the longest water span under the axis is a crossing only cables clear.
fn crosses_open_water(
    profile: &[f32],
    span_m: f32,
    flanks: &dyn Fn(usize, f64) -> Option<[f32; 2]>,
) -> bool {
    let Some((first, end)) = main_water_span(profile) else {
        return false;
    };
    let station_m = span_m / (profile.len().saturating_sub(1).max(1) as f32);
    let water_m = ((end - first) as f32) * station_m;
    if water_m <= MAX_GIRDER_WATER_SPAN_M {
        return false;
    }
    // An oblique crossing nears a bank on one hand towards each end of the span, so only its
    // middle half is asked for water on both.
    let quarter = (end - first) / 4;
    let middle = (first + quarter)..(end - quarter).max(first + quarter + 1);
    let reach_m = FLANK_REACH * f64::from(water_m);
    let open = middle
        .clone()
        .filter(|&i| flanks(i, reach_m).is_some_and(|sides| sides.iter().all(|&h| is_water(h))))
        .count();
    2 * open > middle.len()
}

/// Longest run of water stations with a bank at each end, as a half-open station range. Water
/// that reaches an end of the profile has no bank there: the structure stands in it or beside it
/// instead of crossing it.
fn main_water_span(profile: &[f32]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    let mut start: Option<usize> = None;
    for (i, &h) in profile.iter().enumerate() {
        match (is_water(h), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if s > 0 && best.is_none_or(|(a, b)| i - s > b - a) {
                    best = Some((s, i));
                }
                start = None;
            }
            _ => {}
        }
    }
    best
}

fn is_water(elevation_m: f32) -> bool {
    elevation_m <= WATER_LEVEL_M
}

/// Point `reach_m` to the left of the axis `a`-`b` at fraction `t` along it (right when negative).
fn offset_from_axis(a: LonLat, b: LonLat, t: f64, reach_m: f64) -> Option<LonLat> {
    let mid_lat = (a.lat + b.lat) * 0.5;
    let m_per_lon = 111_320.0 * mid_lat.to_radians().cos().abs().max(0.1);
    let m_per_lat = 110_574.0;
    let (dx, dy) = ((b.lon - a.lon) * m_per_lon, (b.lat - a.lat) * m_per_lat);
    let len = dx.hypot(dy);
    (len > 0.0).then(|| LonLat {
        lon: a.lon + (b.lon - a.lon) * t - dy / len * reach_m / m_per_lon,
        lat: a.lat + (b.lat - a.lat) * t + dx / len * reach_m / m_per_lat,
    })
}

fn approx_dist_m(a: LonLat, b: LonLat) -> f64 {
    let mid_lat = (a.lat + b.lat) * 0.5;
    let dx = (a.lon - b.lon) * 111_320.0 * mid_lat.to_radians().cos().abs().max(0.1);
    let dy = (a.lat - b.lat) * 110_574.0;
    dx.hypot(dy)
}
