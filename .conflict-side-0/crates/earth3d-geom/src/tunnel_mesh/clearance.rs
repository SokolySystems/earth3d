//! Buildings standing on a portal's open-cut approach are data errors or stale footprints: the
//! approach roadway and wing walls occupy that ground, so those footprints are cleared.

use earth3d_core::{BuildingRecord, FootprintPolygon, LonLat, TunnelPortalSpec};

const M_PER_DEG_LAT: f64 = 110_574.0;
const M_PER_DEG_LON_EQ: f64 = 111_320.0;
/// Margin beyond the wing walls kept clear, and past the headwall face so the cap is not buried.
const SIDE_MARGIN_M: f64 = 3.5;
const FACE_MARGIN_M: f64 = 1.0;
const SAMPLE_STEP_M: f64 = 4.0;

/// Removes buildings overlapping any portal's approach corridor; returns how many were removed.
pub fn suppress_buildings_overlapping_tunnel_approaches(
    buildings: &mut Vec<BuildingRecord>,
    tunnels: &[TunnelPortalSpec],
) -> usize {
    let before = buildings.len();
    buildings.retain(|b| !tunnels.iter().any(|t| overlaps_approach(&b.footprint, t)));
    before.saturating_sub(buildings.len())
}

struct Corridor {
    origin: LonLat,
    m_per_deg_lon: f64,
    fwd: (f64, f64),
    half_w: f64,
    len: f64,
}

impl Corridor {
    /// One corridor per straight stretch of the approach cutting.
    fn legs(t: &TunnelPortalSpec) -> Vec<Self> {
        t.approach_legs()
            .into_iter()
            .map(|leg| {
                let rad = f64::from(leg.heading_deg).to_radians();
                Self {
                    origin: leg.inner,
                    m_per_deg_lon: M_PER_DEG_LON_EQ * leg.inner.lat.to_radians().cos().max(0.05),
                    fwd: (rad.sin(), rad.cos()),
                    half_w: f64::from(t.width_m) * 0.5 + SIDE_MARGIN_M,
                    len: f64::from(leg.len_m),
                }
            })
            .collect()
    }

    fn local(&self, p: LonLat) -> (f64, f64) {
        (
            (p.lon - self.origin.lon) * self.m_per_deg_lon,
            (p.lat - self.origin.lat) * M_PER_DEG_LAT,
        )
    }

    /// Along-axis (positive into the tunnel) and lateral offsets of a local point.
    fn along_lateral(&self, xy: (f64, f64)) -> (f64, f64) {
        (
            xy.0 * self.fwd.0 + xy.1 * self.fwd.1,
            xy.0 * self.fwd.1 - xy.1 * self.fwd.0,
        )
    }

    fn contains(&self, xy: (f64, f64)) -> bool {
        let (a, l) = self.along_lateral(xy);
        a >= -self.len && a <= FACE_MARGIN_M && l.abs() <= self.half_w
    }

    fn at(&self, along: f64, lateral: f64) -> (f64, f64) {
        (
            self.fwd.0 * along + self.fwd.1 * lateral,
            self.fwd.1 * along - self.fwd.0 * lateral,
        )
    }
}

fn overlaps_approach(fp: &FootprintPolygon, t: &TunnelPortalSpec) -> bool {
    Corridor::legs(t).iter().any(|c| overlaps_corridor(fp, c))
}

fn overlaps_corridor(fp: &FootprintPolygon, c: &Corridor) -> bool {
    let ring: Vec<(f64, f64)> = fp.exterior.iter().map(|p| c.local(*p)).collect();
    if ring.iter().any(|p| c.contains(*p)) {
        return true;
    }
    // A footprint can swallow the corridor without a vertex inside it.
    let steps = (c.len / SAMPLE_STEP_M).ceil() as usize;
    (0..=steps).any(|i| {
        let along = -c.len * (i as f64) / (steps.max(1) as f64);
        [-c.half_w, 0.0, c.half_w]
            .iter()
            .any(|&l| inside(&ring, c.at(along, l)))
    })
}

fn inside(ring: &[(f64, f64)], p: (f64, f64)) -> bool {
    let mut hit = false;
    let mut prev = match ring.last() {
        Some(&q) => q,
        None => return false,
    };
    for &cur in ring {
        if (cur.1 > p.1) != (prev.1 > p.1)
            && p.0 < (prev.0 - cur.0) * (p.1 - cur.1) / (prev.1 - cur.1) + cur.0
        {
            hit = !hit;
        }
        prev = cur;
    }
    hit
}

#[cfg(test)]
mod tests;
