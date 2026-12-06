//! External TU Delft `roofer` CLI orchestrator for Tier 2 LiDAR LoD2.2 roof reconstruction.

use std::path::Path;
use std::process::Command;

use earth3d_core::BuildingRecord;
use earth3d_ingest::read_cityjson_file;

use crate::error::GeomError;

/// Runs external `roofer` CLI against a footprint vector file and LAS/LAZ point cloud.
///
/// # Errors
///
/// Returns [`GeomError::RooferUnavailable`] if `roofer` is not installed on `PATH`, or
/// [`GeomError::RooferFailed`] if execution exits with a non-zero status.
pub fn run_roofer_tile(
    footprints_path: &Path,
    lidar_path: &Path,
    out_city_jsonl: &Path,
) -> Result<Vec<BuildingRecord>, GeomError> {
    let status = Command::new("roofer")
        .arg(footprints_path)
        .arg(lidar_path)
        .arg(out_city_jsonl)
        .output()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                GeomError::RooferUnavailable
            } else {
                GeomError::Io {
                    path: out_city_jsonl.to_path_buf(),
                    source: err,
                }
            }
        })?;

    if !status.status.success() {
        return Err(GeomError::RooferFailed {
            code: status.status.code().unwrap_or(-1),
            stderr: String::from_utf8_lossy(&status.stderr).to_string(),
        });
    }
    Ok(read_cityjson_file(out_city_jsonl)?)
}
