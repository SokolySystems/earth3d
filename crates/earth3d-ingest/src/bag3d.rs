//! 3DBAG (Netherlands) LoD2 buildings: tile discovery from the official index, checksummed
//! download through [`HttpCache`], in-process gunzip, and CityJSON decoding.

mod error;
mod flatbuf;
mod index;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::io::Read;

use earth3d_core::{BuildingRecord, Crs, GeoBbox, SourceProvenance};
use rayon::prelude::*;
use sha2::{Digest, Sha256};

pub use self::error::Bag3dError;
use self::index::{RdRect, TileEntry, parse_tile_index, select_tiles};
use crate::cityjson::read_cityjson_str;
use crate::error::IngestError;
use crate::http_cache::HttpCache;

/// Pinned 3DBAG release index; pinning keeps cached tiles and checksums consistent.
pub const BAG3D_TILE_INDEX_URL: &str = "https://data.3dbag.nl/v20250903/tile_index.fgb";

const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];
const LICENSE: &str = "CC BY 4.0";
const RD_EPSG: u32 = 28992;
/// Upper bound on one inflated tile; real tiles are about 10 MB.
const MAX_TILE_BYTES: u64 = 1 << 30;

/// Fetches 3DBAG LoD2 buildings intersecting `bbox` using the pinned [`BAG3D_TILE_INDEX_URL`].
///
/// # Errors
///
/// [`Bag3dError::NoTiles`] when `bbox` is outside 3DBAG coverage, [`Bag3dError::Checksum`] when
/// a tile does not match the published sha256, and [`Bag3dError`] for download, index, gzip,
/// or CityJSON failures.
pub fn fetch_3dbag_buildings(
    cache: &HttpCache,
    bbox: GeoBbox,
) -> Result<(Vec<BuildingRecord>, SourceProvenance), Bag3dError> {
    fetch_3dbag_buildings_from_index(cache, BAG3D_TILE_INDEX_URL, bbox)
}

/// Like [`fetch_3dbag_buildings`] but with an explicit tile index URL (another release).
///
/// # Errors
///
/// Same as [`fetch_3dbag_buildings`].
pub fn fetch_3dbag_buildings_from_index(
    cache: &HttpCache,
    index_url: &str,
    bbox: GeoBbox,
) -> Result<(Vec<BuildingRecord>, SourceProvenance), Bag3dError> {
    let entries = parse_tile_index(&cache.get_bytes(index_url)?, index_url)?;
    let tiles = select_tiles(&entries, &bbox_to_rd(bbox));
    if tiles.is_empty() {
        return Err(Bag3dError::NoTiles { bbox });
    }
    let per_tile: Vec<Vec<BuildingRecord>> = tiles
        .par_iter()
        .map(|tile| load_tile(cache, tile))
        .collect::<Result<_, _>>()?;

    let mut seen = HashSet::new();
    let buildings: Vec<BuildingRecord> = per_tile
        .into_iter()
        .flatten()
        .filter(|rec| rec.footprint.bbox().is_some_and(|b| b.intersects(&bbox)))
        .filter(|rec| seen.insert(rec.id.clone()))
        .collect();

    let ids: Vec<&str> = tiles.iter().map(|t| t.tile_id.as_str()).collect();
    let provenance = SourceProvenance {
        source: "3dbag".to_string(),
        license: LICENSE.to_string(),
        reference: format!("3DBAG {}; tiles {}", release_of(index_url), ids.join(",")),
        feature_count: buildings.len(),
    };
    Ok((buildings, provenance))
}

/// Bounding rectangle, in RD metres, of the WGS84 `bbox` (corners and edge midpoints, so
/// the projection's curvature cannot hide a tile).
fn bbox_to_rd(bbox: GeoBbox) -> RdRect {
    let mut rect = RdRect {
        min_x: f64::INFINITY,
        min_y: f64::INFINITY,
        max_x: f64::NEG_INFINITY,
        max_y: f64::NEG_INFINITY,
    };
    let Ok(rd) = Crs::from_epsg(RD_EPSG) else {
        return rect;
    };
    let mid_lon = 0.5 * (bbox.min_lon + bbox.max_lon);
    let mid_lat = 0.5 * (bbox.min_lat + bbox.max_lat);
    for lon in [bbox.min_lon, mid_lon, bbox.max_lon] {
        for lat in [bbox.min_lat, mid_lat, bbox.max_lat] {
            if let Some((x, y)) = rd.from_lon_lat(lon, lat) {
                rect.min_x = rect.min_x.min(x);
                rect.max_x = rect.max_x.max(x);
                rect.min_y = rect.min_y.min(y);
                rect.max_y = rect.max_y.max(y);
            }
        }
    }
    rect
}

fn load_tile(cache: &HttpCache, tile: &TileEntry) -> Result<Vec<BuildingRecord>, Bag3dError> {
    let payload = cache.get_bytes(&tile.download_url)?;
    let context = format!("3DBAG tile {}", tile.tile_id);
    // The tile host labels `.gz` objects `Content-Encoding: gzip`, so the HTTP client usually
    // delivers already-inflated JSON, for which the published (gzip-file) digest cannot be
    // recomputed; integrity then rests on TLS and the JSON parse. Raw gzip is fully verified.
    if !payload.starts_with(&GZIP_MAGIC) {
        let text = String::from_utf8(payload).map_err(|err| IngestError::Json {
            context: context.clone(),
            reason: err.to_string(),
        })?;
        return Ok(read_cityjson_str(&text, &context)?);
    }
    let actual = hex(&Sha256::digest(&payload));
    if !actual.eq_ignore_ascii_case(&tile.sha256) {
        // The cache stores bytes before they are verified; drop the bad entry so a retry
        // downloads afresh instead of failing forever.
        std::fs::remove_file(cache_path(cache, &tile.download_url)).ok();
        return Err(Bag3dError::Checksum {
            tile_id: tile.tile_id.clone(),
            expected: tile.sha256.clone(),
            actual,
        });
    }
    let mut text = String::new();
    flate2::read::GzDecoder::new(payload.as_slice())
        .take(MAX_TILE_BYTES)
        .read_to_string(&mut text)
        .map_err(|source| Bag3dError::Gunzip {
            tile_id: tile.tile_id.clone(),
            source,
        })?;
    Ok(read_cityjson_str(&text, &context)?)
}

/// Mirrors [`HttpCache::get_bytes`]'s on-disk key so a failed verification can evict the entry.
fn cache_path(cache: &HttpCache, url: &str) -> std::path::PathBuf {
    cache
        .root()
        .join("http")
        .join(format!("{}.bin", hex(&Sha256::digest(url.as_bytes()))))
}

fn hex(digest: &[u8]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Release label such as `v20250903` taken from the index URL.
fn release_of(index_url: &str) -> &str {
    index_url
        .split('/')
        .find(|seg| {
            seg.strip_prefix('v')
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        })
        .unwrap_or("unversioned")
}
