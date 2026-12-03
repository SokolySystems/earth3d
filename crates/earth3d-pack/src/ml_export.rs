//! Structured ML / distillation semantic ground-truth JSONL exporter.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

use earth3d_core::{BuildingRecord, LonLat};
use serde::{Deserialize, Serialize};

use crate::error::PackError;
use crate::hash::hash_file_sha256;

/// One structured building ground-truth record for ML training or visual localization distillation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MlGroundTruthRow {
    /// Building identifier.
    pub building_id: String,
    /// Fidelity tier (`0..=3`).
    pub tier: u8,
    /// Semantic building class (`"skyscraper"`, `"residential"`, etc.).
    pub class: String,
    /// WGS84 bounding box `[min_lon, min_lat, max_lon, max_lat]`.
    pub bbox_wgs84: [f64; 4],
    /// Height above ground in meters.
    pub height_m: f32,
    /// Minimum height above ground in meters.
    pub min_height_m: f32,
    /// Terrain base elevation in meters.
    pub ground_elev_m: f32,
    /// Parametric roof shape tag.
    pub roof_shape: String,
    /// Roof height component in meters.
    pub roof_height_m: f32,
    /// Sampled or tagged roof albedo `[R, G, B]`.
    pub roof_rgb: [u8; 3],
    /// Deterministic PBR facade atlas style ID.
    pub facade_style_id: u16,
    /// Floor-to-floor height in meters.
    pub floor_height_m: f32,
    /// Estimated or explicit floor count.
    pub num_floors: Option<u16>,
    /// Footprint area in square meters.
    pub footprint_area_m2: f64,
    /// Oriented bounding box center `[lon_deg, lat_deg]`.
    pub obb_center_lonlat: [f64; 2],
    /// Oriented bounding box width in meters.
    pub obb_width_m: f64,
    /// Oriented bounding box length in meters.
    pub obb_length_m: f64,
    /// Oriented bounding box principal axis yaw in degrees clockwise from north.
    pub obb_yaw_deg: f64,
}

/// Exports `buildings` to a structured ML ground-truth JSONL file, returning `(row_count, size_bytes, sha256_hex)`.
///
/// # Errors
///
/// Returns [`PackError`] on I/O or JSON serialization failure.
pub fn export_ml_ground_truth(
    buildings: &[BuildingRecord],
    out_path: &Path,
) -> Result<(usize, u64, String), PackError> {
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|source| PackError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let part_path = out_path.with_extension("jsonl.part");
    let file = File::create(&part_path).map_err(|source| PackError::Io {
        path: part_path.clone(),
        source,
    })?;
    let mut writer = BufWriter::new(file);
    let mut count = 0_usize;

    for rec in buildings {
        let Some(row) = build_ml_row(rec) else {
            continue;
        };
        serde_json::to_writer(&mut writer, &row).map_err(|err| PackError::Json(err.to_string()))?;
        writer.write_all(b"\n").map_err(|source| PackError::Io {
            path: part_path.clone(),
            source,
        })?;
        count = count.wrapping_add(1);
    }
    writer.flush().map_err(|source| PackError::Io {
        path: part_path.clone(),
        source,
    })?;
    fs::rename(&part_path, out_path).map_err(|source| PackError::Io {
        path: out_path.to_path_buf(),
        source,
    })?;
    let (size_bytes, sha256_hex) = hash_file_sha256(out_path)?;
    Ok((count, size_bytes, sha256_hex))
}

fn build_ml_row(rec: &BuildingRecord) -> Option<MlGroundTruthRow> {
    let bbox = rec.footprint.bbox()?;
    let center = rec.footprint.centroid()?;
    let (obb_w, obb_l, obb_yaw) = compute_obb(&rec.footprint.exterior, center);
    Some(MlGroundTruthRow {
        building_id: rec.id.clone(),
        tier: rec.tier as u8,
        class: rec.class.as_tag().to_string(),
        bbox_wgs84: [bbox.min_lon, bbox.min_lat, bbox.max_lon, bbox.max_lat],
        height_m: rec.height_m,
        min_height_m: rec.min_height_m,
        ground_elev_m: rec.ground_elev_m,
        roof_shape: rec.roof_shape.as_tag().to_string(),
        roof_height_m: rec.roof_height_m,
        roof_rgb: rec.roof_rgb,
        facade_style_id: rec.facade_style_id,
        floor_height_m: rec.floor_height_m,
        num_floors: rec.num_floors,
        footprint_area_m2: rec.footprint.area_m2(),
        obb_center_lonlat: [center.lon, center.lat],
        obb_width_m: obb_w,
        obb_length_m: obb_l,
        obb_yaw_deg: obb_yaw,
    })
}

fn compute_obb(ring: &[LonLat], origin: LonLat) -> (f64, f64, f64) {
    let sx = 111_320.0 * origin.lat.to_radians().cos().abs().max(0.01);
    let sy = 110_574.0;
    let mut best_len_sq = 0.0_f64;
    let mut dir = (1.0_f64, 0.0_f64);
    for (idx, a) in ring.iter().enumerate() {
        let next = if idx.wrapping_add(1) == ring.len() {
            0
        } else {
            idx.wrapping_add(1)
        };
        let Some(b) = ring.get(next) else {
            continue;
        };
        let dx = (b.lon - a.lon) * sx;
        let dy = (b.lat - a.lat) * sy;
        let lsq = dx * dx + dy * dy;
        if lsq > best_len_sq {
            best_len_sq = lsq;
            let len = lsq.sqrt().max(1e-6);
            dir = (dx / len, dy / len);
        }
    }
    let perp = (-dir.1, dir.0);
    let (mut min_u, mut max_u, mut min_v, mut max_v) = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for pt in ring {
        let x = (pt.lon - origin.lon) * sx;
        let y = (pt.lat - origin.lat) * sy;
        let u = x * dir.0 + y * dir.1;
        let v = x * perp.0 + y * perp.1;
        min_u = min_u.min(u);
        max_u = max_u.max(u);
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    let len_u = (max_u - min_u).max(0.0);
    let len_v = (max_v - min_v).max(0.0);
    let yaw_deg = dir.0.atan2(dir.1).to_degrees().rem_euclid(360.0);
    if len_v <= len_u {
        (len_v, len_u, yaw_deg)
    } else {
        (len_u, len_v, (yaw_deg + 90.0).rem_euclid(360.0))
    }
}
