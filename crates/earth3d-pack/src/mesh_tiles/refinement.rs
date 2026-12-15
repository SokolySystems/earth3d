//! Keep the skyline levels intact. A client can pin one complete finer zoom
//! when a dense block would monopolize its frame upload budget.

use super::*;
use earth3d_core::vector_layer::{DETAIL_ZOOM, SKYLINE_ENCODING, SKYLINE_ZOOM};
use std::collections::BTreeSet;

/// Hard per-tile limits at the finest zoom. Coarser levels retain full coverage.
#[derive(Clone, Copy, Debug)]
pub struct MeshTileBudget {
    /// Bytes transferred, including the street layer when present.
    pub gzip_bytes: usize,
    /// Inflated MLT bytes before geometry decoding.
    pub raw_bytes: usize,
    /// Triangles remaining after grid welding.
    pub triangles: usize,
    /// Inclusive refinement ceiling. A single complex building stays intact.
    pub max_zoom: u8,
}

impl Default for MeshTileBudget {
    fn default() -> Self {
        Self {
            gzip_bytes: 192 * 1024,
            raw_bytes: 1024 * 1024,
            // Three 16-byte vertices and three u32 indices per triangle
            // leave room for material and lighting data within a 4 MiB frame.
            triangles: 48_000,
            max_zoom: 17,
        }
    }
}

/// Append complete zooms until every finest tile fits the requested limits.
///
/// # Errors
///
/// Returns [`PackError`] on an invalid ceiling, unresolved oversize tile,
/// loss of a mesh during refinement, encoding or archive I/O failure.
pub fn build_mesh_archive_with_budget_blocking(
    buildings: &[BuildingRecord],
    lights: &[(LonLat, RoadClass)],
    bounds: GeoBbox,
    cfg: &MeshTilesConfig,
    budget: MeshTileBudget,
    out_path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    if !(cfg.zoom..=24).contains(&budget.max_zoom) {
        return Err(PackError::MeshZoom {
            start: cfg.zoom,
            ceiling: budget.max_zoom,
        });
    }
    write_archive_blocking(buildings, lights, bounds, cfg, Some(budget), out_path)
}

#[derive(Default)]
struct Pyramid {
    tiles: Vec<(TileId, Vec<u8>)>,
    ids: BTreeSet<u64>,
    owners: Option<ownership::Owners>,
}

impl Pyramid {
    fn append(
        &mut self,
        buildings: &[BuildingRecord],
        lights: &[(LonLat, RoadClass)],
        cfg: &MeshTilesConfig,
        detail: MeshDetail,
        budget: Option<MeshTileBudget>,
    ) -> Result<(Vec<earth3d_core::VectorLayerInfo>, bool), PackError> {
        let mut counts = BTreeMap::new();
        let mut ids = BTreeSet::new();
        if detail == MeshDetail::Skyline {
            self.owners = Some(ownership::Owners::default());
        }
        let mut encoded = encode_counted(
            buildings,
            cfg,
            detail,
            self.owners.as_mut(),
            |key, meshes| {
                if budget.is_some() {
                    ids.extend(meshes.iter().map(|m| m.0));
                    counts.insert(
                        key,
                        meshes.iter().map(|m| m.2.triangles.len()).sum::<usize>(),
                    );
                }
            },
        )?;
        if let Some(&id) = self.ids.difference(&ids).next() {
            return Err(PackError::MeshCoverage { zoom: cfg.zoom, id });
        }
        self.ids = ids;
        let layers = streets::append(&mut encoded, lights, cfg)?;
        let mut refine = false;
        for (key @ (zoom, x, y), raw) in encoded {
            let fail = |reason| PackError::MeshTile { x, y, reason };
            let coord = TileCoord::new(zoom, x, y).map_err(|e| fail(e.to_string()))?;
            let mut encoder = GzEncoder::new(Vec::new(), GzCompression::fast());
            encoder.write_all(&raw).map_err(|e| fail(e.to_string()))?;
            let data = encoder.finish().map_err(|e| fail(e.to_string()))?;
            if let Some(limit) = budget.filter(|_| zoom == cfg.zoom) {
                let triangles = counts.get(&key).copied().unwrap_or_default();
                if data.len() > limit.gzip_bytes
                    || raw.len() > limit.raw_bytes
                    || triangles > limit.triangles
                {
                    if zoom >= limit.max_zoom {
                        return Err(PackError::MeshBudget {
                            zoom,
                            x,
                            y,
                            gzip: data.len(),
                            raw: raw.len(),
                            triangles,
                            limit,
                        });
                    }
                    refine = true;
                }
            }
            self.tiles.push((TileId::from(coord), data));
        }
        Ok((layers, refine))
    }
}

