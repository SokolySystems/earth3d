//! Overture linear-referencing rules (`road_flags`, `rail_flags`, `level_rules`, `width_rules`)
//! resolved into ground-drawable `[t0, t1]` pieces of a segment.

mod access;
mod sources;

use std::sync::Arc;

use arrow_array::{Array, Float64Array, Int32Array, ListArray, StringArray, StructArray};

/// Flags (besides `is_tunnel`) that mean the segment must not be painted at ground level.
/// `is_covered` is kept: in practice it marks surface streets under viaducts and arcades.
const DROP_FLAGS: &[&str] = &["is_abandoned", "is_disused", "is_indoor"];

/// Linear-referenced rules of one segment row; ranges are length fractions `0..=1`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SegmentRules {
    /// Ranges never drawn at ground for other reasons (indoor, abandoned track).
    pub drop: Vec<(f64, f64)>,
    /// Ranges hidden below ground: tunnel-flagged, or below-ground (`level < 0`) ranges that
    /// [`SegmentRules::bury_below_ground`] did not find to be open cuttings.
    pub tunnel: Vec<(f64, f64)>,
    /// Ranges with `level < 0` and no tunnel flag, not yet decided.
    pub below: Vec<(f64, f64)>,
    /// Explicit `level_rules` values with their ranges.
    pub levels: Vec<((f64, f64), i32)>,
    /// Ranges flagged as bridge decks.
    pub bridge: Vec<(f64, f64)>,
    /// Explicit widths with their ranges.
    pub widths: Vec<((f64, f64), f64)>,
    /// Ranges where motor traffic is denied in one heading (one-way).
    pub oneway: Vec<(f64, f64)>,
    /// `OpenStreetMap` ways the geometry derives from, with their ranges, in order.
    pub ways: Vec<((f64, f64), i64)>,
    /// Positions where the carriageway changes (lanes, direction, width or layer of the
    /// source way), so each drawn piece has one layout.
    pub lane_cuts: Vec<f64>,
}

/// One drawable piece of a segment: `[t0, t1]` length fraction and bridge flag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Piece {
    pub t0: f64,
    pub t1: f64,
    pub is_bridge: bool,
}

fn inside(ranges: &[(f64, f64)], t: f64) -> bool {
    ranges.iter().any(|&(a, b)| a <= t && t <= b)
}

impl SegmentRules {
    /// Splits `0..=1` at every rule boundary and merges neighbours with equal state.
    ///
    /// Bridge ranges are dropped too when `skip_bridges` is set, because the bridge layer
    /// already supplies its own deck there.
    pub(crate) fn pieces(&self, skip_bridges: bool) -> Vec<Piece> {
        let mut cuts: Vec<f64> = vec![0.0, 1.0];
        for &(a, b) in self.drop.iter().chain(&self.tunnel).chain(&self.bridge) {
            cuts.push(a.clamp(0.0, 1.0));
            cuts.push(b.clamp(0.0, 1.0));
        }
        cuts.extend(self.lane_cuts.iter().map(|t| t.clamp(0.0, 1.0)));
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|b, a| (*b - *a).abs() < 1e-9);
        let layout_changes = |t: f64| self.lane_cuts.iter().any(|c| (c - t).abs() < 1e-9);

