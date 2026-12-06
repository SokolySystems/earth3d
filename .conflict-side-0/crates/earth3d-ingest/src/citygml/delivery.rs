//! Spatial Delivery Area selector for streaming individual NYC CityGML `.gml` files over HTTP Range.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use earth3d_core::{GeoBbox, ny_long_island_ft_to_wgs84};
use zip::ZipArchive;

use crate::error::IngestError;
use crate::http_cache::{HttpCache, HttpRangeStream};

/// Returns cached local `.gml` paths covering `bbox` from `zip_url` via HTTP Range requests.
pub(super) fn fetch_matching_da_gmls(
    cache: &HttpCache,
    zip_url: &str,
    bbox: GeoBbox,
) -> Result<Vec<PathBuf>, IngestError> {
    let stream = cache.open_range_reader(zip_url, None)?.into_stream();
    let mut archive: ZipArchive<HttpRangeStream> =
        ZipArchive::new(stream).map_err(|err| IngestError::CityGml(format!("ZIP open: {err}")))?;

    let dbf = read_zip_entry_bytes(&mut archive, "DeliveryArea.dbf")?;
    let shp = read_zip_entry_bytes(&mut archive, "DeliveryArea.shp")?;
    let da_ids = matching_delivery_areas(&dbf, &shp, bbox)?;

    let mut gml_paths = Vec::with_capacity(da_ids.len());
    for da_id in da_ids {
        let out_path = cache.root().join(format!("nyc_DA{da_id}.gml"));
        if !out_path.is_file() {
            let member = format!("DA_WISE_GMLs/DA{da_id}_3D_Buildings_Merged.gml");
            let mut entry = archive.by_name(&member).map_err(|err| {
                IngestError::CityGml(format!("missing CityGML member {member}: {err}"))
            })?;
            let part = out_path.with_extension("gml.part");
            let mut file = fs::File::create(&part).map_err(|source| IngestError::Io {
                path: part.clone(),
                source,
            })?;
            std::io::copy(&mut entry, &mut file).map_err(|source| IngestError::Io {
                path: part.clone(),
                source,
            })?;
            fs::rename(&part, &out_path).map_err(|source| IngestError::Io {
                path: out_path.clone(),
                source,
            })?;
        }
        gml_paths.push(out_path);
    }
    Ok(gml_paths)
}

fn read_zip_entry_bytes<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
) -> Result<Vec<u8>, IngestError> {
    let mut entry = archive
        .by_name(name)
        .map_err(|err| IngestError::CityGml(format!("ZIP entry {name}: {err}")))?;
    let mut buf = Vec::new();
    entry
        .read_to_end(&mut buf)
        .map_err(|err| IngestError::CityGml(format!("ZIP read {name}: {err}")))?;
    Ok(buf)
}

fn matching_delivery_areas(
    dbf: &[u8],
    shp: &[u8],
    target: GeoBbox,
) -> Result<Vec<String>, IngestError> {
    let nrec = usize::try_from(read_u32_le(dbf, 4)?).unwrap_or(0);
    let hdr_len = usize::from(read_u16_le(dbf, 8)?);
    let rec_len = usize::from(read_u16_le(dbf, 10)?);
    let (da_offset, da_len) = find_dbf_field(dbf, "DELIVERY_A")?;

    let mut pos = 100_usize;
    let mut out = Vec::new();
    for idx in 0..nrec {
        let Some(content_words) = shp
            .get(pos.wrapping_add(4)..pos.wrapping_add(8))
            .and_then(|s| <[u8; 4]>::try_from(s).ok())
            .map(u32::from_be_bytes)
        else {
            break;
        };
        let xmin = read_f64_le(shp, pos.wrapping_add(12))?;
        let ymin = read_f64_le(shp, pos.wrapping_add(20))?;
        let xmax = read_f64_le(shp, pos.wrapping_add(28))?;
        let ymax = read_f64_le(shp, pos.wrapping_add(36))?;
        pos = pos.wrapping_add(8).wrapping_add(
            usize::try_from(content_words)
                .unwrap_or(0)
                .saturating_mul(2),
        );

        let row_off = hdr_len
            .wrapping_add(idx.wrapping_mul(rec_len))
            .wrapping_add(1);
        let Some(raw_id) = dbf.get(
            row_off.wrapping_add(da_offset)..row_off.wrapping_add(da_offset).wrapping_add(da_len),
        ) else {
            continue;
        };
        let da_id = String::from_utf8_lossy(raw_id).trim().to_string();
        if da_id.is_empty() {
            continue;
        }
        if let Some(da_bbox) = ft_bbox_to_wgs84(xmin, ymin, xmax, ymax)
            && da_bbox.intersects(&target)
        {
            out.push(da_id);
        }
    }
    Ok(out)
}

