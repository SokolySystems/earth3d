//! Vertex-run clipping of road centrelines to a `--clip-polygon` ring.

use earth3d_core::{LonLat, RoadSegment};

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