        let mut out: Vec<Piece> = Vec::new();
        for w in cuts.windows(2) {
            let [a, b] = w else { continue };
            let mid = 0.5 * (a + b);
            let is_bridge = inside(&self.bridge, mid);
            let hidden = inside(&self.drop, mid) || inside(&self.tunnel, mid);
            if hidden || (skip_bridges && is_bridge) {
                continue;
            }
            match out.last_mut() {
                Some(prev)
                    if prev.is_bridge == is_bridge
                        && (prev.t1 - a).abs() < 1e-9
                        && !layout_changes(*a) =>
                {
                    prev.t1 = *b;
                }
                _ => out.push(Piece {
                    t0: *a,
                    t1: *b,
                    is_bridge,
                }),
            }
        }
        out
    }

    /// Maximal bridge / tunnel ranges (tunnel wins where both apply), ignoring other drops so
    /// structure layers see the whole flagged extent.
    pub(crate) fn flagged_pieces(&self) -> Vec<(Piece, bool)> {
        let mut cuts: Vec<f64> = vec![0.0, 1.0];
        for &(a, b) in self.tunnel.iter().chain(&self.bridge) {
            cuts.push(a.clamp(0.0, 1.0));
            cuts.push(b.clamp(0.0, 1.0));
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|b, a| (*b - *a).abs() < 1e-9);
        let mut out: Vec<(Piece, bool)> = Vec::new();
        for w in cuts.windows(2) {
            let [a, b] = w else { continue };
            let mid = 0.5 * (a + b);
            let is_tunnel = inside(&self.tunnel, mid);
            if !is_tunnel && !inside(&self.bridge, mid) {
                continue;
            }
            match out.last_mut() {
                Some((prev, t)) if *t == is_tunnel && (prev.t1 - a).abs() < 1e-9 => prev.t1 = *b,
                _ => out.push((
                    Piece {
                        t0: *a,
                        t1: *b,
                        is_bridge: !is_tunnel,
                    },
                    is_tunnel,
                )),
            }
        }
        out
    }

    /// `level_rules` value at the middle of `piece` (`0` when none applies).
    pub(crate) fn level_at(&self, piece: Piece) -> i32 {
        let mid = 0.5 * (piece.t0 + piece.t1);
        self.levels
            .iter()
            .find(|((a, b), _)| *a <= mid && mid <= *b)
            .map_or(0, |(_, v)| *v)
    }

    /// Source way covering the middle of `piece`.
    pub(crate) fn way_at(&self, piece: Piece) -> Option<i64> {
        let mid = 0.5 * (piece.t0 + piece.t1);
        self.ways
            .iter()
            .find(|((a, b), _)| *a <= mid && mid <= *b)
            .map(|(_, id)| *id)
    }

    /// Settles the below-ground ranges: the parts deriving from a way that `open_air` knows to
    /// carry no tunnel or cover tag are roads in an open cutting and stay drawable; the rest is hidden
    /// like a tunnel, since a negative level alone usually means an unmapped one.
    pub(crate) fn bury_below_ground(&mut self, open_air: impl Fn(i64) -> bool) {
        for (lo, hi) in std::mem::take(&mut self.below) {
            let mut covered = lo;
            for &((a, b), id) in &self.ways {
                let (a, b) = (a.max(lo).max(covered), b.min(hi));
                if b <= a {
                    continue;
                }
                if a > covered {
                    self.tunnel.push((covered, a));
                }
                if !open_air(id) {
                    self.tunnel.push((a, b));
                }
                covered = b;
            }
            if hi > covered {
                self.tunnel.push((covered, hi));
            }
        }
    }

    /// Records a cut wherever consecutive source ways map to different `key`s.
    pub(crate) fn cut_where_ways_differ<K: PartialEq>(&mut self, key: impl Fn(i64) -> K) {
        for pair in self.ways.windows(2) {
            let [(_, a), ((start, _), b)] = pair else {
                continue;
            };
            if key(*a) != key(*b) {
                self.lane_cuts.push(*start);
            }
        }
    }

    /// Whether `piece` is one-way for motor traffic at its middle.
    pub(crate) fn oneway_at(&self, piece: Piece) -> bool {
        inside(&self.oneway, 0.5 * (piece.t0 + piece.t1))
    }

    /// Explicit width covering the middle of `piece`, if Overture carries one.
    pub(crate) fn width_at(&self, piece: Piece) -> Option<f64> {
        let mid = 0.5 * (piece.t0 + piece.t1);
        self.widths
            .iter()
            .find(|((a, b), _)| *a <= mid && mid <= *b)
            .map(|(_, w)| *w)
    }
}

