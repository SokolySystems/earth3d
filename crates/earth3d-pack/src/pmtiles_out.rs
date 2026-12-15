//! Hilbert-ordered `PMTiles` v3 compiler for regional vector archives: extrudable buildings
//! plus the road, water, bridge, tunnel and tree layers of the same build.

mod buildings;
mod overlays;
mod project;
mod schema;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use earth3d_core::{BuildingRecord, GeoBbox, LonLat, RoadClass, VectorLayerInfo};
use flate2::Compression as GzCompression;
use flate2::write::GzEncoder;
use pmtiles::{Compression, PmTilesWriter, TileCoord, TileId, TileType};
use rayon::prelude::*;

use crate::error::PackError;
use crate::hash::hash_file_sha256;
use crate::mvt::{MvtLayerInput, encode_tile};
use buildings::{ProjectedBuilding, project_building, zoom_min_height};
use overlays::{OverlayFeature, project_overlays};
use project::CLIP_BUFFER;
use schema::{BUILDINGS_LAYER, OverlayLayer, buildings_info, overlay_info, tilejson_vector_layers};

pub(crate) use overlays::{STREET_MIN_ZOOM, tag};
pub use overlays::{TunnelWay, VectorOverlays};
pub(crate) use project::owned_point;
pub(crate) const VECTOR_EXTENT: u32 = project::TILE_EXTENT as u32;

pub(crate) fn street_layer(zooms: (u8, u8), count: usize) -> VectorLayerInfo {
    overlay_info(OverlayLayer::StreetLights, zooms, count)
}

/// Configuration for compiling a `PMTiles` v3 building archive.
#[derive(Clone, Debug)]
pub struct PmtilesBuildConfig {
    /// Minimum zoom level (e.g. `10`).
    pub min_zoom: u8,
    /// Maximum zoom level (e.g. `15`).
    pub max_zoom: u8,
    /// Archive title stored in TileJSON metadata.
    pub title: String,
    /// Attribution string stored in TileJSON metadata.
    pub attribution: String,
}

impl Default for PmtilesBuildConfig {
    fn default() -> Self {
        Self {
            min_zoom: 10,
            max_zoom: 15,
            title: "earth3d Open 3D Buildings".to_string(),
            attribution:
                "© Overture Maps Foundation, © OpenStreetMap contributors, NYC Open Data, USGS"
                    .to_string(),
        }
    }
}

/// Output metrics of a compiled `PMTiles` archive.
#[derive(Clone, Debug)]
pub struct PmtilesBuildStats {
    /// Number of non-empty MVT tiles written.
    pub tile_count: usize,
    /// Final `.pmtiles` file size in bytes.
    pub size_bytes: u64,
    /// Lowercase SHA-256 hex digest of the `.pmtiles` archive.
    pub sha256_hex: String,
    /// Layers the archive carries, as also written to its metadata.
    pub vector_layers: Vec<VectorLayerInfo>,
}

/// Feature indices falling in one tile.
#[derive(Default)]
struct TileBin {
    buildings: Vec<usize>,
    overlays: Vec<usize>,
}

type EncodedTiles = Vec<(TileId, Vec<u8>)>;

/// Compiles `buildings` into a Hilbert-ordered, gzip-compressed `PMTiles` v3 archive at `out_path`.
///
/// # Errors
///
/// Returns [`PackError`] if tile encoding, writing, or hashing fails.
pub fn build_pmtiles_archive(
    buildings: &[BuildingRecord],
    bounds: GeoBbox,
    cfg: &PmtilesBuildConfig,
    out_path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    build_pmtiles_archive_layers(buildings, &VectorOverlays::default(), bounds, cfg, out_path)
}

/// Compiles `buildings` and the overlay layers of the same region into one `PMTiles` v3
/// archive at `out_path`; layers without features are left out of the tiles and the metadata.
///
/// # Errors
///
/// Returns [`PackError`] if tile encoding, writing, or hashing fails.
pub fn build_pmtiles_archive_layers(
    buildings: &[BuildingRecord],
    overlays: &VectorOverlays<'_>,
    bounds: GeoBbox,
    cfg: &PmtilesBuildConfig,
    out_path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    build_pmtiles_archive_with_lights(buildings, overlays, &[], bounds, cfg, out_path)
}

