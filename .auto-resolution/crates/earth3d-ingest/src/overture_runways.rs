//! Overture Maps `base/infrastructure` airport runway centrelines, the data source for
//! runway clearance anywhere on Earth.

use arrow_array::{Array, RecordBatch, StructArray};
use earth3d_core::{GeoBbox, LonLat, SourceProvenance};
use parquet::arrow::arrow_reader::{ArrowReaderOptions, ParquetRecordBatchReaderBuilder};
use parquet::file::reader::{FileReader, SerializedFileReader};

use crate::error::IngestError;
use crate::http_cache::HttpCache;
use crate::overture::arrow_cols::{read_binary, read_string, read_struct_bbox};
use crate::overture::{
    build_projection_mask_for, intersecting_collection_assets, resolve_latest_release_catalog,
    select_intersecting_row_groups,
};
use crate::wkb::parse_wkb_linestrings;

/// `(id, centreline)` of one runway.
pub type RunwayLine = (String, Vec<LonLat>);

/// Fetches runway centrelines (`subtype = airport`, `class = runway`) intersecting `bbox`.
///
/// # Errors
///
/// Returns [`IngestError`] if STAC discovery or GeoParquet Range reads fail.
pub fn fetch_overture_runways(
    cache: &HttpCache,
    stac_url: &str,
    bbox: GeoBbox,
) -> Result<(Vec<RunwayLine>, SourceProvenance), IngestError> {
    let release_href = resolve_latest_release_catalog(cache, stac_url)?;
    let release_base = release_href
        .strip_suffix("/catalog.json")
        .unwrap_or(&release_href);
    let col_url = format!("{release_base}/base/infrastructure/collection.json");
    let mut out = Vec::new();
    for (href, size) in intersecting_collection_assets(cache, &col_url, bbox)? {
        read_runway_parquet(cache, &href, size, bbox, &mut out)?;
    }
    let prov = SourceProvenance {
        source: "overture-maps-runways".to_string(),
        license: "ODbL-1.0".to_string(),
        reference: col_url,
        feature_count: out.len(),
    };
    Ok((out, prov))
}

fn parquet_err(url: &str, err: impl ToString) -> IngestError {
    IngestError::Parquet {
        source_url: url.to_string(),
        reason: err.to_string(),
    }
}

fn read_runway_parquet(
    cache: &HttpCache,
    url: &str,
    known_size: Option<u64>,
    target_bbox: GeoBbox,
    out: &mut Vec<RunwayLine>,
) -> Result<(), IngestError> {
    let reader = cache.open_range_reader(url, known_size)?;
    let ser = SerializedFileReader::new(reader.clone()).map_err(|e| parquet_err(url, e))?;
    let row_groups = select_intersecting_row_groups(ser.metadata(), target_bbox);
    if row_groups.is_empty() {
        return Ok(());
    }
    let builder =
        ParquetRecordBatchReaderBuilder::try_new_with_options(reader, ArrowReaderOptions::new())
            .map_err(|e| parquet_err(url, e))?;
    const WANTED: &[&str] = &["id", "subtype", "class", "geometry", "bbox"];
    let mask = build_projection_mask_for(builder.parquet_schema(), WANTED);
    let batches = builder
        .with_row_groups(row_groups)
        .with_projection(mask)
        .with_batch_size(4096)
        .build()
        .map_err(|e| parquet_err(url, e))?;
    for batch in batches {
        decode_runways(&batch.map_err(|e| parquet_err(url, e))?, target_bbox, out);
    }
    Ok(())
}

fn decode_runways(batch: &RecordBatch, target_bbox: GeoBbox, out: &mut Vec<RunwayLine>) {
    let (Some(col_id), Some(col_geom)) =
        (batch.column_by_name("id"), batch.column_by_name("geometry"))
    else {
        return;
    };
    let col_bbox = batch
        .column_by_name("bbox")
        .and_then(|c| c.as_any().downcast_ref::<StructArray>());
    for row in 0..batch.num_rows() {
        let class = read_string(batch.column_by_name("class"), row);
        if class.as_deref() != Some("runway") {
            continue;
        }
        if let Some(bbox_arr) = col_bbox
            && let Some(row_box) = read_struct_bbox(bbox_arr, row)
            && !row_box.intersects(&target_bbox)
        {
            continue;
        }
        let Some(lines) = read_binary(col_geom, row).and_then(|w| parse_wkb_linestrings(w).ok())
        else {
            continue;
        };
        let id = read_string(Some(col_id), row).unwrap_or_else(|| format!("runway_{row}"));
        out.extend(
            lines
                .into_iter()
                .filter(|l| l.len() >= 2)
                .map(|l| (id.clone(), l)),
        );
    }
}
