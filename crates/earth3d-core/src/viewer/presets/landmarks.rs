//! Bridge and waterfront presets derived from linear and polygonal features.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use super::clearance::ring_contains;
use super::{delta_m, look_at};
use crate::building::{GeoBbox, LonLat};
use crate::road::{densify_polyline, polyline_length_m};
use crate::viewer::{CameraPreset, LandmarkLine};
use crate::water::WaterPolygon;

/// Shortest bridge worth a dedicated view (metres).
const MIN_BRIDGE_M: f64 = 60.0;

fn unit(v: (f64, f64)) -> Option<(f64, f64)> {
    let len = libm::sqrt(v.0 * v.0 + v.1 * v.1);
    (len > 1e-6).then(|| (v.0 / len, v.1 / len))
}

/// Pieces closer than this at their ends belong to the same structure.
const JOIN_M: f64 = 40.0;

fn dist2_m(a: LonLat, b: LonLat) -> f64 {
    let d = delta_m(a, b);
    d.0 * d.0 + d.1 * d.1
}

fn ends_touch(a: &LandmarkLine, b: &LandmarkLine) -> bool {
    let ends = |l: &LandmarkLine| [l.points.first().copied(), l.points.last().copied()];
    ends(a).iter().flatten().any(|p| {
        ends(b)
            .iter()
            .flatten()
            .any(|q| dist2_m(*p, *q) <= JOIN_M * JOIN_M)
    })
}

