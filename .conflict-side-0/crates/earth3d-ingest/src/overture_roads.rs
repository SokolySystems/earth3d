//! Overture Maps `transportation/segment` GeoParquet reader producing ground-draped road and
//! rail centrelines.

mod continuity;
mod flagged;
mod rules;

use arrow_array::{Array, RecordBatch, StructArray};
use earth3d_core::{
    GeoBbox, LaneLayout, LonLat, RoadClass, RoadSegment, SourceProvenance, default_road_width_m,
    road::{densify_polyline, polyline_length_m, slice_polyline},
};
use parquet::arrow::arrow_reader::{ArrowReaderOptions, ParquetRecordBatchReaderBuilder};
use parquet::file::reader::{FileReader, SerializedFileReader};

use crate::error::IngestError;
use crate::http_cache::HttpCache;
use crate::osm_lanes::{LaneTagIndex, WayLanes, resolve_lanes};
use crate::overture::arrow_cols::{read_binary, read_string, read_struct_bbox};
use crate::overture::{
    build_projection_mask_for, intersecting_collection_assets, resolve_latest_release_catalog,
    select_intersecting_row_groups,
};
use crate::raster::TerrariumDemSampler;
use crate::wkb::parse_wkb_linestrings;
use flagged::{RowInfo, push_flagged};
use rules::{Piece, read_segment_rules};

pub use flagged::{FlaggedPortion, PortionKind};

/// Longest ribbon edge before re-sampling the DEM, so roads follow terrain between nodes.
const DRAPE_STEP_M: f64 = 12.0;
/// Apron (~200 m) kept past the requested bbox.
const APRON_DEG: f64 = 0.002;

/// Options controlling which segment portions are emitted and how they are painted.
#[derive(Clone, Copy, Debug, Default)]
pub struct RoadIngestOptions<'a> {
    /// Drop bridge-flagged portions (set when a dedicated 3D bridge layer is built).
    pub skip_bridges: bool,
    /// Lane tags of the source ways; without them every ribbon takes its class default.
    pub lane_tags: Option<&'a LaneTagIndex>,
}

/// Ground road ribbons plus the bridge / tunnel portions of the same segments.
#[derive(Clone, Debug, Default)]
pub struct OvertureSegments {
    /// Drawable ground centrelines (no tunnels, no underground levels).
    pub roads: Vec<RoadSegment>,
    /// Bridge- and tunnel-flagged portions (including underground rail).
    pub flagged: Vec<FlaggedPortion>,
}

/// Fetches Overture road and surface-rail segments intersecting `bbox`, minus tunnels and
/// underground levels, densified and draped on `dem` when provided.
///
/// # Errors
///
/// Returns [`IngestError`] if STAC discovery or GeoParquet Range reads fail.
pub fn fetch_overture_roads(
    cache: &HttpCache,
    stac_url: &str,
    bbox: GeoBbox,
    dem: Option<&TerrariumDemSampler>,
    opts: RoadIngestOptions<'_>,
) -> Result<(Vec<RoadSegment>, SourceProvenance), IngestError> {
    let (segments, prov) = fetch_overture_segments(cache, stac_url, bbox, dem, opts)?;
    Ok((segments.roads, prov))
}

