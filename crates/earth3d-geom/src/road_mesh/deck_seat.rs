//! Seats bridge-flagged road pieces on the modelled deck that carries them, so the roadway of a
//! bridge is the real carriageways of the network (their centrelines, lanes and direction) at
//! deck height, one level per OSM `layer`.

use std::collections::{HashMap, HashSet};

use earth3d_core::{BridgeSpec, GeoBbox, LonLat, RoadSegment};

use super::stations::densify;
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
pub(super) struct Deck<'a> {
    pub spec: &'a BridgeSpec,
    origin: LonLat,
    xy: Vec<(f64, f64)>,
    cum: Vec<f64>,
    bbox: Option<GeoBbox>,
    reach: f64,
}

impl<'a> Deck<'a> {
    pub(super) fn new(spec: &'a BridgeSpec) -> Option<Self> {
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
    pub(super) fn locate(&self, p: LonLat) -> Option<(f64, f32)> {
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

    pub(super) fn near(&self, p: LonLat) -> bool {
        let pad = self.reach / 110_574.0 * 2.0;
        self.bbox.is_some_and(|bb| {
            p.lon >= bb.min_lon - pad
                && p.lon <= bb.max_lon + pad
                && p.lat >= bb.min_lat - pad
                && p.lat <= bb.max_lat + pad
        })
    }

    /// Mean distance from the deck centreline of `road`'s vertices lying over the deck, when
    /// at least half of them do.
    fn offset_of(&self, road: &RoadSegment) -> Option<f64> {
        let over: Vec<f64> = road
            .points
            .iter()
            .filter(|p| self.near(**p))
            .filter_map(|p| self.locate(*p).map(|(d, _)| d))
            .filter(|d| *d <= self.reach)
            .collect();
        (over.len() * 2 >= road.points.len() && !over.is_empty())
            .then(|| over.iter().sum::<f64>() / over.len() as f64)
    }

    /// Deck surface at normalized distance `frac` along the axis, on the level ways of OSM
    /// `layer` `level` ride.
    pub(super) fn surface_m(&self, level: i8, frac: f32) -> Option<f32> {
        let drop = self.spec.deck_drop_for_level(i32::from(level));
        Some(deck_surface_elevation_m(self.spec, frac)? - drop)
    }

    /// Unit direction of the axis (east, north) at normalized distance `frac` along it.
    pub(super) fn direction(&self, frac: f32) -> (f64, f64) {
        let total = self.cum.last().copied().unwrap_or(0.0);
        let s = f64::from(frac) * total;
        let i = self
            .cum
            .iter()
            .rposition(|c| *c <= s)
            .unwrap_or(0)
            .min(self.xy.len().saturating_sub(2));
        match (self.xy.get(i), self.xy.get(i + 1)) {
            (Some(a), Some(b)) if a != b => {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len = dx.hypot(dy);
                (dx / len, dy / len)
            }
            _ => (1.0, 0.0),
        }
    }

    /// Plan outline of the deck: its axis offset by half the deck width to either side.
    pub(super) fn outline(&self) -> Vec<LonLat> {
        let half = f64::from(self.spec.deck_width_m) * 0.5;
        let m_per_lon = 111_320.0 * self.origin.lat.to_radians().cos().max(0.05);
        let side = |sign: f64| {
            self.xy.iter().enumerate().map(move |(i, p)| {
                let frac = match self.cum.last() {
                    Some(total) if *total > 0.0 => {
                        (self.cum.get(i).copied().unwrap_or(0.0) / total) as f32
                    }
                    _ => 0.0,
                };
                let (dx, dy) = self.direction(frac);
                LonLat {
                    lon: self.origin.lon + (p.0 + sign * half * dy) / m_per_lon,
                    lat: self.origin.lat + (p.1 - sign * half * dx) / 110_574.0,
                }
            })
        };
        let mut ring: Vec<LonLat> = side(1.0).collect();
        let back: Vec<LonLat> = side(-1.0).collect();
        ring.extend(back.into_iter().rev());
        ring
    }

    /// Deck surface heights under `road`, on the level its `layer` rides.
    fn seat(&self, road: &RoadSegment) -> Option<Vec<f32>> {
        road.points
            .iter()
            .map(|p| {
                let (_, frac) = self.locate(*p)?;
                self.surface_m(road.level, frac)
            })
            .collect()
    }
}

/// Ids of the `structures` naming, among the ways they carry, a piece of `roads` that rides a
/// deck: `roads` are seated without those structures, so their ways are decked without them.
#[must_use]
pub fn structures_decked_without(
    roads: &[RoadSegment],
    structures: &[BridgeSpec],
) -> HashSet<String> {
    let riding: HashSet<i64> = roads
        .iter()
        .filter(|r| r.is_bridge && r.on_structure)
        .filter_map(|r| r.osm_way_id)
        .collect();
    structures
        .iter()
        .filter(|s| s.carried_way_ids.iter().any(|id| riding.contains(id)))
        .map(|s| s.id.clone())
        .collect()
}

/// Seats every bridge-flagged piece lying (for at least half its vertices) within
/// `deck_width_m / 2 +` [`DECK_MATCH_SLACK_M`] of a modelled bridge on that bridge's deck:
/// `elev_m` becomes the deck surface of the piece's level and `on_structure` is set. The bridge
/// naming the piece's source way among its carried ways is preferred, then the nearest axis.
/// Pieces no bridge carries are left for [`super::carrier_decks`]. A seated piece gets extra
/// vertices so its ribbon follows the deck profile.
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
    for road in roads.iter_mut().filter(|r| r.is_bridge && !r.on_structure) {
        let named = road
            .osm_way_id
            .and_then(|id| by_way.get(&id))
            .and_then(|i| decks.get(*i))
            .filter(|d| d.offset_of(road).is_some());
        // Small neighbouring structures overlap within the slack; the nearest axis is the one
        // the piece runs along.
        let nearest = || {
            decks
                .iter()
                .filter_map(|d| Some((d.offset_of(road)?, d)))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, d)| d)
        };
        let Some(deck) = named.or_else(nearest) else {
            continue;
        };
        // The deck surface curves between the sparse vertices of a straight piece.
        densify(road);
        if let Some(heights) = deck.seat(road) {
            road.elev_m = heights;
            road.on_structure = true;
            seated = seated.wrapping_add(1);
        }
    }
    (roads, seated)
}
