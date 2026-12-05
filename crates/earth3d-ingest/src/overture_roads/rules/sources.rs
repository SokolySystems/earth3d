//! `OpenStreetMap` ways a segment derives from, read from the Overture `sources` column.

use std::sync::Arc;

use arrow_array::{Array, StringArray, StructArray};

use super::{SegmentRules, between_at, row_struct};

/// Way id of an OSM record id such as `w123@4`.
fn osm_way_id(record_id: &str) -> Option<i64> {
    let rest = record_id.strip_prefix('w')?;
    rest.split('@').next()?.parse::<i64>().ok()
}

fn string_at(st: &StructArray, field: &str, i: usize) -> Option<String> {
    let col = st
        .column_by_name(field)?
        .as_any()
        .downcast_ref::<StringArray>()?;
    (!col.is_null(i)).then(|| col.value(i).to_string())
}

/// Appends the geometry-source ways of `row` (entries whose `property` is empty; the others
/// attribute single properties such as routes) with their ranges, ordered along the segment.
pub(super) fn push_source_ways(col: Option<&Arc<dyn Array>>, row: usize, rules: &mut SegmentRules) {
    let Some(st) = row_struct(col, row) else {
        return;
    };
    for i in 0..st.len() {
        if string_at(&st, "property", i).is_some_and(|p| !p.is_empty()) {
            continue;
        }
        if let Some(id) = string_at(&st, "record_id", i).and_then(|r| osm_way_id(&r)) {
            rules.ways.push((between_at(&st, i), id));
        }
    }
    rules.ways.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
}