/// Includes inferred curb lights in a visual point layer independent of surveyed roads.
///
/// # Errors
///
/// Returns [`PackError`] on archive encoding, writing or hashing failure.
pub fn build_pmtiles_archive_with_lights(
    buildings: &[BuildingRecord],
    overlays: &VectorOverlays<'_>,
    lights: &[(LonLat, RoadClass)],
    bounds: GeoBbox,
    cfg: &PmtilesBuildConfig,
    out_path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    let (tiles, vector_layers) = encode_region_tiles(buildings, overlays, lights, bounds, cfg)?;
    let document = ArchiveDocument {
        title: &cfg.title,
        attribution: &cfg.attribution,
        format: "pbf",
        encoding: None,
        tile_type: TileType::Mvt,
        min_zoom: cfg.min_zoom,
        max_zoom: cfg.max_zoom,
    };
    write_archive(&tiles, vector_layers, bounds, &document, out_path)
}

/// Gzipped MVT tiles in archive order, with the description of the layers they carry.
///
/// Overlay features are written only to tiles touching `bounds`: a sea or river polygon
/// reaches far beyond the region and would otherwise spawn tiles across its whole extent.
fn encode_region_tiles(
    buildings: &[BuildingRecord],
    overlays: &VectorOverlays<'_>,
    lights: &[(LonLat, RoadClass)],
    bounds: GeoBbox,
    cfg: &PmtilesBuildConfig,
) -> Result<(EncodedTiles, Vec<VectorLayerInfo>), PackError> {
    let region = project::MercBox::of_bounds(bounds);
    let projected: Vec<ProjectedBuilding<'_>> = buildings
        .iter()
        .enumerate()
        .filter_map(|(i, b)| project_building(b, (i as u64).wrapping_add(1)))
        .collect();
    let features = project_overlays(overlays, lights, cfg.max_zoom);

    let mut tile_bins: BTreeMap<(u8, u32, u32), TileBin> = BTreeMap::new();
    for zoom in cfg.min_zoom..=cfg.max_zoom {
        let min_h = zoom_min_height(zoom, cfg.max_zoom);
        let region_tiles = region.and_then(|r| r.covered_tiles(zoom, 0.0));
        let mut bin = |range: Option<(u32, u32, u32, u32)>, visit: &mut dyn FnMut(&mut TileBin)| {
            let Some((x0, y0, x1, y1)) = range else {
                return;
            };
            for tx in x0..=x1 {
                for ty in y0..=y1 {
                    visit(tile_bins.entry((zoom, tx, ty)).or_default());
                }
            }
        };
        for (idx, pb) in projected.iter().enumerate() {
            if pb.rec.height_m >= min_h {
                let range = pb.bbox.covered_tiles(zoom, CLIP_BUFFER);
                bin(range, &mut |b| b.buildings.push(idx));
            }
        }
        for (idx, feature) in features.iter().enumerate() {
            if !feature.visible_at(zoom) {
                continue;
            }
            let range = feature
                .bbox
                .covered_tiles(zoom, CLIP_BUFFER)
                .zip(region_tiles)
                .and_then(|(f, r)| {
                    let (x0, y0, x1, y1) = (f.0.max(r.0), f.1.max(r.1), f.2.min(r.2), f.3.min(r.3));
                    (x0 <= x1 && y0 <= y1).then_some((x0, y0, x1, y1))
                });
            bin(range, &mut |b| b.overlays.push(idx));
        }
    }

    let bin_vec: Vec<((u8, u32, u32), TileBin)> = tile_bins.into_iter().collect();
    let mut encoded_tiles: EncodedTiles = bin_vec
        .par_iter()
        .filter_map(|(tile, bin)| {
            let raw = encode_single_tile(*tile, bin, &projected, &features)?;
            Some((*tile, raw))
        })
        .map(|(key @ (zoom, x, y), raw)| {
            let coord =
                TileCoord::new(zoom, x, y).map_err(|_| PackError::Coordinate { zoom, x, y })?;
            Ok((TileId::from(coord), gzip_tile(key, &raw)?))
        })
        .collect::<Result<_, PackError>>()?;
    encoded_tiles.sort_by_key(|(tid, _)| *tid);

    let layers = layer_infos(projected.len(), &features, cfg);
    Ok((encoded_tiles, layers))
}

