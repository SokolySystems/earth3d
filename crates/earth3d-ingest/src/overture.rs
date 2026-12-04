//! Overture Maps STAC discovery and GeoParquet building/building_part reader over HTTPS Range.

pub(crate) mod arrow_cols;

use std::collections::HashMap;

use arrow_array::{Array, RecordBatch, StructArray};
use earth3d_core::{
    BuildingClass, BuildingRecord, GeoBbox, RoofShape, SourceProvenance, SourceTier,
    assign_facade_style, parse_color_hex_or_name, style::RegionArchetype,
};
use parquet::arrow::ProjectionMask;
use parquet::arrow::arrow_reader::{ArrowReaderOptions, ParquetRecordBatchReaderBuilder};
use parquet::file::metadata::ParquetMetaData;
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::file::statistics::Statistics;
use serde::Deserialize;

use crate::error::IngestError;
use crate::http_cache::HttpCache;
use crate::wkb::parse_wkb_polygons;
use arrow_cols::{read_binary, read_bool, read_f32, read_i64, read_string, read_struct_bbox};

/// Official Overture Maps root STAC catalog URL.
pub const DEFAULT_OVERTURE_STAC_URL: &str = "https://stac.overturemaps.org/catalog.json";

#[derive(Debug, Deserialize)]
struct StacCatalog {
    links: Vec<StacLink>,
}