fn find_dbf_field(dbf: &[u8], name: &str) -> Result<(usize, usize), IngestError> {
    let mut off = 32_usize;
    let mut col_off = 0_usize;
    while let Some(&marker) = dbf.get(off)
        && marker != 0x0D
    {
        let raw_name = dbf
            .get(off..off.wrapping_add(11))
            .ok_or_else(|| IngestError::CityGml("truncated DBF field descriptor".to_string()))?;
        let end = raw_name.iter().position(|&b| b == 0).unwrap_or(11);
        let field_name = String::from_utf8_lossy(raw_name.get(..end).unwrap_or(raw_name));
        let flen = usize::from(dbf.get(off.wrapping_add(16)).copied().unwrap_or(0));
        if field_name == name {
            return Ok((col_off, flen));
        }
        col_off = col_off.wrapping_add(flen);
        off = off.wrapping_add(32);
    }
    Err(IngestError::CityGml(format!(
        "DBF column {name} not found in DeliveryArea.dbf"
    )))
}

fn ft_bbox_to_wgs84(xmin: f64, ymin: f64, xmax: f64, ymax: f64) -> Option<GeoBbox> {
    let corners = [
        ny_long_island_ft_to_wgs84(xmin, ymin),
        ny_long_island_ft_to_wgs84(xmax, ymin),
        ny_long_island_ft_to_wgs84(xmax, ymax),
        ny_long_island_ft_to_wgs84(xmin, ymax),
    ];
    let mut min_lon = f64::INFINITY;
    let mut min_lat = f64::INFINITY;
    let mut max_lon = f64::NEG_INFINITY;
    let mut max_lat = f64::NEG_INFINITY;
    for (lon, lat) in corners {
        min_lon = min_lon.min(lon);
        min_lat = min_lat.min(lat);
        max_lon = max_lon.max(lon);
        max_lat = max_lat.max(lat);
    }
    GeoBbox::new(min_lon, min_lat, max_lon, max_lat)
}

fn read_u16_le(buf: &[u8], off: usize) -> Result<u16, IngestError> {
    let slice = buf
        .get(off..off.wrapping_add(2))
        .ok_or_else(|| IngestError::CityGml("truncated DBF u16".to_string()))?;
    <[u8; 2]>::try_from(slice)
        .map(u16::from_le_bytes)
        .map_err(|_| IngestError::CityGml("DBF u16 error".to_string()))
}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, IngestError> {
    let slice = buf
        .get(off..off.wrapping_add(4))
        .ok_or_else(|| IngestError::CityGml("truncated DBF u32".to_string()))?;
    <[u8; 4]>::try_from(slice)
        .map(u32::from_le_bytes)
        .map_err(|_| IngestError::CityGml("DBF u32 error".to_string()))
}

fn read_f64_le(buf: &[u8], off: usize) -> Result<f64, IngestError> {
    let slice = buf
        .get(off..off.wrapping_add(8))
        .ok_or_else(|| IngestError::CityGml("truncated SHP f64".to_string()))?;
    <[u8; 8]>::try_from(slice)
        .map(f64::from_le_bytes)
        .map_err(|_| IngestError::CityGml("SHP f64 error".to_string()))
}

/// Lists local cached paths that are ready for cleanup diagnostics (unused helper guard).
pub(super) fn _unused_path_ref(p: &Path) -> &Path {
    p
}
