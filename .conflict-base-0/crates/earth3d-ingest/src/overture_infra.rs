//! Overture Maps `base/infrastructure` (`bridge`) GeoParquet reader over HTTPS Range.

use arrow_array::{Array, RecordBatch, StructArray};
use earth3d_core::{BridgeMaterial, BridgeSpec, BridgeStyle, GeoBbox, LonLat};
use parquet::arrow::arrow_reader::{ArrowReaderOptions, ParquetRecordBatchReaderBuilder};
use parquet::file::reader::{FileReader, SerializedFileReader};

use crate::error::IngestError;
use crate::http_cache::HttpCache;
use crate::overture::arrow_cols::{read_binary, read_string, read_struct_bbox};
use crate::overture::{
    build_projection_mask_for, intersecting_collection_assets, resolve_latest_release_catalog,
    select_intersecting_row_groups,
};
use crate::wkb::parse_wkb_polygons;

/// Fetches polygonal bridge decks from Overture `base/infrastructure` as global `Viaduct` spans.
pub(crate) fn fetch_overture_infra_bridges(
    cache: &HttpCache,
    stac_url: &str,
    bbox: GeoBbox,
) -> Option<Vec<BridgeSpec>> {
    let release_href = resolve_latest_release_catalog(cache, stac_url).ok()?;
    let release_base = release_href
        .strip_suffix("/catalog.json")
        .unwrap_or(&release_href);
    let col_url = format!("{release_base}/base/infrastructure/collection.json");
    let assets = intersecting_collection_assets(cache, &col_url, bbox).ok()?;
    let mut out = Vec::new();
    for (href, size) in assets {
        drop(read_infra_parquet(cache, &href, size, bbox, &mut out));
    }
    Some(out)
}

fn read_infra_parquet(
    cache: &HttpCache,
    url: &str,
    known_size: Option<u64>,
    target_bbox: GeoBbox,
    out: &mut Vec<BridgeSpec>,
) -> Result<(), IngestError> {
    let reader = cache.open_range_reader(url, known_size)?;
    let ser = SerializedFileReader::new(reader.clone()).map_err(|err| IngestError::Parquet {
        source_url: url.to_string(),
        reason: err.to_string(),
    })?;
    let row_groups = select_intersecting_row_groups(ser.metadata(), target_bbox);
    if row_groups.is_empty() {
        return Ok(());
    }
    let builder =
        ParquetRecordBatchReaderBuilder::try_new_with_options(reader, ArrowReaderOptions::new())
            .map_err(|err| IngestError::Parquet {
                source_url: url.to_string(),
                reason: err.to_string(),
            })?;
    const WANTED: &[&str] = &["id", "subtype", "class", "geometry", "bbox"];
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
        decode_infra_batch(&batch, target_bbox, out);
    }
    Ok(())
}

fn decode_infra_batch(batch: &RecordBatch, target_bbox: GeoBbox, out: &mut Vec<BridgeSpec>) {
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
        let subtype = read_string(batch.column_by_name("subtype"), row).unwrap_or_default();
        let class = read_string(batch.column_by_name("class"), row).unwrap_or_default();
        if subtype != "bridge" && class != "bridge" {
            continue;
        }
        let Some(wkb) = read_binary(col_geom, row) else {
            continue;
        };
        let Ok(polys) = parse_wkb_polygons(wkb) else {
            continue;
        };
        let id = read_string(Some(col_id), row).unwrap_or_else(|| format!("infra_{row}"));
        for poly in polys {
            if let Some(spec) = bridge_from_polygon(&id, &poly, target_bbox) {
                out.push(spec);
            }
        }
    }
}

fn bridge_from_polygon(
    id: &str,
    poly: &earth3d_core::FootprintPolygon,
    target_bbox: GeoBbox,
) -> Option<BridgeSpec> {
    let b = poly.bbox()?;
    if !b.intersects(&target_bbox) || poly.exterior.len() < 3 {
        return None;
    }
    let (p0, p1, span_m, deck_width) = extract_pca_span(&poly.exterior)?;
    if span_m < 120.0 {
        return None;
    }
    Some(BridgeSpec {
        id: format!("ov-bridge-{id}"),
        name: "Viaduct Bridge".to_string(),
        style: BridgeStyle::Beam,
        material: BridgeMaterial::Concrete,
        centerline: vec![p0, p1],
        tower_coords: Vec::new(),
        anchorage_coords: Vec::new(),
        deck_width_m: deck_width,
        deck_thickness_m: 2.8,
        deck_clearance_m: 13.5,
        approach_elev_m: 8.5,
        deck_levels: 1,
        deck_layer: 0,
        lower_decks: Vec::new(),
        carried_way_ids: Vec::new(),
        has_central_promenade: false,
        cable_count: 0,
        tower_fractions: Vec::new(),
        tower_height_m: 0.0,
        tower_width_m: 0.0,
        cable_sag_m: 0.0,
        ground_profile_m: Vec::new(),
        slab: None,
    })
}

fn extract_pca_span(ring: &[LonLat]) -> Option<(LonLat, LonLat, f64, f32)> {
    let n = ring.len() as f64;
    let c_lon = ring.iter().map(|p| p.lon).sum::<f64>() / n;
    let c_lat = ring.iter().map(|p| p.lat).sum::<f64>() / n;
    let m_lon = 111_320.0 * c_lat.to_radians().cos().abs().max(0.1);
    let m_lat = 110_574.0;
    let (mut cxx, mut cxy, mut cyy) = (0.0_f64, 0.0_f64, 0.0_f64);
    for p in ring {
        let x = (p.lon - c_lon) * m_lon;
        let y = (p.lat - c_lat) * m_lat;
        cxx += x * x;
        cxy += x * y;
        cyy += y * y;
    }
    let theta = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
    let (ux, uy) = (theta.cos(), theta.sin());
    let (mut min_u, mut max_u) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_v, mut max_v) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in ring {
        let x = (p.lon - c_lon) * m_lon;
        let y = (p.lat - c_lat) * m_lat;
        let u = x * ux + y * uy;
        let v = -x * uy + y * ux;
        min_u = min_u.min(u);
        max_u = max_u.max(u);
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    let span = max_u - min_u;
    let width = ((max_v - min_v) * 0.85).clamp(10.0, 28.0) as f32;
    let p0 = LonLat {
        lon: c_lon + (ux * min_u) / m_lon,
        lat: c_lat + (uy * min_u) / m_lat,
    };
    let p1 = LonLat {
        lon: c_lon + (ux * max_u) / m_lon,
        lat: c_lat + (uy * max_u) / m_lat,
    };
    Some((p0, p1, span, width))
}
