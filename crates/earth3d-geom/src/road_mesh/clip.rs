//! Vertex-run clipping of road centrelines to a `--clip-polygon` ring, and removal of
//! bridge-flagged pieces that a modelled 3D deck already carries or that would lie on water.

use earth3d_core::{BridgeSpec, LonLat, RoadSegment, WaterPolygon};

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

/// Lateral slack (metres) beyond a deck's half-width within which a flagged road piece is
/// considered to be carried by that deck.
pub const DECK_MATCH_SLACK_M: f64 = 6.0;

fn local_m(origin: LonLat, p: LonLat) -> (f64, f64) {
    (
        (p.lon - origin.lon) * 111_320.0 * origin.lat.to_radians().cos().max(0.05),
        (p.lat - origin.lat) * 110_574.0,
    )
}

fn dist_to_polyline_m(p: LonLat, line: &[LonLat]) -> f64 {
    line.windows(2)
        .filter_map(|w| match w {
            [a, b] => Some((*a, *b)),
            _ => None,
        })
        .map(|(a, b)| {
            let (bx, by) = local_m(a, b);
            let (px, py) = local_m(a, p);
            let len2 = bx * bx + by * by;
            let t = if len2 > 0.0 {
                ((px * bx + py * by) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (px - bx * t).hypot(py - by * t)
        })
        .fold(f64::INFINITY, f64::min)
}

/// Drops bridge-flagged road pieces lying (for at least half their vertices) within
/// `deck_width_m / 2 +` [`DECK_MATCH_SLACK_M`] of a modelled bridge centreline; flagged pieces
/// with no modelled deck stay as ground ribbons so the network has no gaps.
#[must_use]
pub fn drop_roads_carried_by_decks(
    roads: Vec<RoadSegment>,
    bridges: &[BridgeSpec],
) -> Vec<RoadSegment> {
    let decks: Vec<(&BridgeSpec, Option<earth3d_core::GeoBbox>, f64)> = bridges
        .iter()
        .map(|b| {
            let reach = f64::from(b.deck_width_m) * 0.5 + DECK_MATCH_SLACK_M;
            let bbox = earth3d_core::FootprintPolygon {
                exterior: b.centerline.clone(),
                interiors: Vec::new(),
            }
            .bbox();
            (b, bbox, reach)
        })
        .collect();
    roads
        .into_iter()
        .filter(|road| {
            if !road.is_bridge {
                return true;
            }
            let carried = road
                .points
                .iter()
                .filter(|p| {
                    decks.iter().any(|(b, bbox, reach)| {
                        let pad = reach / 110_574.0 * 2.0;
                        bbox.is_some_and(|bb| {
                            p.lon >= bb.min_lon - pad
                                && p.lon <= bb.max_lon + pad
                                && p.lat >= bb.min_lat - pad
                                && p.lat <= bb.max_lat + pad
                        }) && dist_to_polyline_m(**p, &b.centerline) <= *reach
                    })
                })
                .count();
            carried * 2 < road.points.len()
        })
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

/// Drops bridge-flagged pieces (left after [`drop_roads_carried_by_decks`]) whose vertices lie
/// mostly inside a water polygon: with no modelled deck they would be draped onto the water.
#[must_use]
pub fn drop_bridge_pieces_over_water(
    roads: Vec<RoadSegment>,
    waters: &[WaterPolygon],
) -> Vec<RoadSegment> {
    roads
        .into_iter()
        .filter(|road| {
            if !road.is_bridge {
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
