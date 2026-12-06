//! A cable-supported span whose pylon is unmapped still shows where it stands: the mapped piers
//! split the deck into one long cable span and short back spans, and the pylon rises at their
//! junction.

use super::{Support, SupportKind};
use crate::bridges::axis::Axis;

/// The long span must exceed every other span by this factor.
const DOMINANCE: f64 = 1.5;
/// Spans up to this share of the long span are back spans, not further cable spans.
const SHORT_SPAN_RATIO: f64 = 0.45;
const MIN_LONG_SPAN_M: f64 = 120.0;
const MIN_PIERS: usize = 2;

/// Synthetic pylon at the interior end of the single dominant span, or `None` when the piers do
/// not make an asymmetric layout (a long span between two piers is symmetric and stays with the
/// terrain heuristic).
pub(super) fn infer_pylon(supports: &[Support], axis: &Axis) -> Option<Support> {
    let mut piers: Vec<f64> = supports
        .iter()
        .filter(|s| s.kind == SupportKind::Other)
        .map(|s| axis.to_uv(s.xy).0)
        .filter(|u| *u > axis.u0 && *u < axis.u1)
        .collect();
    if piers.len() < MIN_PIERS {
        return None;
    }
    piers.sort_by(f64::total_cmp);
    let mut stations = vec![axis.u0];
    stations.extend(piers);
    stations.push(axis.u1);
    let spans: Vec<f64> = stations
        .windows(2)
        .filter_map(|w| Some(w.get(1)? - w.first()?))
        .collect();
    let (long_idx, &long) = spans.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    let dominant = spans
        .iter()
        .enumerate()
        .all(|(i, s)| i == long_idx || long >= DOMINANCE * *s);
    if long < MIN_LONG_SPAN_M || !dominant {
        return None;
    }
    let short_at = |i: Option<usize>| {
        i.and_then(|i| spans.get(i))
            .is_some_and(|s| *s <= SHORT_SPAN_RATIO * long)
    };
    let left_short = short_at(long_idx.checked_sub(1));
    let right_short = short_at(long_idx.checked_add(1));
    let interior_end = match (left_short, right_short) {
        (true, false) => long_idx,
        (false, true) => long_idx.wrapping_add(1),
        _ => return None,
    };
    let u = *stations.get(interior_end)?;
    Some(Support {
        kind: SupportKind::Pylon,
        xy: axis.to_xy(u, axis.v_mid),
        height_m: None,
        material: None,
    })
}

/// Supports closer than this along the axis are one station (twin legs of a pier or pylon).
const SAME_STATION_M: f64 = 5.0;

/// Longest span adjacent to the pylon at `tower_u`: the stay-supported main span. Stations are the
/// deck ends and every mapped pier, abutment or pylon.
pub(super) fn main_span_m(supports: &[Support], axis: &Axis, tower_u: f64) -> Option<f64> {
    let mut stations: Vec<f64> = supports
        .iter()
        .map(|s| axis.to_uv(s.xy).0)
        .filter(|u| *u > axis.u0 && *u < axis.u1)
        .chain([axis.u0, axis.u1, tower_u])
        .collect();
    stations.sort_by(f64::total_cmp);
    stations.dedup_by(|b, a| *b - *a < SAME_STATION_M);
    let at = stations
        .iter()
        .position(|u| (u - tower_u).abs() < SAME_STATION_M)?;
    let before = at
        .checked_sub(1)
        .and_then(|i| stations.get(i))
        .and_then(|u| Some(stations.get(at)? - u));
    let after = stations
        .get(at.wrapping_add(1))
        .and_then(|u| Some(u - stations.get(at)?));
    before.into_iter().chain(after).reduce(f64::max)
}
