//! One-way detection from Overture `access_restrictions`.

use std::sync::Arc;

use arrow_array::{Array, ListArray, StringArray, StructArray};

use super::{SegmentRules, between_at, row_struct, strings_at};

/// Modes whose one-way restriction makes the road one-way for painting purposes.
const MOTOR_MODES: &[&str] = &["motor_vehicle", "vehicle", "car"];

fn string_field(st: &StructArray, field: &str, i: usize) -> Option<String> {
    let col = st
        .column_by_name(field)?
        .as_any()
        .downcast_ref::<StringArray>()?;
    (!col.is_null(i)).then(|| col.value(i).to_string())
}

fn list_len(st: &StructArray, field: &str, i: usize) -> usize {
    st.column_by_name(field)
        .and_then(|c| c.as_any().downcast_ref::<ListArray>())
        .filter(|l| !l.is_null(i))
        .map_or(0, |l| l.value(i).len())
}

/// A rule `i` is a one-way rule when it unconditionally denies one heading to motor traffic;
/// time windows, vehicle limits and purpose exemptions (`using`, `recognized`) are ignored
/// because the road still carries two-way traffic most of the time.
fn is_oneway_rule(rules: &StructArray, when: Option<&StructArray>, i: usize) -> bool {
    if string_field(rules, "access_type", i).as_deref() != Some("denied") {
        return false;
    }
    let Some(when) = when.filter(|w| !w.is_null(i)) else {
        return false;
    };
    let heading = string_field(when, "heading", i);
    if !matches!(heading.as_deref(), Some("forward" | "backward")) {
        return false;
    }
    if string_field(when, "during", i).is_some()
        || ["using", "recognized", "vehicle"]
            .iter()
            .any(|f| list_len(when, f, i) > 0)
    {
        return false;
    }
    let modes = strings_at(when, "mode", i);
    modes.is_empty() || modes.iter().any(|m| MOTOR_MODES.contains(&m.as_str()))
}

/// Appends the one-way ranges of `row` to `rules.oneway`.
pub(super) fn push_oneway_ranges(
    col: Option<&Arc<dyn Array>>,
    row: usize,
    rules: &mut SegmentRules,
) {
    let Some(st) = row_struct(col, row) else {
        return;
    };
    let when = st
        .column_by_name("when")
        .and_then(|c| c.as_any().downcast_ref::<StructArray>());
    for i in 0..st.len() {
        if is_oneway_rule(&st, when, i) {
            rules.oneway.push(between_at(&st, i));
        }
    }
}
