//! Vertex-run clipping of road centrelines to a `--clip-polygon` ring, and removal of
//! bridge-flagged pieces that no modelled deck carries and that would lie on water.

use earth3d_core::{LonLat, RoadSegment, WaterPolygon};

fn point_in_ring(p: LonLat, ring: &[(f64, f64)]) -> bool {
    let mut inside = false;
    let Some(&(mut px, mut py)) = ring.last() else {
        return true;
    };
    for &(cx, cy) in ring {
        if ((cy > p.lat) != (py > p.lat))
            && p.lon < (px - cx) * (p.lat - cy) / (py - cy + 1e-18) + cx
        {
            inside = !inside;
        }
        px = cx;
        py = cy;
    }
    inside
}

/// Keeps only the runs of consecutive centreline vertices inside `ring`, splitting a segment
/// where it leaves and re-enters.
#[must_use]
pub fn clip_roads_to_ring(roads: Vec<RoadSegment>, ring: &[(f64, f64)]) -> Vec<RoadSegment> {
    roads
        .into_iter()
        .flat_map(|road| road.split_runs(|p| point_in_ring(p, ring)))
        .collect()
}

fn ring_contains(ring: &[LonLat], p: LonLat) -> bool {
    let pts: Vec<(f64, f64)> = ring.iter().map(|q| (q.lon, q.lat)).collect();
    !pts.is_empty() && point_in_ring(p, &pts)
}

fn in_water(p: LonLat, water: &WaterPolygon) -> bool {
    water
        .polygon
        .bbox()
        .is_some_and(|b| b.contains_point(p.lon, p.lat))
        && ring_contains(&water.polygon.exterior, p)
        && !water.polygon.interiors.iter().any(|h| ring_contains(h, p))
}

/// Drops bridge-flagged pieces not seated on a deck whose vertices lie mostly inside a water
/// polygon: with no modelled deck they would be draped onto the water.
#[must_use]
pub fn drop_bridge_pieces_over_water(
    roads: Vec<RoadSegment>,
    waters: &[WaterPolygon],
) -> Vec<RoadSegment> {
    roads
        .into_iter()
        .filter(|road| {
            if !road.is_bridge || road.on_structure {
                return true;
            }
            let wet = road
                .points
                .iter()
                .filter(|p| waters.iter().any(|w| in_water(**p, w)))
                .count();
            wet * 2 <= road.points.len()
        })
        .collect()
}
