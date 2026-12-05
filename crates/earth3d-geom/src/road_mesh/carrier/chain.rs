//! End-to-end runs of bridge pieces of one class on one level: the unit a deck surface is
//! solved along.

use std::collections::HashMap;

use earth3d_core::{LonLat, RoadClass, RoadSegment};

use super::local_m;

/// Spacing of the terrain stations handed to single-axis consumers of the deck.
const STATION_SPACING_M: f64 = 8.0;
const MIN_STATIONS: usize = 8;
const MAX_STATIONS: usize = 240;

pub(super) fn node_key(p: LonLat) -> (i64, i64) {
    ((p.lon * 1e6).round() as i64, (p.lat * 1e6).round() as i64)
}

/// Where a road piece lies in its chain: vertex `j` of the piece is chain vertex
/// `first + j` or, for a piece running against the chain, `first - j`.
struct Span {
    road: usize,
    first: usize,
    against: bool,
}

pub(super) struct Chain {
    pub first_id: String,
    pub class: RoadClass,
    pub level: i8,
    pub width_m: f32,
    pub points: Vec<LonLat>,
    /// `points` in local metres.
    pub xy: Vec<(f64, f64)>,
    pub ground_m: Vec<f32>,
    pub ways: Vec<i64>,
    spans: Vec<Span>,
}

impl Chain {
    fn start(index: usize, road: &RoadSegment) -> Self {
        Self {
            first_id: road.id.clone(),
            class: road.class,
            level: road.level,
            width_m: road.width_m,
            points: road.points.clone(),
            xy: Vec::new(),
            ground_m: road.elev_m.clone(),
            ways: road.osm_way_id.into_iter().collect(),
            spans: vec![Span {
                road: index,
                first: 0,
                against: false,
            }],
        }
    }

    /// Appends `road` after the chain's last vertex, reversed when it arrives tail first.
    fn extend_back(&mut self, index: usize, road: &RoadSegment, against: bool) {
        let n = road.points.len();
        let joint = self.points.len().saturating_sub(1);
        let order: Vec<usize> = if against {
            (0..n.saturating_sub(1)).rev().collect()
        } else {
            (1..n).collect()
        };
        for i in order {
            if let (Some(p), Some(e)) = (road.points.get(i), road.elev_m.get(i)) {
                self.points.push(*p);
                self.ground_m.push(*e);
            }
        }
        self.spans.push(Span {
            road: index,
            first: if against {
                joint + n.saturating_sub(1)
            } else {
                joint
            },
            against,
        });
        self.width_m = self.width_m.max(road.width_m);
        self.ways.extend(road.osm_way_id);
    }

    fn reverse(&mut self) {
        self.points.reverse();
        self.ground_m.reverse();
        let last = self.points.len().saturating_sub(1);
        for span in &mut self.spans {
            span.first = last.saturating_sub(span.first);
            span.against = !span.against;
        }
    }

    pub(super) fn length_m(&self) -> f64 {
        self.cumulative().last().copied().unwrap_or(0.0)
    }

    /// Distance in metres from the first vertex to each vertex.
    pub(super) fn cumulative(&self) -> Vec<f64> {
        let mut cum = vec![0.0_f64];
        for pair in self.xy.windows(2) {
            let [a, b] = pair else { continue };
            let last = cum.last().copied().unwrap_or(0.0);
            cum.push(last + (b.0 - a.0).hypot(b.1 - a.1));
        }
        cum
    }

