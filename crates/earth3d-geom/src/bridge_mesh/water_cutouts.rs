//! Water cutouts (pier and islet rings) beneath a modelled deck are flooded again so the terrain
//! does not show slivers of the bridge's own piers where the elevation model carries the deck.

use earth3d_core::{BridgeSpec, LonLat, WaterPolygon};

const M_PER_DEG_LAT: f64 = 110_574.0;
const M_PER_DEG_LON_EQ: f64 = 111_320.0;
/// Larger rings are real islands or quays, never a pier footing.
const MAX_CUTOUT_M2: f64 = 8_000.0;
/// A cutout counts as under the deck when its centroid is within this distance of the deck edge.
const REACH_BEYOND_DECK_M: f64 = 40.0;

/// Removes small interior rings of `waters` that lie beneath a bridge in `bridges`; returns how
/// many were removed.
pub fn drop_water_cutouts_under_bridges(
    waters: &mut [WaterPolygon],
    bridges: &[BridgeSpec],
) -> usize {
    let mut dropped = 0;
    for water in waters {
        let before = water.polygon.interiors.len();
        water
            .polygon
            .interiors
            .retain(|ring| !is_pier_under_deck(ring, bridges));
        dropped += before - water.polygon.interiors.len();
    }
    dropped
}

fn is_pier_under_deck(ring: &[LonLat], bridges: &[BridgeSpec]) -> bool {
    let Some(first) = ring.first() else {
        return false;
    };
    let m_lon = M_PER_DEG_LON_EQ * first.lat.to_radians().cos().max(0.05);
    let xy = |p: &LonLat| {
        (
            (p.lon - first.lon) * m_lon,
            (p.lat - first.lat) * M_PER_DEG_LAT,
        )
    };
    let pts: Vec<(f64, f64)> = ring.iter().map(xy).collect();
    if area(&pts) > MAX_CUTOUT_M2 {
        return false;
    }
    let n = pts.len() as f64;
    let c = (
        pts.iter().map(|p| p.0).sum::<f64>() / n,
        pts.iter().map(|p| p.1).sum::<f64>() / n,
    );
    bridges.iter().any(|b| {
        let line: Vec<(f64, f64)> = b.centerline.iter().map(xy).collect();
        let reach = f64::from(b.deck_width_m) * 0.5 + REACH_BEYOND_DECK_M;
        line.windows(2).any(|w| match (w.first(), w.get(1)) {
            (Some(&a), Some(&e)) => segment_distance(c, a, e) <= reach,
            _ => false,
        })
    })
}

fn area(pts: &[(f64, f64)]) -> f64 {
    let mut s = 0.0;
    for (i, a) in pts.iter().enumerate() {
        if let Some(b) = pts.get((i + 1) % pts.len()) {
            s += a.0 * b.1 - b.0 * a.1;
        }
    }
    s.abs() * 0.5
}

fn segment_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a.0 + dx * t - p.0).hypot(a.1 + dy * t - p.1)
}

#[cfg(test)]
mod tests;
