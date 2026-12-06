//! Overture Maps `base/water` GeoParquet reader over HTTPS Range.

use arrow_array::{Array, RecordBatch, StructArray};
use earth3d_core::{GeoBbox, SourceProvenance, WaterClass, WaterPolygon};
use parquet::arrow::arrow_reader::{ArrowReaderOptions, ParquetRecordBatchReaderBuilder};
use parquet::file::reader::{FileReader, SerializedFileReader};

use crate::error::IngestError;
use crate::http_cache::HttpCache;
use crate::overture::arrow_cols::{read_binary, read_bool, read_string, read_struct_bbox};
use crate::overture::{
    build_projection_mask_for, intersecting_collection_assets, resolve_latest_release_catalog,
    select_intersecting_row_groups,
};
use crate::raster::TerrariumDemSampler;
use crate::wkb::parse_wkb_polygons;

/// Fetches polygonal Overture `base/water` bodies intersecting `bbox` padded for seamless coastal aprons.
///
/// # Errors
///
/// Returns [`IngestError`] if STAC discovery or GeoParquet Range reads fail.
pub fn fetch_overture_water(
    cache: &HttpCache,
    stac_url: &str,
    bbox: GeoBbox,
    dem: Option<&TerrariumDemSampler>,
) -> Result<(Vec<WaterPolygon>, SourceProvenance), IngestError> {
    let padded = GeoBbox::new(
        (bbox.min_lon - 0.025).max(-180.0),
        (bbox.min_lat - 0.025).max(-85.0),
        (bbox.max_lon + 0.025).min(180.0),
        (bbox.max_lat + 0.025).min(85.0),
    )
    .unwrap_or(bbox);

    let release_href = resolve_latest_release_catalog(cache, stac_url)?;
    let release_base = release_href
        .strip_suffix("/catalog.json")
        .unwrap_or(&release_href);
    let col_url = format!("{release_base}/base/water/collection.json");
    let assets = intersecting_collection_assets(cache, &col_url, padded)?;

    let mut out = Vec::new();
    for (href, size) in assets {
        read_water_parquet(cache, &href, size, padded, dem, &mut out)?;
    }

    let prov = SourceProvenance {
        source: "overture-maps-water".to_string(),
        license: "ODbL-1.0".to_string(),
        reference: col_url,
        feature_count: out.len(),
    };
    Ok((out, prov))
}

fn read_water_parquet(
    cache: &HttpCache,
    url: &str,
    known_size: Option<u64>,
    target_bbox: GeoBbox,
    dem: Option<&TerrariumDemSampler>,
    out: &mut Vec<WaterPolygon>,
) -> Result<(), IngestError> {
    let reader = cache.open_range_reader(url, known_size)?;
    let ser = SerializedFileReader::new(reader.clone()).map_err(|err| IngestError::Parquet {
        source_url: url.to_string(),
        reason: err.to_string(),
    })?;
    let row_groups = select_intersecting_row_groups(ser.metadata(), target_bbox);
    eprintln!(
        "  overture water: selected {}/{} row groups",
        row_groups.len(),
        ser.metadata().num_row_groups()
    );
    if row_groups.is_empty() {
        return Ok(());
    }

    let builder =
        ParquetRecordBatchReaderBuilder::try_new_with_options(reader, ArrowReaderOptions::new())
            .map_err(|err| IngestError::Parquet {
                source_url: url.to_string(),
                reason: err.to_string(),
            })?;
    const WANTED: &[&str] = &[
        "id",
        "subtype",
        "class",
        "is_intermittent",
        "is_salt",
        "geometry",
        "bbox",
    ];
    let mask = build_projection_mask_for(builder.parquet_schema(), WANTED);
    let batch_reader = builder
        .with_row_groups(row_groups)
        .with_projection(mask)
        .with_batch_size(2048)
        .build()
        .map_err(|err| IngestError::Parquet {
            source_url: url.to_string(),
            reason: err.to_string(),
        })?;

    for batch_res in batch_reader {
        let batch = batch_res.map_err(|err| IngestError::Parquet {
            source_url: url.to_string(),
            reason: err.to_string(),
        })?;
        decode_water_batch(&batch, target_bbox, dem, out);
    }
    Ok(())
}

fn decode_water_batch(
    batch: &RecordBatch,
    target_bbox: GeoBbox,
    dem: Option<&TerrariumDemSampler>,
    out: &mut Vec<WaterPolygon>,
) {
    let (Some(col_id), Some(col_geom)) =
        (batch.column_by_name("id"), batch.column_by_name("geometry"))
    else {
        return;
    };
    let col_bbox = batch
        .column_by_name("bbox")
        .and_then(|c| c.as_any().downcast_ref::<StructArray>());

    for row in 0..batch.num_rows() {
        if let Some(bbox_arr) = col_bbox
            && let Some(row_box) = read_struct_bbox(bbox_arr, row)
            && !row_box.intersects(&target_bbox)
        {
            continue;
        }
        if read_bool(batch.column_by_name("is_intermittent"), row) == Some(true) {
            continue;
        }
        let Some(wkb) = read_binary(col_geom, row) else {
            continue;
        };
        let Ok(polys) = parse_wkb_polygons(wkb) else {
            continue;
        };
        let base_id = read_string(Some(col_id), row).unwrap_or_else(|| format!("water_{row}"));
        let subtype = read_string(batch.column_by_name("subtype"), row);
        let class_str = read_string(batch.column_by_name("class"), row);
        let class = WaterClass::from_tags(subtype.as_deref(), class_str.as_deref());
        let is_salt = read_bool(batch.column_by_name("is_salt"), row).unwrap_or(false)
            || matches!(class, WaterClass::Ocean);

        for (idx, poly) in polys.into_iter().enumerate() {
            if !poly.bbox().is_some_and(|b| b.intersects(&target_bbox)) {
                continue;
            }
            let elev_m = if is_salt || matches!(class, WaterClass::Ocean | WaterClass::River) {
                0.0
            } else {
                sample_water_elev(poly.centroid(), dem)
            };
            let id = if idx == 0 {
                base_id.clone()
            } else {
                format!("{base_id}#{idx}")
            };
            out.push(WaterPolygon {
                id,
                class,
                is_salt,
                elev_m,
                polygon: poly,
            });
        }
    }
}

fn sample_water_elev(
    center: Option<earth3d_core::LonLat>,
    dem: Option<&TerrariumDemSampler>,
) -> f32 {
    let (Some(c), Some(sampler)) = (center, dem) else {
        return 0.0;
    };
    sampler
        .sample_elevation_m(c.lon, c.lat)
        .unwrap_or(0.0)
        .clamp(0.0, 45.0)
}