/// Like [`fetch_overture_roads`], additionally returning bridge / tunnel portions with their
/// class, width, level and name, clipped to `bbox` plus a short apron.
///
/// # Errors
///
/// Returns [`IngestError`] if STAC discovery or GeoParquet Range reads fail.
pub fn fetch_overture_segments(
    cache: &HttpCache,
    stac_url: &str,
    bbox: GeoBbox,
    dem: Option<&TerrariumDemSampler>,
    opts: RoadIngestOptions<'_>,
) -> Result<(OvertureSegments, SourceProvenance), IngestError> {
    let release_href = resolve_latest_release_catalog(cache, stac_url)?;
    let release_base = release_href
        .strip_suffix("/catalog.json")
        .unwrap_or(&release_href);
    let col_url = format!("{release_base}/transportation/segment/collection.json");
    let assets = intersecting_collection_assets(cache, &col_url, bbox)?;

    let mut raw = OvertureSegments::default();
    for (href, size) in assets {
        read_segment_parquet(cache, &href, size, bbox, opts, &mut raw)?;
    }
    // Long features (rail lines, highways) run far past the region; keep a short apron so
    // streets do not stop exactly at the edge, and never drape far-away vertices.
    let apron = GeoBbox {
        min_lon: bbox.min_lon - APRON_DEG,
        min_lat: bbox.min_lat - APRON_DEG,
        max_lon: bbox.max_lon + APRON_DEG,
        max_lat: bbox.max_lat + APRON_DEG,
    };
    let in_apron = |p: LonLat| apron.contains_point(p.lon, p.lat);
    let mut out = OvertureSegments {
        roads: raw
            .roads
            .into_iter()
            .flat_map(|r| r.split_runs(in_apron))
            .collect(),
        flagged: raw
            .flagged
            .into_iter()
            .filter(|f| f.points.iter().any(|p| in_apron(*p)))
            .collect(),
    };
    if let Some(tags) = opts.lane_tags {
        continuity::inherit_lanes(&mut out.roads, tags);
    }
    if let Some(sampler) = dem {
        drape_on_dem(&mut out, sampler);
    }
    let prov = SourceProvenance {
        source: "overture-maps-transportation".to_string(),
        license: "ODbL-1.0".to_string(),
        reference: col_url,
        feature_count: out.roads.len(),
    };
    Ok((out, prov))
}

fn parquet_err(url: &str, err: impl ToString) -> IngestError {
    IngestError::Parquet {
        source_url: url.to_string(),
        reason: err.to_string(),
    }
}

fn read_segment_parquet(
    cache: &HttpCache,
    url: &str,
    known_size: Option<u64>,
    target_bbox: GeoBbox,
    opts: RoadIngestOptions<'_>,
    out: &mut OvertureSegments,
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
    const WANTED: &[&str] = &[
        "id",
        "names",
        "subtype",
        "class",
        "subclass",
        "road_flags",
        "rail_flags",
        "level_rules",
        "width_rules",
        "access_restrictions",
        "sources",
        "geometry",
        "bbox",
    ];
    let mask = build_projection_mask_for(builder.parquet_schema(), WANTED);
    let batch_reader = builder
        .with_row_groups(row_groups)
        .with_projection(mask)
        .with_batch_size(4096)
        .build()
        .map_err(|e| parquet_err(url, e))?;
    for batch_res in batch_reader {
        let batch = batch_res.map_err(|e| parquet_err(url, e))?;
        decode_segment_batch(&batch, target_bbox, opts, out);
    }
    Ok(())
}

fn decode_segment_batch(
    batch: &RecordBatch,
    target_bbox: GeoBbox,
    opts: RoadIngestOptions<'_>,
    out: &mut OvertureSegments,
) {
    let (Some(col_id), Some(col_geom)) =
        (batch.column_by_name("id"), batch.column_by_name("geometry"))
    else {
        return;
    };
    let col_bbox = batch
        .column_by_name("bbox")
        .and_then(|c| c.as_any().downcast_ref::<StructArray>());
    let col_names = batch
        .column_by_name("names")
        .and_then(|c| c.as_any().downcast_ref::<StructArray>());
    for row in 0..batch.num_rows() {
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
        let subtype = read_string(batch.column_by_name("subtype"), row).unwrap_or_default();
        let class_str = read_string(batch.column_by_name("class"), row);
        let subclass = read_string(batch.column_by_name("subclass"), row);
        let name = col_names
            .filter(|n| !n.is_null(row))
            .and_then(|n| read_string(n.column_by_name("primary"), row));
        let base_id = read_string(Some(col_id), row).unwrap_or_else(|| format!("segment_{row}"));
        let info = RowInfo {
            id: &base_id,
            name: name.as_deref(),
            subtype: &subtype,
            overture_class: class_str.as_deref(),
            default_width_m: default_road_width_m(
                &subtype,
                class_str.as_deref(),
                subclass.as_deref(),
            ),
        };
        let mut rules = read_segment_rules(batch, row);
        rules.bury_below_ground(|id| {
            opts.lane_tags
                .and_then(|tags| tags.get(id))
                .is_some_and(|way| !way.roofed)
        });
        if let Some(tags) = opts.lane_tags {
            // Roofing already cuts through the tunnel ranges; it must not split a painted run.
            rules.cut_where_ways_differ(|id| {
                tags.get(id).map(|way| WayLanes {
                    roofed: false,
                    name: None,
                    ..*way
                })
            });
        }
        for line in &lines {
            push_flagged(line, &info, &rules, opts.lane_tags, &mut out.flagged);
            push_ground_pieces(line, &info, &rules, opts, &mut out.roads);
        }
    }
}