/// Descriptions of the layers that have features, `buildings` first.
fn layer_infos(
    building_count: usize,
    features: &[OverlayFeature],
    cfg: &PmtilesBuildConfig,
) -> Vec<VectorLayerInfo> {
    let mut layers = vec![buildings_info((cfg.min_zoom, cfg.max_zoom), building_count)];
    for layer in OverlayLayer::ALL {
        let of_layer = || features.iter().filter(|f| f.layer == layer);
        let Some(minzoom) = of_layer().map(|f| f.min_zoom).min() else {
            continue;
        };
        let zooms = (minzoom.max(cfg.min_zoom), cfg.max_zoom);
        layers.push(overlay_info(layer, zooms, of_layer().count()));
    }
    layers
}

fn encode_single_tile(
    tile: (u8, u32, u32),
    bin: &TileBin,
    projected: &[ProjectedBuilding<'_>],
    features: &[OverlayFeature],
) -> Option<Vec<u8>> {
    let extent = VECTOR_EXTENT;
    let mut layers = vec![MvtLayerInput {
        name: BUILDINGS_LAYER.to_string(),
        extent,
        features: bin
            .buildings
            .iter()
            .filter_map(|&idx| projected.get(idx)?.encode_for_tile(tile))
            .collect(),
    }];
    for layer in OverlayLayer::ALL {
        layers.push(MvtLayerInput {
            name: layer.name().to_string(),
            extent,
            features: bin
                .overlays
                .iter()
                .filter_map(|&idx| features.get(idx))
                .filter(|f| f.layer == layer)
                .filter_map(|f| f.encode_for_tile(tile))
                .collect(),
        });
    }
    let raw_mvt = encode_tile(&layers);
    (!raw_mvt.is_empty()).then_some(raw_mvt)
}

// Gzip is the unit of a range read. Choose per tile so a denser archive
// cannot push a sparse tile over its mounted client's byte limit.
pub(crate) fn gzip_tile((zoom, x, y): (u8, u32, u32), raw: &[u8]) -> Result<Vec<u8>, PackError> {
    let encode = |level| -> std::io::Result<Vec<u8>> {
        let mut encoder = GzEncoder::new(Vec::new(), level);
        encoder.write_all(raw)?;
        encoder.finish()
    };
    let fail = |source| PackError::TileCompression { zoom, x, y, source };
    let fast = encode(GzCompression::fast()).map_err(fail)?;
    let dense = encode(GzCompression::new(5)).map_err(fail)?;
    Ok(if dense.len() < fast.len() {
        dense
    } else {
        fast
    })
}

/// What an archive says about itself and its tiles.
pub(crate) struct ArchiveDocument<'a> {
    pub title: &'a str,
    pub attribution: &'a str,
    /// The tile format named in the metadata.
    pub format: &'static str,
    pub encoding: Option<&'static str>,
    pub tile_type: TileType,
    pub min_zoom: u8,
    pub max_zoom: u8,
}

