//! Overture Maps `base/land_cover` tree scattering over HTTPS Range: generalised forest, shrub
//! and grass cover, which reaches regions whose trees nobody has mapped.

use arrow_array::{Array, RecordBatch, StructArray};
use earth3d_core::{
    BuildingRecord, FootprintPolygon, GeoBbox, LonLat, SourceProvenance, WaterPolygon,
};
use parquet::arrow::arrow_reader::{ArrowReaderOptions, ParquetRecordBatchReaderBuilder};
use parquet::file::reader::{FileReader, SerializedFileReader};

use crate::error::IngestError;
use crate::http_cache::HttpCache;
use crate::overture::arrow_cols::{read_binary, read_string, read_struct_bbox};
use crate::overture::{
    build_projection_mask_for, intersecting_collection_assets, select_intersecting_row_groups,
};
use crate::raster::TerrariumDemSampler;
use crate::trees::TreeTuple;
use crate::wkb::parse_wkb_polygons;

const MAX_TREES: usize = 14_000;

/// Fetches `base/land_cover` forest, shrub and grass polygons of the release at `release_base`
/// and scatters trees over them in `bbox`.
///
/// # Errors
///
/// Returns [`IngestError`] if STAC discovery or Parquet Range requests fail.
pub fn fetch_landcover_trees(
    cache: &HttpCache,
    release_base: &str,
    bbox: GeoBbox,
    dem: Option<&TerrariumDemSampler>,
    buildings: &[BuildingRecord],
    waters: &[WaterPolygon],
) -> Result<(Vec<TreeTuple>, SourceProvenance), IngestError> {
    let col_url = format!("{release_base}/base/land_cover/collection.json");
    let assets = intersecting_collection_assets(cache, &col_url, bbox)?;

    let mut land_polys: Vec<(String, FootprintPolygon)> = Vec::new();
    for (href, size) in assets {
        read_landcover_parquet(cache, &href, size, bbox, &mut land_polys)?;
    }

    let trees = scatter_trees_in_polygons(&land_polys, bbox, dem, buildings, waters);
    let prov = landcover_provenance(col_url, trees.len());
    Ok((trees, prov))
}

/// Provenance of trees scattered in `base/land_cover`, which Overture derives from ESA
/// WorldCover rather than from OpenStreetMap, so it carries that product's licence.
pub(crate) fn landcover_provenance(reference: String, feature_count: usize) -> SourceProvenance {
    SourceProvenance {
        source: "overture-maps-landcover-trees".to_string(),
        license: "CC-BY-4.0".to_string(),
        reference,
        feature_count,
    }
}

fn read_landcover_parquet(
    cache: &HttpCache,
    url: &str,
    known_size: Option<u64>,
    target_bbox: GeoBbox,
    out: &mut Vec<(String, FootprintPolygon)>,
) -> Result<(), IngestError> {
    let reader = cache.open_range_reader(url, known_size)?;
    let ser = SerializedFileReader::new(reader.clone()).map_err(|err| IngestError::Parquet {
        source_url: url.to_string(),
        reason: err.to_string(),
    })?;
    let row_groups = select_intersecting_row_groups(ser.metadata(), target_bbox);
    eprintln!(
        "  overture land_cover: selected {}/{} row groups",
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
    const WANTED: &[&str] = &["id", "subtype", "geometry", "bbox"];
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
        decode_landcover_batch(&batch, target_bbox, out);
    }
    Ok(())
}

fn decode_landcover_batch(
    batch: &RecordBatch,
    target_bbox: GeoBbox,
    out: &mut Vec<(String, FootprintPolygon)>,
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
            && !row_box.intersects(&target_bbox)
        {
            continue;
        }
        let subtype = read_string(batch.column_by_name("subtype"), row).unwrap_or_default();
        if !matches!(
            subtype.as_str(),
            "forest" | "tree" | "trees" | "grass" | "shrub"
        ) {
            continue;
        }
        let Some(wkb) = read_binary(col_geom, row) else {
            continue;
        };
        let Ok(polys) = parse_wkb_polygons(wkb) else {
            continue;
        };
        for poly in polys {
            if poly.bbox().is_some_and(|b| b.intersects(&target_bbox)) {
                out.push((subtype.clone(), poly));
            }
        }
    }
}