pub(super) fn write_archive_blocking(
    buildings: &[BuildingRecord],
    lights: &[(LonLat, RoadClass)],
    bounds: GeoBbox,
    cfg: &MeshTilesConfig,
    budget: Option<MeshTileBudget>,
    out_path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    let mut pyramid = Pyramid::default();
    let (layers, mut refine) = pyramid.append(buildings, lights, cfg, MeshDetail::Full, budget)?;
    let mut level = cfg.clone();
    while refine {
        // A sparse child level would hide every unrefined block on clients
        // which select a single zoom for the whole region.
        level.zoom = level.zoom.wrapping_add(1);
        level.min_zoom = level.zoom;
        (_, refine) = pyramid.append(buildings, lights, &level, MeshDetail::Full, budget)?;
    }
    level.min_zoom = cfg.min_zoom.min(cfg.zoom);
    finish_blocking(pyramid, layers, bounds, &level, None, out_path)
}

/// Write an MLT archive with a z15 skyline and full z16 buildings. The two
/// resolutions share feature ownership so a renderer can replace a whole cell.
///
/// # Errors
///
/// Fails before publication if a level loses a building or exceeds its
/// per-tile limits. Also reports encoding, hashing and file errors.
pub fn build_skyline_archive_blocking(
    buildings: &[BuildingRecord],
    lights: &[(LonLat, RoadClass)],
    bounds: GeoBbox,
    cfg: &MeshTilesConfig,
    out_path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    let mut pyramid = Pyramid::default();
    let mut level = cfg.clone();
    level.zoom = SKYLINE_ZOOM;
    level.min_zoom = SKYLINE_ZOOM;
    let parent = MeshTileBudget {
        max_zoom: SKYLINE_ZOOM,
        triangles: 72_000,
        gzip_bytes: earth3d_core::vector_layer::SKYLINE_MAX_BYTES,
        ..MeshTileBudget::default()
    };
    let (layers, _) =
        pyramid.append(buildings, lights, &level, MeshDetail::Skyline, Some(parent))?;
    if let Some(id) = (1..=buildings.len() as u64).find(|id| !pyramid.ids.contains(id)) {
        return Err(PackError::MeshCoverage {
            zoom: SKYLINE_ZOOM,
            id,
        });
    }
    level.zoom = DETAIL_ZOOM;
    level.min_zoom = DETAIL_ZOOM;
    let child = MeshTileBudget {
        max_zoom: DETAIL_ZOOM,
        ..MeshTileBudget::default()
    };
    pyramid.append(buildings, lights, &level, MeshDetail::Full, Some(child))?;
    level.min_zoom = SKYLINE_ZOOM;
    finish_blocking(
        pyramid,
        layers,
        bounds,
        &level,
        Some(SKYLINE_ENCODING),
        out_path,
    )
}

fn finish_blocking(
    mut pyramid: Pyramid,
    mut layers: Vec<earth3d_core::VectorLayerInfo>,
    bounds: GeoBbox,
    cfg: &MeshTilesConfig,
    encoding: Option<&'static str>,
    out_path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    for layer in &mut layers {
        layer.maxzoom = cfg.zoom;
    }
    pyramid.tiles.sort_by_key(|(id, _)| id.value());
    let document = ArchiveDocument {
        title: &cfg.title,
        attribution: &cfg.attribution,
        format: "mlt",
        encoding,
        // The archive format predates MLT and has no code for it.
        tile_type: pmtiles::TileType::Unknown,
        min_zoom: cfg.min_zoom,
        max_zoom: cfg.zoom,
    };
    write_archive(&pyramid.tiles, layers, bounds, &document, out_path)
}

#[cfg(test)]
mod tests;