fn push_ground_pieces(
    line: &[LonLat],
    info: &RowInfo<'_>,
    rules: &rules::SegmentRules,
    opts: RoadIngestOptions<'_>,
    out: &mut Vec<RoadSegment>,
) {
    let Some(class) = RoadClass::from_overture(info.subtype, info.overture_class) else {
        return;
    };
    for piece in rules.pieces(opts.skip_bridges) {
        let osm_way_id = rules.way_at(piece);
        let way = osm_way_id.and_then(|id| opts.lane_tags?.get(id));
        let resolved = resolve_lanes(
            way,
            class,
            rules.oneway_at(piece),
            rules.width_at(piece).map(|w| w as f32),
            info.default_width_m,
        );
        let attrs = PieceAttrs {
            class,
            width_m: resolved.width_m,
            is_oneway: resolved.is_oneway,
            lanes: resolved.lanes,
            level: way
                .map(|w| w.layer)
                .filter(|layer| *layer != 0)
                .unwrap_or(rules.level_at(piece).clamp(-100, 100) as i8),
            osm_way_id,
        };
        if let Some(seg) = make_piece(line, piece, &attrs, info.id, out.len()) {
            out.push(seg);
        }
    }
}

/// Per-piece attributes resolved from the segment rules and the source way's tags.
#[derive(Clone, Copy)]
struct PieceAttrs {
    class: RoadClass,
    width_m: f32,
    is_oneway: bool,
    lanes: LaneLayout,
    level: i8,
    osm_way_id: Option<i64>,
}

fn make_piece(
    line: &[LonLat],
    piece: Piece,
    attrs: &PieceAttrs,
    base_id: &str,
    serial: usize,
) -> Option<RoadSegment> {
    let whole = piece.t0 <= 0.0 && piece.t1 >= 1.0;
    let raw = if whole {
        line.to_vec()
    } else {
        slice_polyline(line, piece.t0, piece.t1)
    };
    let points = densify_polyline(&raw, DRAPE_STEP_M);
    if points.len() < 2 {
        return None;
    }
    let v_start_m = (piece.t0 * polyline_length_m(line)) as f32;
    Some(RoadSegment {
        id: if whole {
            base_id.to_string()
        } else {
            format!("{base_id}#{serial}")
        },
        class: attrs.class,
        width_m: attrs.width_m,
        v_start_m,
        is_bridge: piece.is_bridge,
        is_oneway: attrs.is_oneway,
        lanes: attrs.lanes,
        level: attrs.level,
        osm_way_id: attrs.osm_way_id,
        on_structure: false,
        half_width_m: Vec::new(),
        shared_edges: Vec::new(),
        points,
        elev_m: Vec::new(),
    })
}

fn drape_on_dem(segments: &mut OvertureSegments, dem: &TerrariumDemSampler) {
    let sample = |pts: &[LonLat]| -> Vec<f32> {
        pts.iter()
            .map(|p| dem.sample_elevation_m(p.lon, p.lat).unwrap_or(0.0))
            .collect()
    };
    for road in &mut segments.roads {
        road.elev_m = sample(&road.points);
    }
    for portion in &mut segments.flagged {
        portion.elev_m = sample(&portion.points);
    }
}

#[cfg(test)]
mod tests;