fn scatter_trees_in_polygons(
    polys: &[(String, FootprintPolygon)],
    clip_bbox: GeoBbox,
    dem: Option<&TerrariumDemSampler>,
    buildings: &[BuildingRecord],
    waters: &[WaterPolygon],
) -> Vec<TreeTuple> {
    let bldg_boxes: Vec<GeoBbox> = buildings
        .iter()
        .filter_map(|b| b.footprint.bbox())
        .collect();
    let water_boxes: Vec<(GeoBbox, &WaterPolygon)> = waters
        .iter()
        .filter_map(|w| w.polygon.bbox().map(|b| (b, w)))
        .collect();

    let mut raw = Vec::new();
    for (sub, poly) in polys {
        let Some(pb) = poly.bbox() else { continue };
        let step_deg = if sub == "grass" { 0.00034 } else { 0.00018 };
        let min_lon = pb.min_lon.max(clip_bbox.min_lon);
        let max_lon = pb.max_lon.min(clip_bbox.max_lon);
        let min_lat = pb.min_lat.max(clip_bbox.min_lat);
        let max_lat = pb.max_lat.min(clip_bbox.max_lat);
        let cols = (((max_lon - min_lon) / step_deg).floor() as usize).clamp(1, 180);
        let rows = (((max_lat - min_lat) / step_deg).floor() as usize).clamp(1, 180);

        for r in 0..rows {
            for c in 0..cols {
                let h = hash_rc(r, c, poly.exterior.len());
                let jx = ((h & 0xff) as f64 / 255.0 - 0.5) * step_deg * 0.72;
                let jy = (((h >> 8) & 0xff) as f64 / 255.0 - 0.5) * step_deg * 0.72;
                let lon = min_lon + (c as f64 + 0.5) * step_deg + jx;
                let lat = min_lat + (r as f64 + 0.5) * step_deg + jy;
                if !clip_bbox.contains_point(lon, lat) || !point_in_poly(lon, lat, poly) {
                    continue;
                }
                if bldg_boxes.iter().any(|b| b.contains_point(lon, lat)) {
                    continue;
                }
                if water_boxes.iter().any(|&(wb, wp)| {
                    wb.contains_point(lon, lat) && point_in_poly(lon, lat, &wp.polygon)
                }) {
                    continue;
                }
                let elev = dem
                    .and_then(|d| d.sample_elevation_m(lon, lat))
                    .unwrap_or(1.5);
                if elev < 0.8 {
                    continue;
                }
                let radius = 3.8 + ((h >> 16) % 5) as f64 * 0.78;
                let seed = (h >> 20) as f64;
                raw.push([lon, lat, f64::from(elev), radius, seed]);
            }
        }
    }

    if raw.len() <= MAX_TREES {
        return raw;
    }
    let stride = (raw.len() as f64) / (MAX_TREES as f64);
    (0..MAX_TREES)
        .filter_map(|i| raw.get((i as f64 * stride).floor() as usize).copied())
        .collect()
}

fn hash_rc(r: usize, c: usize, salt: usize) -> u32 {
    let mut x = (r as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((c as u32).wrapping_mul(668_265_263))
        .wrapping_add((salt as u32).wrapping_mul(2_147_483_647));
    x = (x ^ (x >> 13)).wrapping_mul(1_274_126_177);
    x ^ (x >> 16)
}

pub(crate) fn point_in_poly(lon: f64, lat: f64, poly: &FootprintPolygon) -> bool {
    if !point_in_ring(lon, lat, &poly.exterior) {
        return false;
    }
    !poly.interiors.iter().any(|h| point_in_ring(lon, lat, h))
}

fn point_in_ring(lon: f64, lat: f64, ring: &[LonLat]) -> bool {
    let mut inside = false;
    let mut prev = match ring.last() {
        Some(p) => p,
        None => return false,
    };
    for curr in ring {
        let intersects = (curr.lat > lat) != (prev.lat > lat)
            && lon
                < (prev.lon - curr.lon) * (lat - curr.lat) / (prev.lat - curr.lat + 1e-18)
                    + curr.lon;
        if intersects {
            inside = !inside;
        }
        prev = curr;
    }
    inside
}