/// Splits same-named pieces into end-connected structures, so one name shared by distant
/// bridges (a transit line, a ring road) never fuses them into a single landmark.
fn connected_structures<'a>(pieces: &[&'a LandmarkLine]) -> Vec<Vec<&'a LandmarkLine>> {
    let mut component: Vec<usize> = (0..pieces.len()).collect();
    let mut changed = true;
    while changed {
        changed = false;
        for (i, a) in pieces.iter().enumerate() {
            for (j, b) in pieces.iter().enumerate().skip(i.wrapping_add(1)) {
                let (Some(&ci), Some(&cj)) = (component.get(i), component.get(j)) else {
                    continue;
                };
                if ci != cj && ends_touch(a, b) {
                    let low = ci.min(cj);
                    for c in &mut component {
                        if *c == ci || *c == cj {
                            *c = low;
                        }
                    }
                    changed = true;
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<&'a LandmarkLine>> = BTreeMap::new();
    for (piece, c) in pieces.iter().zip(component) {
        groups.entry(c).or_default().push(piece);
    }
    groups.into_values().collect()
}

/// Groups pieces by name and end-connectivity (upstream data splits bridges into many
/// segments) and frames the longest structure centred inside the region from the side.
/// Spacing of the over-water test along a bridge (metres).
const WATER_SAMPLE_M: f64 = 20.0;

fn in_water(waters: &[&WaterPolygon], p: LonLat) -> bool {
    waters.iter().any(|w| {
        w.polygon
            .bbox()
            .is_some_and(|b| b.contains_point(p.lon, p.lat))
            && ring_contains(&w.polygon.exterior, p)
            && !w.polygon.interiors.iter().any(|h| ring_contains(h, p))
    })
}

/// Metres of the structure that cross water.
fn over_water_m(pieces: &[&LandmarkLine], waters: &[&WaterPolygon]) -> f64 {
    pieces
        .iter()
        .map(|l| {
            let dense = densify_polyline(&l.points, WATER_SAMPLE_M);
            dense
                .windows(2)
                .filter_map(|w| match w {
                    [a, b] => Some((*a, *b)),
                    _ => None,
                })
                .filter(|(a, b)| {
                    let mid = LonLat {
                        lon: 0.5 * (a.lon + b.lon),
                        lat: 0.5 * (a.lat + b.lat),
                    };
                    in_water(waters, mid)
                })
                .map(|(a, b)| libm::sqrt(dist2_m(a, b)))
                .sum::<f64>()
        })
        .sum()
}

/// Frames the structure with the longest water crossing (viaducts over land rank below any
/// bridge over water), falling back to the longest structure when none crosses water.
pub(super) fn longest_bridge(
    bbox: GeoBbox,
    bridges: &[LandmarkLine],
    waters: &[WaterPolygon],
    ground: f64,
) -> Option<CameraPreset> {
    let near_water: Vec<&WaterPolygon> = waters
        .iter()
        .filter(|w| w.polygon.bbox().is_some_and(|b| b.intersects(&bbox)))
        .collect();
    let mut by_name: BTreeMap<String, Vec<&LandmarkLine>> = BTreeMap::new();
    for (i, line) in bridges.iter().enumerate() {
        let key = line.name.clone().unwrap_or_else(|| alloc::format!("#{i}"));
        by_name.entry(key).or_default().push(line);
    }
    let (members, total, (a, b)) = by_name
        .values()
        .flat_map(|g| connected_structures(g))
        .filter_map(|g| {
            let pts: Vec<LonLat> = g.iter().flat_map(|l| l.points.iter().copied()).collect();
            let (a, b) = farthest_pair(&pts)?;
            let mid = (0.5 * (a.lon + b.lon), 0.5 * (a.lat + b.lat));
            bbox.contains_point(mid.0, mid.1).then(|| {
                let len = g.iter().map(|l| polyline_length_m(&l.points)).sum::<f64>();
                let wet = over_water_m(&g, &near_water);
                (g, len, (a, b), wet)
            })
        })
        .max_by(|x, y| x.3.total_cmp(&y.3).then(x.1.total_cmp(&y.1)))
        .map(|(g, len, ends, _)| (g, len, ends))?;
    if total < MIN_BRIDGE_M {
        return None;
    }
    let mid = LonLat {
        lon: 0.5 * (a.lon + b.lon),
        lat: 0.5 * (a.lat + b.lat),
    };
    let axis = unit(delta_m(a, b))?;
    // Perpendicular on the southern side so the view still faces roughly north.
    let side = if axis.0 >= 0.0 {
        (axis.1, -axis.0)
    } else {
        (-axis.1, axis.0)
    };
    let span = libm::sqrt({
        let d = delta_m(a, b);
        d.0 * d.0 + d.1 * d.1
    });
    let dist = (span * 0.7).max(250.0);
    let label = members
        .first()
        .and_then(|l| l.name.clone())
        .unwrap_or_else(|| String::from("Longest Bridge"));
    Some(look_at(
        ("bridge", &label),
        mid,
        ground + 25.0,
        side,
        dist,
        ground + dist * 0.35 + 40.0,
    ))
}

fn farthest_pair(pts: &[LonLat]) -> Option<(LonLat, LonLat)> {
    let first = *pts.first()?;
    let far = |from: LonLat| {
        pts.iter().copied().max_by(|p, q| {
            let (dp, dq) = (delta_m(from, *p), delta_m(from, *q));
            (dp.0 * dp.0 + dp.1 * dp.1).total_cmp(&(dq.0 * dq.0 + dq.1 * dq.1))
        })
    };
    let a = far(first)?;
    Some((a, far(a)?))
}

/// Smallest water body that makes a waterfront (square metres). A fountain or an ornamental
/// pond is lost among the buildings at the distance the view is taken from.
const MIN_WATERFRONT_AREA_M2: f64 = 5_000.0;

/// Least distance a waterfront view's shore keeps from the region's edge (metres). A shore
/// nearer than this has its water outside the region, and the view frames the region's rim.
const MIN_SHORE_INSET_M: f64 = 60.0;

/// Metres from `p` to the nearest edge of `bbox`; negative outside it.
fn edge_distance_m(bbox: GeoBbox, p: LonLat) -> f64 {
    let south_west = LonLat {
        lon: bbox.min_lon,
        lat: bbox.min_lat,
    };
    let north_east = LonLat {
        lon: bbox.max_lon,
        lat: bbox.max_lat,
    };
    let (from_west, from_south) = delta_m(south_west, p);
    let (to_east, to_north) = delta_m(p, north_east);
    from_west.min(from_south).min(to_east).min(to_north)
}

/// Shoreline point of the largest water body nearest the region centre, seen from the land
/// side (camera on the far side of the shore from the water's centroid).
pub(super) fn waterfront(
    bbox: GeoBbox,
    waters: &[WaterPolygon],
    ground: f64,
) -> Option<CameraPreset> {
    let center = bbox.center();
    let mut candidates: Vec<&WaterPolygon> = waters
        .iter()
        .filter(|w| w.polygon.bbox().is_some_and(|b| b.intersects(&bbox)))
        .filter(|w| w.polygon.area_m2() >= MIN_WATERFRONT_AREA_M2)
        .collect();
    candidates.sort_by(|a, b| b.polygon.area_m2().total_cmp(&a.polygon.area_m2()));
    // Large water bodies often reach the region only via a far-away edge; take the largest
    // whose shore nearest the centre is well inside the region.
    let (water, shore) = candidates.into_iter().find_map(|w| {
        nearest_on_ring(center, &w.polygon.exterior)
            .filter(|p| edge_distance_m(bbox, *p) >= MIN_SHORE_INSET_M)
            .map(|p| (w, p))
    })?;
    let toward_land = water
        .polygon
        .centroid()
        .and_then(|c| unit(delta_m(c, shore)))
        .unwrap_or((-0.5, -0.866));
    Some(look_at(
        ("waterfront", "Waterfront"),
        shore,
        ground + 5.0,
        toward_land,
        380.0,
        ground + 140.0,
    ))
}

/// Closest point to `from` on the closed ring's edges.
fn nearest_on_ring(from: LonLat, ring: &[LonLat]) -> Option<LonLat> {
    let last = *ring.last()?;
    let mut best: Option<(f64, LonLat)> = None;
    let mut prev = last;
    for &p in ring {
        let (ax, ay) = delta_m(from, prev);
        let (bx, by) = delta_m(from, p);
        let (dx, dy) = (bx - ax, by - ay);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 {
            (-(ax * dx + ay * dy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (qx, qy) = (ax + dx * t, ay + dy * t);
        let d2 = qx * qx + qy * qy;
        if best.is_none_or(|(bd, _)| d2 < bd) {
            let q = LonLat {
                lon: prev.lon + (p.lon - prev.lon) * t,
                lat: prev.lat + (p.lat - prev.lat) * t,
            };
            best = Some((d2, q));
        }
        prev = p;
    }
    best.map(|(_, q)| q)
}