fn tile_levels(tiles: &[(TileId, Vec<u8>)]) -> Vec<earth3d_core::vector_layer::TileLevelStats> {
    use earth3d_core::vector_layer::TileLevelStats;
    // The coordinates are still exact here, including edge owners of
    // complete buildings whose centres lie outside the selection.
    let mut levels = BTreeMap::new();
    for (id, bytes) in tiles {
        let t = TileCoord::from(*id);
        let level = levels.entry(t.z()).or_insert(TileLevelStats {
            zoom: t.z(),
            min_x: t.x(),
            min_y: t.y(),
            max_x: t.x(),
            max_y: t.y(),
            max_tile_bytes: 0,
        });
        level.min_x = level.min_x.min(t.x());
        level.max_x = level.max_x.max(t.x());
        level.min_y = level.min_y.min(t.y());
        level.max_y = level.max_y.max(t.y());
        level.max_tile_bytes = level.max_tile_bytes.max(bytes.len() as u64);
    }
    levels.into_values().collect()
}

fn archive_profile(
    tiles: &[(TileId, Vec<u8>)],
    cfg: &ArchiveDocument<'_>,
) -> serde_json::Map<String, serde_json::Value> {
    // The signed archive digest covers these hints. Readers can rule out
    // oversized tiles without walking all the leaf directories on startup.
    let levels = tile_levels(tiles);
    let max_bytes = levels
        .iter()
        .map(|level| level.max_tile_bytes)
        .max()
        .unwrap_or(0);
    let mut profile = serde_json::Map::new();
    profile.insert("max_tile_bytes".into(), max_bytes.into());
    if !levels.is_empty() {
        profile.insert("tile_levels".into(), serde_json::json!(levels));
    }
    if cfg.format == "mlt" {
        profile.insert("mlt_layer_tag".into(), 2.into());
    }
    if let Some(encoding) = cfg.encoding {
        profile.insert("encoding".into(), encoding.into());
    }
    profile
}

/// Writes prepared `tiles`, in archive order, as a `PMTiles` v3 file at `out_path`.
pub(crate) fn write_archive(
    tiles: &[(TileId, Vec<u8>)],
    vector_layers: Vec<VectorLayerInfo>,
    bounds: GeoBbox,
    cfg: &ArchiveDocument<'_>,
    out_path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|source| PackError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let part_path = out_path.with_extension("pmtiles.part");
    let file = File::create(&part_path).map_err(|source| PackError::Io {
        path: part_path.clone(),
        source,
    })?;
    let center = bounds.center();
    let center_zoom = cfg.min_zoom.midpoint(cfg.max_zoom);
    let metadata = serde_json::json!({
        "earth3d": archive_profile(tiles,cfg),
        "name": cfg.title,
        "attribution": cfg.attribution,
        "format": cfg.format,
        "vector_layers": tilejson_vector_layers(&vector_layers),
    });
    let mut writer = PmTilesWriter::new(cfg.tile_type)
        .internal_compression(Compression::Gzip)
        .tile_compression(match cfg.tile_type {
            TileType::Png | TileType::Jpeg => Compression::None,
            _ => Compression::Gzip,
        })
        .min_zoom(cfg.min_zoom)
        .max_zoom(cfg.max_zoom)
        .bounds(
            bounds.min_lon,
            bounds.min_lat,
            bounds.max_lon,
            bounds.max_lat,
        )
        .center(center.lon, center.lat)
        .center_zoom(center_zoom)
        .metadata(&metadata.to_string())
        .create(file)
        .map_err(|err| PackError::Pmtiles {
            path: part_path.clone(),
            reason: err.to_string(),
        })?;
    for (tid, payload) in tiles {
        writer
            .add_raw_tile(TileCoord::from(*tid), payload)
            .map_err(|err| PackError::Pmtiles {
                path: part_path.clone(),
                reason: err.to_string(),
            })?;
    }
    writer.finalize().map_err(|err| PackError::Pmtiles {
        path: part_path.clone(),
        reason: err.to_string(),
    })?;
    fs::rename(&part_path, out_path).map_err(|source| PackError::Io {
        path: out_path.to_path_buf(),
        source,
    })?;
    let (size_bytes, sha256_hex) = hash_file_sha256(out_path)?;
    Ok(PmtilesBuildStats {
        tile_count: tiles.len(),
        size_bytes,
        sha256_hex,
        vector_layers,
    })
}

#[cfg(test)]
pub(crate) mod tests;