#[derive(Debug, Deserialize)]
struct StacLink {
    rel: String,
    href: String,
    #[serde(default)]
    latest: Option<bool>,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StacCollection {
    extent: StacExtent,
    links: Vec<StacLink>,
}

#[derive(Debug, Deserialize)]
struct StacExtent {
    spatial: StacSpatial,
}

#[derive(Debug, Deserialize)]
struct StacSpatial {
    bbox: Vec<[f64; 4]>,
}

#[derive(Debug, Deserialize)]
struct StacItem {
    #[serde(default)]
    bbox: Option<[f64; 4]>,
    assets: HashMap<String, StacAsset>,
}

#[derive(Debug, Deserialize)]
struct StacAsset {
    href: String,
    #[serde(rename = "file:size", default)]
    file_size: Option<u64>,
}

/// Fetches Overture `building` and `building_part` features intersecting `bbox`.
///
/// # Errors
///
/// Returns [`IngestError`] if the STAC catalog or Parquet files cannot be fetched or decoded.
pub fn fetch_overture_buildings(
    cache: &HttpCache,
    stac_url: &str,
    bbox: GeoBbox,
) -> Result<(Vec<BuildingRecord>, SourceProvenance), IngestError> {
    let release_href = resolve_latest_release_catalog(cache, stac_url)?;
    let release_base = release_href
        .strip_suffix("/catalog.json")
        .unwrap_or(&release_href);
    let mut records = Vec::new();
    let mut refs = Vec::new();
    for (btype, is_part) in [("building", false), ("building_part", true)] {
        let col_url = format!("{release_base}/buildings/{btype}/collection.json");
        let part_records = fetch_collection_type(cache, &col_url, bbox, is_part)?;
        refs.push(col_url);
        records.extend(part_records);
    }
    let provenance = SourceProvenance {
        source: "overture-maps-buildings".to_string(),
        license: "ODbL-1.0".to_string(),
        reference: refs.join(", "),
        feature_count: records.len(),
    };
    Ok((records, provenance))
}

pub(crate) fn resolve_latest_release_catalog(
    cache: &HttpCache,
    stac_url: &str,
) -> Result<String, IngestError> {
    let root: StacCatalog = cache.get_json(stac_url)?;
    if let Some(link) = root
        .links
        .iter()
        .find(|l| l.rel == "child" && l.latest == Some(true))
    {
        return Ok(link.href.clone());
    }
    root.links
        .iter()
        .filter(|l| l.rel == "child")
        .max_by(|a, b| a.title.cmp(&b.title))
        .map(|l| l.href.clone())
        .ok_or_else(|| IngestError::Json {
            context: stac_url.to_string(),
            reason: "no child release links in Overture STAC catalog".to_string(),
        })
}

pub(crate) fn intersecting_collection_assets(
    cache: &HttpCache,
    col_url: &str,
    target_bbox: GeoBbox,
) -> Result<Vec<(String, Option<u64>)>, IngestError> {
    let col: StacCollection = cache.get_json(col_url)?;
    let items: Vec<&StacLink> = col.links.iter().filter(|l| l.rel == "item").collect();
    let bboxes = &col.extent.spatial.bbox;
    let offset = usize::from(bboxes.len() == items.len().wrapping_add(1));

    let mut out = Vec::new();
    for (idx, link) in items.iter().enumerate() {
        if let Some(b) = bboxes.get(idx.wrapping_add(offset))
            && let Some(item_box) = GeoBbox::new(b[0], b[1], b[2], b[3])
            && !item_box.intersects(&target_bbox)
        {
            continue;
        }
        let item: StacItem = cache.get_json(&link.href)?;
        if let Some(b) = item.bbox
            && let Some(item_box) = GeoBbox::new(b[0], b[1], b[2], b[3])
            && !item_box.intersects(&target_bbox)
        {
            continue;
        }
        let asset = item
            .assets
            .get("aws")
            .or_else(|| item.assets.values().next())
            .ok_or_else(|| IngestError::Json {
                context: link.href.clone(),
                reason: "STAC item has no assets".to_string(),
            })?;
        out.push((asset.href.clone(), asset.file_size));
    }
    Ok(out)
}

fn fetch_collection_type(
    cache: &HttpCache,
    col_url: &str,
    target_bbox: GeoBbox,
    is_part: bool,
) -> Result<Vec<BuildingRecord>, IngestError> {
    let assets = intersecting_collection_assets(cache, col_url, target_bbox)?;
    let mut out = Vec::new();
    for (href, file_size) in assets {
        let chunk = read_parquet_bbox(cache, &href, file_size, target_bbox, is_part)?;
        out.extend(chunk);
    }
    Ok(out)
}

fn read_parquet_bbox(
    cache: &HttpCache,
    url: &str,
    known_size: Option<u64>,
    target_bbox: GeoBbox,
    is_part: bool,
) -> Result<Vec<BuildingRecord>, IngestError> {
    let range_reader = cache.open_range_reader(url, known_size)?;
    let ser_reader =
        SerializedFileReader::new(range_reader.clone()).map_err(|err| IngestError::Parquet {
            source_url: url.to_string(),
            reason: err.to_string(),
        })?;
    let meta = ser_reader.metadata();
    let row_groups = select_intersecting_row_groups(meta, target_bbox);
    eprintln!(
        "  overture {}: selected {}/{} row groups",
        if is_part { "building_part" } else { "building" },
        row_groups.len(),
        meta.num_row_groups()
    );
    if row_groups.is_empty() {
        return Ok(Vec::new());
    }

    let builder = ParquetRecordBatchReaderBuilder::try_new_with_options(
        range_reader,
        ArrowReaderOptions::new(),
    )
    .map_err(|err| IngestError::Parquet {
        source_url: url.to_string(),
        reason: err.to_string(),
    })?;
    let mask = build_projection_mask(builder.parquet_schema());
    let reader = builder
        .with_row_groups(row_groups)
        .with_projection(mask)
        .with_batch_size(4096)
        .build()
        .map_err(|err| IngestError::Parquet {
            source_url: url.to_string(),
            reason: err.to_string(),
        })?;

    let mut out = Vec::new();
    for batch_res in reader {
        let batch = batch_res.map_err(|err| IngestError::Parquet {
            source_url: url.to_string(),
            reason: err.to_string(),
        })?;
        decode_batch(&batch, target_bbox, is_part, &mut out);
    }
    Ok(out)
}

pub(crate) fn select_intersecting_row_groups(
    meta: &ParquetMetaData,
    target: GeoBbox,
) -> Vec<usize> {
    let descr = meta.file_metadata().schema_descr();
    let mut xmin_col = None;
    let mut xmax_col = None;
    let mut ymin_col = None;
    let mut ymax_col = None;
    for (idx, col) in descr.columns().iter().enumerate() {
        let parts = col.path().parts();
        if parts.first().map(String::as_str) == Some("bbox") {
            match parts.get(1).map(String::as_str) {
                Some("xmin") => xmin_col = Some(idx),
                Some("xmax") => xmax_col = Some(idx),
                Some("ymin") => ymin_col = Some(idx),
                Some("ymax") => ymax_col = Some(idx),
                _ => {}
            }
        }
    }
    let mut keep = Vec::new();
    for rg_idx in 0..meta.num_row_groups() {
        let rg = meta.row_group(rg_idx);
        let intersects = match (xmin_col, xmax_col, ymin_col, ymax_col) {
            (Some(cxmin), Some(cxmax), Some(cymin), Some(cymax)) => {
                let b_xmin = stat_min_f64(rg.column(cxmin).statistics());
                let b_xmax = stat_max_f64(rg.column(cxmax).statistics());
                let b_ymin = stat_min_f64(rg.column(cymin).statistics());
                let b_ymax = stat_max_f64(rg.column(cymax).statistics());
                match (b_xmin, b_ymin, b_xmax, b_ymax) {
                    (Some(x0), Some(y0), Some(x1), Some(y1)) => GeoBbox::new(x0, y0, x1, y1)
                        .map(|b| b.intersects(&target))
                        .unwrap_or(true),
                    _ => true,
                }
            }
            _ => true,
        };
        if intersects {
            keep.push(rg_idx);
        }
    }
    keep
}

fn stat_min_f64(stats: Option<&Statistics>) -> Option<f64> {
    match stats? {
        Statistics::Float(s) => s.min_opt().map(|v| f64::from(*v)),
        Statistics::Double(s) => s.min_opt().copied(),
        _ => None,
    }
}

fn stat_max_f64(stats: Option<&Statistics>) -> Option<f64> {
    match stats? {
        Statistics::Float(s) => s.max_opt().map(|v| f64::from(*v)),
        Statistics::Double(s) => s.max_opt().copied(),
        _ => None,
    }
}

pub(crate) fn build_projection_mask_for(
    schema: &parquet::schema::types::SchemaDescriptor,
    wanted: &[&str],
) -> ProjectionMask {
    let mut root_indices = Vec::new();
    for (idx, field) in schema.root_schema().get_fields().iter().enumerate() {
        if wanted.contains(&field.name()) {
            root_indices.push(idx);
        }
    }
    ProjectionMask::roots(schema, root_indices)
}

fn build_projection_mask(schema: &parquet::schema::types::SchemaDescriptor) -> ProjectionMask {
    const WANTED: &[&str] = &[
        "id",
        "height",
        "min_height",
        "is_underground",
        "num_floors",
        "subtype",
        "class",
        "facade_color",
        "facade_material",
        "roof_material",
        "roof_shape",
        "roof_direction",
        "roof_color",
        "roof_height",
        "geometry",
        "has_parts",
        "building_id",
        "bbox",
    ];
    build_projection_mask_for(schema, WANTED)
}

fn decode_batch(
    batch: &RecordBatch,
    target_bbox: GeoBbox,
    is_part: bool,
    out: &mut Vec<BuildingRecord>,
) {
    let n = batch.num_rows();
    let col_id = batch.column_by_name("id");
    let col_geom = batch.column_by_name("geometry");
    let (Some(col_id), Some(col_geom)) = (col_id, col_geom) else {
        return;
    };
    let col_bbox = batch
        .column_by_name("bbox")
        .and_then(|c| c.as_any().downcast_ref::<StructArray>());
    for row in 0..n {
        if let Some(bbox_arr) = col_bbox
            && let Some(row_box) = read_struct_bbox(bbox_arr, row)
            && !row_box.intersects(&target_bbox)
        {
            continue;
        }
        if read_bool(batch.column_by_name("is_underground"), row) == Some(true) {
            continue;
        }
        let Some(wkb) = read_binary(col_geom, row) else {
            continue;
        };
        let Ok(polys) = parse_wkb_polygons(wkb) else {
            continue;
        };
        let base_id = read_string(Some(col_id), row).unwrap_or_else(|| format!("ov_{row}"));
        build_records_from_row(batch, row, &base_id, polys, target_bbox, is_part, out);
    }
}

struct RowAttributes {
    height_m: f32,
    min_height_m: f32,
    num_floors: Option<u16>,
    facade_mat: Option<String>,
    facade_color: Option<String>,
    roof_shape: RoofShape,
    roof_height_m: f32,
    roof_dir: Option<f32>,
    roof_rgb: [u8; 3],
    facade_rgb: Option<[u8; 3]>,
    has_parts: bool,
    parent_id: Option<String>,
    class: BuildingClass,
}

fn read_row_attributes(batch: &RecordBatch, row: usize) -> RowAttributes {
    let height_m = read_f32(batch.column_by_name("height"), row).unwrap_or(0.0);
    let subtype = read_string(batch.column_by_name("subtype"), row);
    let class_str = read_string(batch.column_by_name("class"), row);
    let facade_color = read_string(batch.column_by_name("facade_color"), row);
    let roof_color = read_string(batch.column_by_name("roof_color"), row);
    let roof_shape_str = read_string(batch.column_by_name("roof_shape"), row);
    RowAttributes {
        height_m,
        min_height_m: read_f32(batch.column_by_name("min_height"), row).unwrap_or(0.0),
        num_floors: read_i64(batch.column_by_name("num_floors"), row)
            .and_then(|v| u16::try_from(v).ok())
            .filter(|&v| v > 0),
        facade_mat: read_string(batch.column_by_name("facade_material"), row),
        facade_rgb: facade_color.as_deref().and_then(parse_color_hex_or_name),
        facade_color,
        roof_shape: roof_shape_str
            .as_deref()
            .map(RoofShape::from_tag)
            .unwrap_or(RoofShape::Flat),
        roof_height_m: read_f32(batch.column_by_name("roof_height"), row).unwrap_or(0.0),
        roof_dir: read_f32(batch.column_by_name("roof_direction"), row),
        roof_rgb: roof_color
            .as_deref()
            .and_then(parse_color_hex_or_name)
            .unwrap_or([128, 128, 132]),
        has_parts: read_bool(batch.column_by_name("has_parts"), row).unwrap_or(false),
        parent_id: read_string(batch.column_by_name("building_id"), row),
        class: BuildingClass::from_tags(subtype.as_deref(), class_str.as_deref(), height_m),
    }
}

fn build_records_from_row(
    batch: &RecordBatch,
    row: usize,
    base_id: &str,
    polys: Vec<earth3d_core::FootprintPolygon>,
    target_bbox: GeoBbox,
    is_part: bool,
    out: &mut Vec<BuildingRecord>,
) {
    let attrs = read_row_attributes(batch, row);
    for (poly_idx, poly) in polys.into_iter().enumerate() {
        let Some(pbox) = poly.bbox() else {
            continue;
        };
        if !pbox.intersects(&target_bbox) {
            continue;
        }
        let center = poly.centroid().unwrap_or_else(|| pbox.center());
        let (facade_style_id, floor_height_m) = assign_facade_style(
            attrs.class,
            attrs.height_m,
            poly.area_m2(),
            attrs.facade_mat.as_deref(),
            attrs.facade_color.as_deref(),
            RegionArchetype::from_lon_lat(center.lon, center.lat),
        );
        let id = if poly_idx == 0 {
            base_id.to_string()
        } else {
            format!("{base_id}#{poly_idx}")
        };
        out.push(BuildingRecord {
            id,
            parent_id: attrs.parent_id.clone(),
            is_part,
            has_parts: attrs.has_parts,
            tier: if is_part {
                SourceTier::Tier0Landmark
            } else {
                SourceTier::Tier3GlobalBase
            },
            source: if is_part {
                "overture-building-part".to_string()
            } else {
                "overture-building".to_string()
            },
            footprint: poly,
            height_m: attrs.height_m,
            min_height_m: attrs.min_height_m,
            ground_elev_m: 0.0,
            skirt_depth_m: 3.0,
            num_floors: attrs.num_floors,
            floor_height_m,
            roof_shape: attrs.roof_shape,
            roof_height_m: attrs.roof_height_m,
            roof_direction_deg: attrs.roof_dir,
            roof_rgb: attrs.roof_rgb,
            facade_rgb: attrs.facade_rgb,
            facade_style_id,
            class: attrs.class,
            explicit_lod2: None,
        });
    }
}
