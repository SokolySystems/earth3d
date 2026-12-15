//! Visual street lighting inferred before tile clipping. Only populated blocks
//! get lamps, so an isolated road cannot light an entire rural corridor.

use super::filters::point_in_clip_ring;
use earth3d_core::{GeoBbox, LonLat, RoadClass, RoadSegment};
use earth3d_geom::ExclusionPolygon;
use std::collections::HashSet;

const NORTH_M: f64 = 110_574.0;
fn east_m(lat: f64) -> f64 {
    111_320.0 * lat.to_radians().cos().max(0.01)
}

pub(super) fn infer(
    roads: &[RoadSegment],
    centroids: impl Iterator<Item = LonLat>,
    bounds: GeoBbox,
    clip: Option<&[(f64, f64)]>,
    exclusions: &[ExclusionPolygon],
) -> Vec<(LonLat, RoadClass)> {
    if roads.is_empty() {
        return Vec::new();
    }
    let scale = east_m(bounds.center().lat);
    let cell = |p: LonLat, step: f64| {
        (
            (p.lon * scale / step).floor() as i32,
            (p.lat * NORTH_M / step).floor() as i32,
        )
    };
    let blocks: HashSet<_> = centroids.map(|p| cell(p, 80.0)).collect();
    if blocks.is_empty() {
        return Vec::new();
    }
    let mut occupied = HashSet::new();
    let mut lights = Vec::new();
    for road in roads {
        sample(road, |p| {
            if !bounds.contains_point(p.lon, p.lat)
                || clip.is_some_and(|ring| !point_in_clip_ring(p.lon, p.lat, ring))
                || exclusions
                    .iter()
                    .any(|zone| zone.bbox.contains_point(p.lon, p.lat))
            {
                return;
            }
            let (x, y) = cell(p, 80.0);
            let urban = (x - 1..=x + 1).any(|i| (y - 1..=y + 1).any(|j| blocks.contains(&(i, j))));
            if urban && occupied.insert(cell(p, 4.0)) {
                lights.push((p, road.class));
            }
        });
    }
    lights
}

// Keep stationing across bends, upstream splits and tile boundaries. Alternating
// the lit curb avoids parallel pairs of bright points on narrow streets.
fn sample(road: &RoadSegment, mut emit: impl FnMut(LonLat)) {
    if road.level != 0 || road.is_bridge || road.on_structure || !road.v_start_m.is_finite() {
        return;
    }
    let step = match road.class {
        RoadClass::Arterial => 26.0,
        RoadClass::Local => 40.0,
        _ => return,
    };
    let mut start = f64::from(road.v_start_m).rem_euclid(2.0 * step);
    for (index, pair) in road.points.windows(2).enumerate() {
        let [a, b] = pair else {
            continue;
        };
        let scale = east_m((a.lat + b.lat) * 0.5);
        let dx = (b.lon - a.lon) * scale;
        let dy = (b.lat - a.lat) * NORTH_M;
        let length = dx.hypot(dy);
        // Densified roads are local. Reject invalid or antimeridian-spanning edges.
        if !length.is_finite() || !(0.001..=10_000.0).contains(&length) {
            continue;
        }
        let shared = road.shared_edges_along(index);
        let left = f64::from(road.half_width_at(index));
        let right = f64::from(road.half_width_at(index + 1));
        let mut station = ((start / step - 0.5).ceil() + 0.5) * step;
        while station < start + length && !(shared.left && shared.right) {
            let t = (station - start) / length;
            let towards_left =
                shared.right || (!shared.left && station.rem_euclid(2.0 * step) < step);
            let offset = (left + (right - left) * t).clamp(1.0, 18.0)
                * if towards_left { 1.0 } else { -1.0 };
            emit(LonLat {
                lon: a.lon + (dx * t - dy / length * offset) / scale,
                lat: a.lat + (dy * t + dx / length * offset) / NORTH_M,
            });
            station += step;
        }
        start = (start + length).rem_euclid(2.0 * step);
    }
}

#[cfg(test)]
mod tests;
