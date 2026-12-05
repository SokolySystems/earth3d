//! Stacked decks: a bridge whose carried ways run along the main span on several OSM `layer`
//! values, one above the other, has a lower roadway per extra layer hung inside the same towers
//! and trusses.
//!
//! `layer` is only an ordering, and approach ramps, stubs and outlines carry their own values, so
//! a level counts only where its ways follow the axis across most of the central span.

use std::collections::{BTreeMap, BTreeSet};

use earth3d_core::LowerDeck;

use crate::bridges::axis::Axis;
use crate::bridges::typology::{class_width_m, parse_metres};
use crate::local_frame::LocalFrame;
use crate::osm_infra::OsmWay;

/// Ramps fan out at the ends; only this central share of the axis decides the levels.
const CENTRAL_MARGIN: f64 = 0.2;
const SAMPLE_STEP_M: f64 = 10.0;
/// Ways wandering laterally more than this are ramps, not a level's carriageway.
const MAX_LATERAL_STD_M: f64 = 8.0;
/// A level must cover this share of the central span, and this share of the best-covered level.
const MIN_COVERAGE: f64 = 0.25;
const MIN_RELATIVE_COVERAGE: f64 = 0.6;
/// The lower level must lie under the upper one for at least this share of the narrower width.
const MIN_OVERLAP: f64 = 0.5;
/// Nominal storey between OSM layers when no `ele` tags give the levels' heights.
const STOREY_PER_LAYER_M: f32 = 7.0;
const MIN_DROP_M: f32 = 6.0;
const MAX_DROP_M: f32 = 14.0;
const MIN_WIDTH_M: f32 = 5.0;

#[derive(Default)]
struct Level {
    bins: BTreeSet<i64>,
    lo: f64,
    hi: f64,
    ele: Vec<f32>,
}

/// Top `layer` and the lower decks of a stacked bridge, nearest to the top first; no lower decks
/// when the carried ways occupy a single level.
pub(super) fn deck_stack(
    deck_ways: &[&OsmWay],
    axis: &Axis,
    frame: &LocalFrame,
    deck_width_m: f32,
) -> (i32, Vec<LowerDeck>) {
    let levels = levels(deck_ways, axis, frame);
    let central_bins = ((1.0 - 2.0 * CENTRAL_MARGIN) * axis.length() / SAMPLE_STEP_M).max(1.0);
    let coverage = |l: &Level| (l.bins.len() as f64) / central_bins;
    let best = levels.values().map(coverage).fold(0.0, f64::max);
    let qualified: Vec<(i32, &Level)> = levels
        .iter()
        .filter(|(_, l)| {
            let c = coverage(l);
            c >= MIN_COVERAGE && c >= MIN_RELATIVE_COVERAGE * best
        })
        .map(|(k, l)| (*k, l))
        .collect();
    let mut from_top = qualified.iter().rev();
    let Some((top_layer, top)) = from_top.next() else {
        // No level stands out: every carried way rides the one deck, whatever its layer.
        return (levels.keys().next_back().copied().unwrap_or(0), Vec::new());
    };
    let mean = |v: &[f32]| (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32);
    let mut lower = Vec::new();
    for (layer, low) in from_top {
        let overlap = top.hi.min(low.hi) - top.lo.max(low.lo);
        let narrower = (top.hi - top.lo).min(low.hi - low.lo).max(1.0);
        if overlap < MIN_OVERLAP * narrower {
            continue;
        }
        let storeys = (top_layer - layer) as f32;
        let drop = match (mean(&top.ele), mean(&low.ele)) {
            (Some(a), Some(b)) if a > b => a - b,
            _ => storeys * STOREY_PER_LAYER_M,
        };
        lower.push(LowerDeck {
            layer: *layer,
            width_m: ((low.hi - low.lo) as f32).clamp(MIN_WIDTH_M, deck_width_m.max(MIN_WIDTH_M)),
            drop_m: drop.clamp(MIN_DROP_M * storeys, MAX_DROP_M * storeys),
        });
    }
    (*top_layer, lower)
}

/// Central-span coverage and lateral extent of each `layer` value among straight carried ways.
fn levels(deck_ways: &[&OsmWay], axis: &Axis, frame: &LocalFrame) -> BTreeMap<i32, Level> {
    let mut out: BTreeMap<i32, Level> = BTreeMap::new();
    for way in deck_ways {
        if !carries_traffic(way) {
            continue;
        }
        let samples = central_samples(way, axis, frame);
        if samples.len() < 3 {
            continue;
        }
        let n = samples.len() as f64;
        let mean = samples.iter().map(|s| s.1).sum::<f64>() / n;
        let var = samples.iter().map(|s| (s.1 - mean).powi(2)).sum::<f64>() / n;
        if var.sqrt() > MAX_LATERAL_STD_M {
            continue;
        }
        let layer = way
            .tag("layer")
            .and_then(|l| l.trim().parse::<i32>().ok())
            .unwrap_or(0);
        let half = f64::from(class_width_m(way)) * 0.5;
        let level = out.entry(layer).or_insert_with(|| Level {
            lo: f64::INFINITY,
            hi: f64::NEG_INFINITY,
            ..Level::default()
        });
        level.lo = level.lo.min(mean - half);
        level.hi = level.hi.max(mean + half);
        level
            .bins
            .extend(samples.iter().map(|s| (s.0 / SAMPLE_STEP_M).floor() as i64));
        level.ele.extend(way.tag("ele").and_then(parse_metres));
    }
    out
}

/// Roadways and tracks make a level; walkways on their own layer (a raised promenade) and link
/// ramps do not.
fn carries_traffic(way: &OsmWay) -> bool {
    match (way.tag("highway"), way.tag("railway")) {
        (Some(h), _) => VEHICLE_HIGHWAYS.contains(&h),
        (None, Some(r)) => RAIL_KINDS.contains(&r),
        (None, None) => false,
    }
}

const VEHICLE_HIGHWAYS: [&str; 8] = [
    "motorway",
    "trunk",
    "primary",
    "secondary",
    "tertiary",
    "unclassified",
    "residential",
    "service",
];
const RAIL_KINDS: [&str; 5] = ["rail", "subway", "light_rail", "tram", "monorail"];

/// `(u, v)` samples of `way` inside the central part of the axis.
fn central_samples(way: &OsmWay, axis: &Axis, frame: &LocalFrame) -> Vec<(f64, f64)> {
    let len = axis.length();
    let mut out = Vec::new();
    for pair in way.geom.windows(2) {
        let (Some(a), Some(b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let (a, b) = (frame.to_xy(*a), frame.to_xy(*b));
        let seg = (b.0 - a.0).hypot(b.1 - a.1);
        let steps = (seg / SAMPLE_STEP_M).ceil().max(1.0) as usize;
        for k in 0..steps {
            let t = (k as f64) / (steps as f64);
            let (u, v) = axis.to_uv((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            if u - axis.u0 >= CENTRAL_MARGIN * len && axis.u1 - u >= CENTRAL_MARGIN * len {
                out.push((u, v));
            }
        }
    }
    out
}
