//! Overture `base/land` and `base/land_use` rows read into tree evidence over HTTPS Range.

use arrow_array::{Array, RecordBatch, StructArray};
use earth3d_core::GeoBbox;
use parquet::arrow::arrow_reader::{ArrowReaderOptions, ParquetRecordBatchReaderBuilder};
use parquet::file::reader::{FileReader, SerializedFileReader};

use super::evidence::{TreeEvidence, TreeFeature, classify_land, classify_land_use};
use crate::error::IngestError;
use crate::http_cache::HttpCache;
use crate::overture::arrow_cols::{read_binary, read_string, read_struct_bbox};
use crate::overture::{
    build_projection_mask_for, intersecting_collection_assets, select_intersecting_row_groups,
};
use crate::wkb::{parse_wkb_linestrings, parse_wkb_points, parse_wkb_polygons};

/// Reading of a `(subtype, class)` pair of one collection.
pub(crate) type Classifier = fn(&str, &str) -> Option<TreeFeature>;

/// Evidence of a region and the collections it was read from.
pub(crate) struct FetchedEvidence {
    pub evidence: TreeEvidence,
    pub land_url: String,
    pub land_use_url: String,
}

/// Reads the `base/land` and `base/land_use` features intersecting `bbox`.
pub(crate) fn fetch_tree_evidence(
    cache: &HttpCache,
    release_base: &str,
    bbox: GeoBbox,
) -> Result<FetchedEvidence, IngestError> {
    let land_url = format!("{release_base}/base/land/collection.json");
    let land_use_url = format!("{release_base}/base/land_use/collection.json");
    let mut evidence = TreeEvidence::default();
    let collections: [(&str, Classifier); 2] = [
        (&land_url, classify_land),
        (&land_use_url, classify_land_use),
    ];
    for (col_url, classify) in collections {
        for (href, size) in intersecting_collection_assets(cache, col_url, bbox)? {
            read_parquet(cache, &href, size, bbox, classify, &mut evidence)?;
        }
    }
    Ok(FetchedEvidence {
        evidence,
        land_url,
        land_use_url,
    })
}

fn read_parquet(
    cache: &HttpCache,
    url: &str,
    known_size: Option<u64>,
    bbox: GeoBbox,
    classify: Classifier,
    out: &mut TreeEvidence,
) -> Result<(), IngestError> {
    let parquet_err = |err: parquet::errors::ParquetError| IngestError::Parquet {
        source_url: url.to_string(),
        reason: err.to_string(),
    };
    let reader = cache.open_range_reader(url, known_size)?;
    let ser = SerializedFileReader::new(reader.clone()).map_err(parquet_err)?;
    let row_groups = select_intersecting_row_groups(ser.metadata(), bbox);
    if row_groups.is_empty() {
        return Ok(());
    }
    let builder =
        ParquetRecordBatchReaderBuilder::try_new_with_options(reader, ArrowReaderOptions::new())
            .map_err(parquet_err)?;
    const WANTED: &[&str] = &["subtype", "class", "geometry", "bbox"];
    let mask = build_projection_mask_for(builder.parquet_schema(), WANTED);
    let batches = builder
        .with_row_groups(row_groups)
        .with_projection(mask)
        .with_batch_size(2048)
        .build()
        .map_err(parquet_err)?;
    for batch in batches {
        let batch = batch.map_err(|err| IngestError::Parquet {
            source_url: url.to_string(),
            reason: err.to_string(),
        })?;
        decode_batch(&batch, bbox, classify, out);
    }
    Ok(())
}

/// Adds the tree-relevant rows of `batch` to `out`. A row whose geometry does not fit its class
/// (a tree row drawn as an area, a wood reduced to a point) says nothing placeable and is left
/// out.
pub(crate) fn decode_batch(
    batch: &RecordBatch,
    bbox: GeoBbox,
    classify: Classifier,
    out: &mut TreeEvidence,
) {
    let Some(col_geom) = batch.column_by_name("geometry") else {
        return;
    };
    let col_bbox = batch
        .column_by_name("bbox")
        .and_then(|c| c.as_any().downcast_ref::<StructArray>());
    for row in 0..batch.num_rows() {
        if let Some(bbox_arr) = col_bbox
            && let Some(row_box) = read_struct_bbox(bbox_arr, row)
            && !row_box.intersects(&bbox)
        {
            continue;
        }
        let subtype = read_string(batch.column_by_name("subtype"), row).unwrap_or_default();
        let class = read_string(batch.column_by_name("class"), row).unwrap_or_default();
        let Some(feature) = classify(&subtype, &class) else {
            continue;
        };
        let Some(wkb) = read_binary(col_geom, row) else {
            continue;
        };
        match feature {
            TreeFeature::Tree => out.trees.extend(
                parse_wkb_points(wkb)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|p| bbox.contains_point(p.lon, p.lat)),
            ),
            TreeFeature::TreeRow => out.rows.extend(
                parse_wkb_linestrings(wkb)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|line| line.len() >= 2),
            ),
            TreeFeature::Stand(_) | TreeFeature::OpenGround => {
                let polys = parse_wkb_polygons(wkb)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|p| p.bbox().is_some_and(|b| b.intersects(&bbox)));
                match feature {
                    TreeFeature::Stand(class) => out.stands.extend(polys.map(|p| (class, p))),
                    _ => out.open_ground.extend(polys),
                }
            }
        }
    }
}
