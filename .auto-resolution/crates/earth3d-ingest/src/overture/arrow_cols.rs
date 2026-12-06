//! Arrow RecordBatch column extraction helpers for Overture GeoParquet.

use std::sync::Arc;

use arrow_array::{
    Array, BinaryArray, BooleanArray, Float32Array, Float64Array, Int32Array, Int64Array,
    LargeBinaryArray, StringArray, StringViewArray, StructArray,
};
use earth3d_core::GeoBbox;

pub(crate) fn read_struct_bbox(bbox: &StructArray, row: usize) -> Option<GeoBbox> {
    if bbox.is_null(row) {
        return None;
    }
    let xmin = read_f64(bbox.column_by_name("xmin"), row)?;
    let ymin = read_f64(bbox.column_by_name("ymin"), row)?;
    let xmax = read_f64(bbox.column_by_name("xmax"), row)?;
    let ymax = read_f64(bbox.column_by_name("ymax"), row)?;
    GeoBbox::new(xmin, ymin, xmax, ymax)
}

pub(crate) fn read_string(col: Option<&Arc<dyn Array>>, row: usize) -> Option<String> {
    let arr = col?;
    if arr.is_null(row) {
        return None;
    }
    if let Some(s) = arr.as_any().downcast_ref::<StringArray>() {
        return Some(s.value(row).to_string());
    }
    if let Some(s) = arr.as_any().downcast_ref::<StringViewArray>() {
        return Some(s.value(row).to_string());
    }
    None
}

pub(crate) fn read_binary(col: &Arc<dyn Array>, row: usize) -> Option<&[u8]> {
    if col.is_null(row) {
        return None;
    }
    if let Some(b) = col.as_any().downcast_ref::<BinaryArray>() {
        return Some(b.value(row));
    }
    if let Some(b) = col.as_any().downcast_ref::<LargeBinaryArray>() {
        return Some(b.value(row));
    }
    None
}

pub(crate) fn read_f32(col: Option<&Arc<dyn Array>>, row: usize) -> Option<f32> {
    let arr = col?;
    if arr.is_null(row) {
        return None;
    }
    if let Some(a) = arr.as_any().downcast_ref::<Float32Array>() {
        return Some(a.value(row));
    }
    if let Some(a) = arr.as_any().downcast_ref::<Float64Array>() {
        return Some(a.value(row) as f32);
    }
    None
}

pub(crate) fn read_f64(col: Option<&Arc<dyn Array>>, row: usize) -> Option<f64> {
    let arr = col?;
    if arr.is_null(row) {
        return None;
    }
    if let Some(a) = arr.as_any().downcast_ref::<Float64Array>() {
        return Some(a.value(row));
    }
    if let Some(a) = arr.as_any().downcast_ref::<Float32Array>() {
        return Some(f64::from(a.value(row)));
    }
    None
}

pub(crate) fn read_i64(col: Option<&Arc<dyn Array>>, row: usize) -> Option<i64> {
    let arr = col?;
    if arr.is_null(row) {
        return None;
    }
    if let Some(a) = arr.as_any().downcast_ref::<Int32Array>() {
        return Some(i64::from(a.value(row)));
    }
    if let Some(a) = arr.as_any().downcast_ref::<Int64Array>() {
        return Some(a.value(row));
    }
    None
}

pub(crate) fn read_bool(col: Option<&Arc<dyn Array>>, row: usize) -> Option<bool> {
    let arr = col?;
    if arr.is_null(row) {
        return None;
    }
    arr.as_any()
        .downcast_ref::<BooleanArray>()
        .map(|a| a.value(row))
}