pub(super) fn row_struct(col: Option<&Arc<dyn Array>>, row: usize) -> Option<StructArray> {
    let list = col?.as_any().downcast_ref::<ListArray>()?;
    if list.is_null(row) {
        return None;
    }
    list.value(row)
        .as_any()
        .downcast_ref::<StructArray>()
        .cloned()
}

pub(super) fn between_at(rules: &StructArray, i: usize) -> (f64, f64) {
    let whole = (0.0, 1.0);
    let Some(list) = rules
        .column_by_name("between")
        .and_then(|c| c.as_any().downcast_ref::<ListArray>())
    else {
        return whole;
    };
    if list.is_null(i) {
        return whole;
    }
    let vals = list.value(i);
    match vals.as_any().downcast_ref::<Float64Array>() {
        Some(f) if f.len() >= 2 && f.null_count() == 0 => (f.value(0), f.value(1)),
        _ => whole,
    }
}

pub(super) fn strings_at(rules: &StructArray, field: &str, i: usize) -> Vec<String> {
    let Some(list) = rules
        .column_by_name(field)
        .and_then(|c| c.as_any().downcast_ref::<ListArray>())
    else {
        return Vec::new();
    };
    if list.is_null(i) {
        return Vec::new();
    }
    let vals = list.value(i);
    let Some(strs) = vals.as_any().downcast_ref::<StringArray>() else {
        return Vec::new();
    };
    (0..strs.len())
        .filter(|&k| !strs.is_null(k))
        .map(|k| strs.value(k).to_string())
        .collect()
}

fn push_flag_ranges(col: Option<&Arc<dyn Array>>, row: usize, rules: &mut SegmentRules) {
    let Some(st) = row_struct(col, row) else {
        return;
    };
    for i in 0..st.len() {
        let range = between_at(&st, i);
        for flag in strings_at(&st, "values", i) {
            if flag == "is_bridge" {
                rules.bridge.push(range);
            } else if flag == "is_tunnel" {
                rules.tunnel.push(range);
            } else if DROP_FLAGS.contains(&flag.as_str()) {
                rules.drop.push(range);
            }
        }
    }
}

fn push_level_ranges(col: Option<&Arc<dyn Array>>, row: usize, rules: &mut SegmentRules) {
    let Some(st) = row_struct(col, row) else {
        return;
    };
    let Some(values) = st
        .column_by_name("value")
        .and_then(|c| c.as_any().downcast_ref::<Int32Array>())
    else {
        return;
    };
    for i in 0..st.len() {
        if values.is_null(i) {
            continue;
        }
        let range = between_at(&st, i);
        rules.levels.push((range, values.value(i)));
        if values.value(i) < 0 {
            rules.below.push(range);
        }
    }
}

fn push_width_ranges(col: Option<&Arc<dyn Array>>, row: usize, rules: &mut SegmentRules) {
    let Some(st) = row_struct(col, row) else {
        return;
    };
    let Some(values) = st
        .column_by_name("value")
        .and_then(|c| c.as_any().downcast_ref::<Float64Array>())
    else {
        return;
    };
    for i in 0..st.len() {
        if !values.is_null(i) && values.value(i).is_finite() && values.value(i) > 0.0 {
            rules.widths.push((between_at(&st, i), values.value(i)));
        }
    }
}

/// Reads all ground-relevant linear rules of `row` from the projected rule columns.
pub(crate) fn read_segment_rules(batch: &arrow_array::RecordBatch, row: usize) -> SegmentRules {
    let mut rules = SegmentRules::default();
    push_flag_ranges(batch.column_by_name("road_flags"), row, &mut rules);
    push_flag_ranges(batch.column_by_name("rail_flags"), row, &mut rules);
    push_level_ranges(batch.column_by_name("level_rules"), row, &mut rules);
    push_width_ranges(batch.column_by_name("width_rules"), row, &mut rules);
    access::push_oneway_ranges(batch.column_by_name("access_restrictions"), row, &mut rules);
    sources::push_source_ways(batch.column_by_name("sources"), row, &mut rules);
    rules
}
