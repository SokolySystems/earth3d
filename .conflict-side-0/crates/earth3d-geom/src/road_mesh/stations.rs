//! Extra centreline vertices for pieces riding a deck: a deck surface curves between the
//! sparse vertices of a straight road piece, and the ribbon can only follow it at its vertices.

use earth3d_core::road::polyline_length_m;
use earth3d_core::{LonLat, RoadSegment};

/// Longest stretch between two vertices of a piece carried by a deck (metres).
pub(super) const DECK_STATION_M: f64 = 4.0;

/// Inserts evenly spaced vertices so no stretch of `road` exceeds [`DECK_STATION_M`]; heights
/// are interpolated. Pieces already carrying per-vertex widths or shared edges are left as
/// they are, since those arrays describe the vertices they were computed for.
pub(super) fn densify(road: &mut RoadSegment) {
    densify_to(road, DECK_STATION_M);
}

/// [`densify`] with stretches no longer than `step_m`.
pub(super) fn densify_to(road: &mut RoadSegment, step_m: f64) {
    let aligned = road.elev_m.len() == road.points.len();
    if road.points.len() < 2
        || !aligned
        || !road.half_width_m.is_empty()
        || !road.shared_edges.is_empty()
    {
        return;
    }
    let mut points = Vec::with_capacity(road.points.len());
    let mut elev = Vec::with_capacity(road.points.len());
    for (pair, heights) in road.points.windows(2).zip(road.elev_m.windows(2)) {
        let ([a, b], [ea, eb]) = (pair, heights) else {
            continue;
        };
        let pieces = (polyline_length_m(pair) / step_m).ceil().max(1.0) as usize;
        for k in 0..pieces {
            let t = (k as f64) / (pieces as f64);
            points.push(LonLat {
                lon: a.lon + (b.lon - a.lon) * t,
                lat: a.lat + (b.lat - a.lat) * t,
            });
            elev.push(ea + (eb - ea) * (t as f32));
        }
    }
    if let (Some(p), Some(e)) = (road.points.last(), road.elev_m.last()) {
        points.push(*p);
        elev.push(*e);
    }
    road.points = points;
    road.elev_m = elev;
}
