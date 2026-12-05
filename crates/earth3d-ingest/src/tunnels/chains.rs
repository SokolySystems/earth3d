//! Joins tunnel ways into chains and places one portal per chain end, merging parallel bores.

use std::collections::HashMap;

use earth3d_core::{GeoBbox, LonLat, TunnelPortalSpec, TunnelStyle};

use crate::local_frame::LocalFrame;

/// Chains shorter than this are culverts or building passages, not portals.
const MIN_CHAIN_M: f64 = 45.0;
/// Chains at least this long on a motorway read as river or mountain crossings.
const LONG_TUNNEL_M: f64 = 400.0;
/// Portals of parallel bores sit within this distance of each other.
const BORE_MERGE_DIST_M: f64 = 45.0;
const BORE_MERGE_HEADING_DEG: f64 = 35.0;
/// Distance inside the tunnel at which the entering azimuth is measured, smoothing node jitter.
const HEADING_PROBE_M: f64 = 20.0;
const DEFAULT_GROUND_M: f32 = 3.0;

/// Road class of a tunnel way, deciding default bore width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carriage {
    /// Motorway, trunk, and links.
    Motorway,
    /// Primary and secondary arterials.
    Arterial,
    /// Tertiary, residential, and unclassified streets.
    Local,
}

/// A source-neutral tunnel-flagged road piece.
#[derive(Clone, Debug, PartialEq)]
pub struct TunnelWay {
    /// Ordered WGS84 vertices.
    pub points: Vec<LonLat>,
    /// Road class.
    pub carriage: Carriage,
    /// Tagged lane count.
    pub lanes: Option<f32>,
    /// Mapped carriageway width in metres.
    pub width_m: Option<f32>,
}

impl TunnelWay {
    fn carriage_width_m(&self) -> f32 {
        let default = match self.carriage {
            Carriage::Motorway => 10.5,
            Carriage::Arterial => 8.5,
            Carriage::Local => 6.5,
        };
        self.width_m
            .or(self.lanes.map(|l| l * 3.4 + 1.0))
            .unwrap_or(default)
            .clamp(5.0, 20.0)
    }
}

struct End {
    xy: (f64, f64),
    heading_deg: f64,
    width_m: f32,
    chain_m: f64,
    motorway: bool,
}

type Key = (i64, i64);

fn key(p: LonLat) -> Key {
    ((p.lon * 1e6).round() as i64, (p.lat * 1e6).round() as i64)
}

/// Portals at every free chain end inside `bbox`.
pub(super) fn portals(ways: &[TunnelWay], bbox: GeoBbox) -> Vec<TunnelPortalSpec> {
    let frame = LocalFrame::new(bbox.center());
    let ends = chain_ends(ways, bbox, &frame);
    merge_bores(&ends)
        .into_iter()
        .map(|group| spec_for(&group, &frame))
        .collect()
}

fn chain_ends(ways: &[TunnelWay], bbox: GeoBbox, frame: &LocalFrame) -> Vec<End> {
    let mut seen: HashMap<Key, usize> = HashMap::new();
    for p in ways.iter().flat_map(|w| w.points.iter()) {
        let slot = seen.entry(key(*p)).or_insert(0);
        *slot = slot.wrapping_add(1);
    }
    let chain_len = chain_lengths(ways, frame);
    let mut ends = Vec::new();
    for (way, &chain_m) in ways.iter().zip(&chain_len) {
        if chain_m < MIN_CHAIN_M {
            continue;
        }
        let mut forward: Vec<LonLat> = way.points.clone();
        for reversed in [false, true] {
            if reversed {
                forward.reverse();
            }
            let Some(&tip) = forward.first() else {
                continue;
            };
            if seen.get(&key(tip)) != Some(&1) || !bbox.contains_point(tip.lon, tip.lat) {
                continue;
            }
            let xy: Vec<(f64, f64)> = forward.iter().map(|&p| frame.to_xy(p)).collect();
            ends.push(End {
                xy: frame.to_xy(tip),
                heading_deg: heading_into(&xy),
                width_m: way.carriage_width_m(),
                chain_m,
                motorway: way.carriage == Carriage::Motorway,
            });
        }
    }
    ends
}

/// Total length of the connected chain each way belongs to.
fn chain_lengths(ways: &[TunnelWay], frame: &LocalFrame) -> Vec<f64> {
    let mut parent: Vec<usize> = (0..ways.len()).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while let Some(&p) = parent.get(i) {
            if p == i {
                break;
            }
            i = p;
        }
        i
    }
    let mut owner: HashMap<Key, usize> = HashMap::new();
    for (i, w) in ways.iter().enumerate() {
        for p in &w.points {
            let Some(&j) = owner.get(&key(*p)) else {
                owner.insert(key(*p), i);
                continue;
            };
            let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
            if let Some(slot) = parent.get_mut(ri) {
                *slot = rj;
            }
        }
    }
    let mut total: HashMap<usize, f64> = HashMap::new();
    for (i, w) in ways.iter().enumerate() {
        let root = find(&mut parent, i);
        let xy: Vec<(f64, f64)> = w.points.iter().map(|&p| frame.to_xy(p)).collect();
        *total.entry(root).or_insert(0.0) += polyline_len(&xy);
    }
    (0..ways.len())
        .map(|i| total.get(&find(&mut parent, i)).copied().unwrap_or(0.0))
        .collect()
}

