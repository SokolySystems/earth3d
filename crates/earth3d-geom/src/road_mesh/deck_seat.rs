//! Seats bridge-flagged road pieces on the modelled deck that carries them, so the roadway of a
//! bridge is the real carriageways of the network (their centrelines, lanes and direction) at
//! deck height, one level per OSM `layer`.

use std::collections::HashMap;

use earth3d_core::{BridgeSpec, GeoBbox, LonLat, RoadSegment};

use crate::bridge_mesh::deck_surface_elevation_m;

/// Lateral slack (metres) beyond a deck's half-width within which a flagged road piece is
/// considered to be carried by that deck.
pub const DECK_MATCH_SLACK_M: f64 = 6.0;

#[cfg(test)]
mod tests;

fn local_m(origin: LonLat, p: LonLat) -> (f64, f64) {
    (
        (p.lon - origin.lon) * 111_320.0 * origin.lat.to_radians().cos().max(0.05),
        (p.lat - origin.lat) * 110_574.0,
    )
}

/// A deck prepared for matching: its centreline in metres with cumulative lengths.
struct Deck<'a> {
    spec: &'a BridgeSpec,
    origin: LonLat,
    xy: Vec<(f64, f64)>,
    cum: Vec<f64>,
    bbox: Option<GeoBbox>,
    reach: f64,
}

impl<'a> Deck<'a> {
    fn new(spec: &'a BridgeSpec) -> Option<Self> {
        let origin = *spec.centerline.first()?;
        let xy: Vec<(f64, f64)> = spec
            .centerline
            .iter()
            .map(|p| local_m(origin, *p))
            .collect();
        let mut cum = vec![0.0];
        for w in xy.windows(2) {
            let [a, b] = w else { continue };
            cum.push(cum.last().copied().unwrap_or(0.0) + (b.0 - a.0).hypot(b.1 - a.1));
        }
        Some(Self {
            spec,
            origin,
            xy,
            cum,
            bbox: spec.bbox(),
            reach: f64::from(spec.deck_width_m) * 0.5 + DECK_MATCH_SLACK_M,
        })
    }

    /// `(distance from the centreline, normalized distance along it)` of `p`.
    fn locate(&self, p: LonLat) -> Option<(f64, f32)> {
        let total = self.cum.last().copied().filter(|t| *t > 0.0)?;
        let q = local_m(self.origin, p);
        let mut best: Option<(f64, f64)> = None;
        for (i, w) in self.xy.windows(2).enumerate() {
            let [a, b] = w else { continue };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 {
                (((q.0 - a.0) * dx + (q.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let d = (q.0 - a.0 - dx * t).hypot(q.1 - a.1 - dy * t);
            if best.is_none_or(|(bd, _)| d < bd) {
                let along = self.cum.get(i).copied().unwrap_or(0.0) + t * len2.sqrt();
                best = Some((d, along));
            }
        }
        best.map(|(d, along)| (d, (along / total) as f32))
    }

    fn near(&self, p: LonLat) -> bool {
        let pad = self.reach / 110_574.0 * 2.0;
        self.bbox.is_some_and(|bb| {
            p.lon >= bb.min_lon - pad
                && p.lon <= bb.max_lon + pad
                && p.lat >= bb.min_lat - pad
                && p.lat <= bb.max_lat + pad
        })
    }

    /// Whether at least half of `road`'s vertices lie over the deck.
    fn carries(&self, road: &RoadSegment) -> bool {
        let over = road
            .points
            .iter()
            .filter(|p| self.near(**p) && self.locate(**p).is_some_and(|(d, _)| d <= self.reach))
            .count();
        over * 2 >= road.points.len()
    }

    /// Deck surface heights under `road`, on the level its `layer` rides.
    fn seat(&self, road: &RoadSegment) -> Option<Vec<f32>> {
        let drop = self.spec.deck_drop_for_level(i32::from(road.level));
        road.points
            .iter()
            .map(|p| {
                let (_, frac) = self.locate(*p)?;
                Some(deck_surface_elevation_m(self.spec, frac)? - drop)
            })
            .collect()
    }
}

/// Seats every bridge-flagged piece lying (for at least half its vertices) within
/// `deck_width_m / 2 +` [`DECK_MATCH_SLACK_M`] of a modelled bridge on that bridge's deck:
/// `elev_m` becomes the deck surface of the piece's level and `on_structure` is set. The bridge
/// naming the piece's source way among its carried ways is preferred over a merely nearby one.
/// Flagged pieces with no modelled deck stay ground ribbons so the network has no gaps.
///
/// Returns the roads and the number seated.
#[must_use]
pub fn seat_roads_on_decks(
    mut roads: Vec<RoadSegment>,
    bridges: &[BridgeSpec],
) -> (Vec<RoadSegment>, usize) {
    let decks: Vec<Deck<'_>> = bridges.iter().filter_map(Deck::new).collect();
    let mut by_way: HashMap<i64, usize> = HashMap::new();
    for (i, deck) in decks.iter().enumerate() {
        for id in &deck.spec.carried_way_ids {
            by_way.entry(*id).or_insert(i);
        }
    }
    let mut seated = 0_usize;
    for road in roads.iter_mut().filter(|r| r.is_bridge) {
        let named = road
            .osm_way_id
            .and_then(|id| by_way.get(&id))
            .and_then(|i| decks.get(*i))
            .filter(|d| d.carries(road));
        let Some(deck) = named.or_else(|| decks.iter().find(|d| d.carries(road))) else {
            continue;
        };
        if let Some(heights) = deck.seat(road) {
            road.elev_m = heights;
            road.on_structure = true;
            seated = seated.wrapping_add(1);
        }
    }
    (roads, seated)
}