    /// Distance in metres from `p` to the chain's centreline.
    pub(super) fn distance_to(&self, p: (f64, f64)) -> f64 {
        self.xy
            .windows(2)
            .filter_map(|w| {
                let [a, b] = w else { return None };
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len2 = dx * dx + dy * dy;
                let t = if len2 > 0.0 {
                    (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                Some((p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t))
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// Unit direction of travel at vertex `i`.
    pub(super) fn tangent(&self, i: usize) -> (f64, f64) {
        let prev = self.xy.get(i.saturating_sub(1));
        let next = self.xy.get(i + 1).or_else(|| self.xy.get(i));
        let (Some(a), Some(b)) = (prev, next) else {
            return (1.0, 0.0);
        };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        if len > 0.0 {
            (dx / len, dy / len)
        } else {
            (1.0, 0.0)
        }
    }

    /// Terrain heights at evenly spaced stations along the chain, end points included.
    pub(super) fn ground_profile(&self) -> Vec<f32> {
        let cum = self.cumulative();
        let total = cum.last().copied().unwrap_or(0.0);
        let stations =
            ((total / STATION_SPACING_M).ceil() as usize).clamp(MIN_STATIONS, MAX_STATIONS);
        let mut seg = 0_usize;
        (0..=stations)
            .map(|k| {
                let s = total * (k as f64) / (stations as f64);
                while cum.get(seg + 1).is_some_and(|c| *c < s) && seg + 2 < cum.len() {
                    seg = seg.wrapping_add(1);
                }
                let (a, b) = (
                    cum.get(seg).copied().unwrap_or(0.0),
                    cum.get(seg + 1).copied().unwrap_or(total),
                );
                let t = if b > a {
                    ((s - a) / (b - a)) as f32
                } else {
                    0.0
                };
                let (ea, eb) = (
                    self.ground_m.get(seg).copied().unwrap_or(0.0),
                    self.ground_m.get(seg + 1).copied().unwrap_or(0.0),
                );
                ea + (eb - ea) * t.clamp(0.0, 1.0)
            })
            .collect()
    }

    /// Seats the chain's pieces on `surface` (one deck height per chain vertex).
    pub(super) fn seat(&self, roads: &mut [RoadSegment], surface: &[f32]) {
        for span in &self.spans {
            let Some(road) = roads.get_mut(span.road) else {
                continue;
            };
            let heights: Option<Vec<f32>> = (0..road.points.len())
                .map(|j| {
                    let at = if span.against {
                        span.first.checked_sub(j)?
                    } else {
                        span.first + j
                    };
                    surface.get(at).copied()
                })
                .collect();
            if let Some(heights) = heights {
                road.elev_m = heights;
                road.on_structure = true;
            }
        }
    }
}

/// Pieces of the same class and level indexed by their end nodes.
type EndIndex = HashMap<(u8, i8, (i64, i64)), Vec<usize>>;

fn end_index(roads: &[RoadSegment], wanted: fn(&RoadSegment) -> bool) -> EndIndex {
    let mut index = EndIndex::new();
    for (i, road) in roads.iter().enumerate().filter(|(_, r)| wanted(r)) {
        for end in [road.points.first(), road.points.last()]
            .into_iter()
            .flatten()
        {
            index
                .entry((road.class.class_id(), road.level, node_key(*end)))
                .or_default()
                .push(i);
        }
    }
    index
}

/// Grows `chain` past its last vertex through pieces not yet `used`.
fn grow(chain: &mut Chain, roads: &[RoadSegment], index: &EndIndex, used: &mut [bool]) {
    while let Some(tail) = chain.points.last().copied() {
        let key = (chain.class.class_id(), chain.level, node_key(tail));
        let next = index.get(&key).and_then(|c| {
            c.iter()
                .copied()
                .find(|i| used.get(*i).is_some_and(|u| !*u))
        });
        let Some((i, road)) = next.and_then(|i| Some((i, roads.get(i)?))) else {
            return;
        };
        if let Some(slot) = used.get_mut(i) {
            *slot = true;
        }
        let head_first = road
            .points
            .first()
            .is_some_and(|p| node_key(*p) == node_key(tail));
        chain.extend_back(i, road, !head_first);
    }
}

/// One chain per end-to-end run of `wanted` pieces of one class and level.
pub(super) fn build_chains(
    roads: &[RoadSegment],
    origin: LonLat,
    wanted: fn(&RoadSegment) -> bool,
) -> Vec<Chain> {
    let index = end_index(roads, wanted);
    let mut used = vec![false; roads.len()];
    let mut chains = Vec::new();
    for (i, road) in roads.iter().enumerate() {
        if !wanted(road) || used.get(i).copied().unwrap_or(true) {
            continue;
        }
        if let Some(slot) = used.get_mut(i) {
            *slot = true;
        }
        let mut chain = Chain::start(i, road);
        grow(&mut chain, roads, &index, &mut used);
        chain.reverse();
        grow(&mut chain, roads, &index, &mut used);
        chain.xy = chain.points.iter().map(|p| local_m(origin, *p)).collect();
        chains.push(chain);
    }
    chains
}