fn polyline_len(xy: &[(f64, f64)]) -> f64 {
    xy.windows(2)
        .filter_map(|w| Some((w.get(1)?.0 - w.first()?.0).hypot(w.get(1)?.1 - w.first()?.1)))
        .sum()
}

/// Azimuth (degrees clockwise from north) from the first vertex toward a point `HEADING_PROBE_M` in.
fn heading_into(xy: &[(f64, f64)]) -> f64 {
    let Some(&tip) = xy.first() else { return 0.0 };
    let target = xy
        .iter()
        .skip(1)
        .find(|p| (p.0 - tip.0).hypot(p.1 - tip.1) >= HEADING_PROBE_M)
        .or_else(|| xy.last());
    let Some(&t) = target else { return 0.0 };
    (t.0 - tip.0)
        .atan2(t.1 - tip.1)
        .to_degrees()
        .rem_euclid(360.0)
}

fn heading_delta_deg(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

fn merge_bores(ends: &[End]) -> Vec<Vec<&End>> {
    let mut group_of: Vec<usize> = (0..ends.len()).collect();
    for i in 0..ends.len() {
        for j in (i + 1)..ends.len() {
            let (Some(a), Some(b)) = (ends.get(i), ends.get(j)) else {
                continue;
            };
            let near = (a.xy.0 - b.xy.0).hypot(a.xy.1 - b.xy.1) <= BORE_MERGE_DIST_M;
            if near && heading_delta_deg(a.heading_deg, b.heading_deg) <= BORE_MERGE_HEADING_DEG {
                let target = group_of.get(i).copied().unwrap_or(i);
                let old = group_of.get(j).copied().unwrap_or(j);
                for g in &mut group_of {
                    if *g == old {
                        *g = target;
                    }
                }
            }
        }
    }
    let mut groups: HashMap<usize, Vec<&End>> = HashMap::new();
    for (end, g) in ends.iter().zip(group_of) {
        groups.entry(g).or_default().push(end);
    }
    let mut out: Vec<Vec<&End>> = groups.into_values().collect();
    out.sort_by(|a, b| {
        let ka = a.first().map(|e| (e.xy.0.to_bits(), e.xy.1.to_bits()));
        let kb = b.first().map(|e| (e.xy.0.to_bits(), e.xy.1.to_bits()));
        ka.cmp(&kb)
    });
    out
}

fn spec_for(group: &[&End], frame: &LocalFrame) -> TunnelPortalSpec {
    let n = group.len().max(1) as f64;
    let cx = group.iter().map(|e| e.xy.0).sum::<f64>() / n;
    let cy = group.iter().map(|e| e.xy.1).sum::<f64>() / n;
    let (sx, sy) = group.iter().fold((0.0, 0.0), |acc, e| {
        let r = e.heading_deg.to_radians();
        (acc.0 + r.sin(), acc.1 + r.cos())
    });
    let heading = sx.atan2(sy).to_degrees().rem_euclid(360.0);
    let (hs, hc) = heading.to_radians().sin_cos();
    let lateral: Vec<f64> = group
        .iter()
        .map(|e| (e.xy.0 - cx) * hc - (e.xy.1 - cy) * hs)
        .collect();
    let spread = lateral.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        - lateral.iter().copied().fold(f64::INFINITY, f64::min);
    let widest = group.iter().map(|e| e.width_m).fold(0.0, f32::max);
    let long = group
        .iter()
        .any(|e| e.motorway && e.chain_m >= LONG_TUNNEL_M);
    let coord = frame.to_lonlat(cx, cy);
    TunnelPortalSpec {
        id: format!("tunnel-portal-{:.5}-{:.5}", coord.lat, coord.lon),
        name: String::new(),
        style: if long {
            TunnelStyle::RiverTunnelPortal
        } else {
            TunnelStyle::UrbanUnderpass
        },
        portal_coord: coord,
        heading_deg: heading as f32,
        width_m: ((spread.max(0.0) as f32) + widest).clamp(7.0, 44.0),
        height_m: if long { 9.0 } else { 7.0 },
        bore_count: if group.len() >= 2 { 2 } else { 1 },
        approach_len_m: if long {
            super::approach::MAX_APPROACH_M
        } else {
            45.0
        },
        ground_elev_m: DEFAULT_GROUND_M,
        ground_rise_m: 0.0,
        vent_tower_coord: None,
        vent_tower_height_m: 0.0,
    }
}
