//! Nearest-neighbour test over placed trees, in a local metre frame.

use std::collections::HashMap;

/// Bucket edge; a query scans the buckets its radius reaches.
const CELL_M: f64 = 16.0;

/// Positions of placed trees, bucketed for distance queries.
#[derive(Default)]
pub(crate) struct SpacingIndex {
    cells: HashMap<(i64, i64), Vec<(f64, f64)>>,
}

fn cell(v: f64) -> i64 {
    (v / CELL_M).floor() as i64
}

impl SpacingIndex {
    pub(crate) fn insert(&mut self, p: (f64, f64)) {
        self.cells
            .entry((cell(p.0), cell(p.1)))
            .or_default()
            .push(p);
    }

    /// Whether any placed tree stands closer than `radius_m` to `p`.
    pub(crate) fn any_within(&self, p: (f64, f64), radius_m: f64) -> bool {
        let r2 = radius_m * radius_m;
        (cell(p.0 - radius_m)..=cell(p.0 + radius_m)).any(|cx| {
            (cell(p.1 - radius_m)..=cell(p.1 + radius_m)).any(|cy| {
                self.cells.get(&(cx, cy)).is_some_and(|bucket| {
                    bucket
                        .iter()
                        .any(|q| (q.0 - p.0).powi(2) + (q.1 - p.1).powi(2) < r2)
                })
            })
        })
    }
}
