//! Load a bounded resident ground set from the same verified handles as buildings.
//! A partially decoded pyramid never reaches the renderer.
use std::{io, sync::Arc};

use earth3d_core::{ArtifactKind, GeoBbox, ground::Window};
use earth3d_publish::library::{ArchiveProfile, OpenMap};
use pmtiles::{BackendResponse, PmTilesReader, PmtError, PmtResult, SyncBackend, TileCoord};
use sim_scenery::{CatalogScenery, ImageryRaster, SceneryError, TerrariumTile, TileId};

use super::{ReadBudget, Region};
mod route;

const TERRAIN: ArtifactKind = ArtifactKind::TerrainPmtiles;
const IMAGERY: ArtifactKind = ArtifactKind::ImageryPmtiles;
const PIXELS: u64 = 256 * 256;
// Both f32 heights and RGBA8 texels use four bytes in the resident catalog.
const TILE_BYTES: u64 = PIXELS * 4;

/// One shareable host catalog and its resident payload size, excluding GPU copies.
pub struct Ground {
    /// Terrain and imagery, both covering the signed region.
    pub scenery: Arc<CatalogScenery>,
    /// Decoded CPU elevation and image bytes, excluding allocator and map overhead.
    pub decoded_bytes: u64,
}

/// Errors while admitting, reading or decoding local raster archives.
#[derive(Debug, thiserror::Error)]
pub enum GroundError {
    /// A route selection is unavailable, corrupt or no longer trusted.
    #[error("checking route subscription")]
    Subscription(#[from] earth3d_publish::PublishError),
    /// A selected subscription changed between planning and opening.
    #[error("route subscription changed for {0}")]
    Changed(String),
    /// Missing paired sources, bad coordinates or inconsistent zoom levels.
    #[error("incomplete or unsupported ground coverage")]
    Coverage,
    /// The coarsest levels of both archives must fit together.
    #[error("ground requires at least {needed} decoded bytes, budget {limit}")]
    Capacity {
        /// Minimum combined decoded size.
        needed: u64,
        /// Host allowance.
        limit: u64,
    },
    /// The pinned archive was unreadable.
    #[error("reading ground archive: {0}")]
    Archive(#[from] PmtError),
    /// No tile or unsupported image profile.
    #[error("missing or invalid {kind:?} tile {tile:?}")]
    InvalidTile {
        /// Signed layer.
        kind: ArtifactKind,
        /// XYZ location.
        tile: TileId,
    },
    /// Image decompression failed.
    #[error("decoding ground tile {tile:?}: {source}")]
    Image {
        /// XYZ location.
        tile: TileId,
        /// Image codec error.
        source: image::ImageError,
    },
    /// FSGame rejected a catalog insertion.
    #[error("ground catalog: {0}")]
    Catalog(#[from] SceneryError),
}

struct Local<'a> {
    map: &'a OpenMap,
    budget: &'a ReadBudget,
    kind: ArtifactKind,
    size: u64,
}

impl SyncBackend for Local<'_> {
    fn read(&self, offset: u64, length: usize) -> PmtResult<BackendResponse> {
        let available = self
            .size
            .checked_sub(offset)
            .ok_or(PmtError::InvalidEntry)?;
        let length = available.min(length as u64);
        if length == 0 {
            return Ok(BackendResponse::new(Vec::new().into()));
        }
        if length > crate::transport::MAX_RANGE {
            return Err(PmtError::InvalidEntry);
        }
        let slot = pollster::block_on(self.budget.reserve(length as u32)).ok_or_else(|| {
            io::Error::other(format!("ground read exceeds budget: {length} bytes"))
        })?;
        let (bytes, _permit) = slot
            .read_blocking(|buf| self.map.read_range_blocking(self.kind, offset, buf))
            .map_err(io::Error::other)?;
        Ok(BackendResponse::new(bytes.into()))
    }
}

impl Region {
    /// Build the host catalog once on a blocking worker. Share it across views.
    /// Returns None for a buildings-only subscription. The decoded allowance
    /// covers complete pyramid levels, separately from transient archive reads.
    pub fn ground_blocking(
        &self,
        budget: &ReadBudget,
        decoded_limit: u64,
    ) -> Result<Option<Ground>, GroundError> {
        self.ground_with_runways_blocking(budget, decoded_limit, None)
    }

    /// Build the shared catalog with the host's runway grades applied before
    /// pinning any tiles. This populates host runway profiles without changing the signed archive.
    pub fn ground_with_runways_blocking(
        &self,
        budget: &ReadBudget,
        decoded_limit: u64,
        datum: Option<&sim_scenery::RunwayDatum>,
    ) -> Result<Option<Ground>, GroundError> {
        let profiles = [self.map.profile(TERRAIN), self.map.profile(IMAGERY)];
        if profiles == [None, None] {
            return Ok(None);
        }
        let [Some(dem), Some(ortho)] = profiles else {
            return Err(GroundError::Coverage);
        };
        let manifest = self.map.verified().manifest();
        let [w, s, e, n] = manifest.bounds;
        let bounds = GeoBbox::new(w, s, e, n).ok_or(GroundError::Coverage)?;
        let (layers, decoded_bytes) = plan(bounds, [dem, ortho], decoded_limit)?;
        let mut scenery = CatalogScenery::new();
        for (kind, windows) in [TERRAIN, IMAGERY].into_iter().zip(layers) {
            let tiles = windows
                .into_iter()
                .flat_map(Window::tiles)
                .map(|(zoom, x, y)| TileId { zoom, x, y });
            read_tiles_blocking(&self.map, budget, &mut scenery, kind, tiles)?;
        }
        if let Some(datum) = datum {
            scenery = scenery.with_runway_datum(datum);
        }
        Ok(Some(Ground {
            scenery: Arc::new(scenery),
            decoded_bytes,
        }))
    }
}

fn read_tiles_blocking(
    map: &OpenMap,
    budget: &ReadBudget,
    scenery: &mut CatalogScenery,
    kind: ArtifactKind,
    tiles: impl Iterator<Item = TileId>,
) -> Result<(), GroundError> {
    let mut tiles = tiles.peekable();
    if tiles.peek().is_none() {
        return Ok(());
    }
    let art = map
        .verified()
        .manifest()
        .artifacts
        .iter()
        .find(|a| a.kind == kind)
        .ok_or(GroundError::Coverage)?;
    let reader = PmTilesReader::try_from_source(Local {
        map,
        budget,
        kind,
        size: art.size_bytes,
    })?;
    for tile in tiles {
        let bytes = reader
            .get_tile(TileCoord::new(tile.zoom, tile.x, tile.y)?)?
            .ok_or(GroundError::InvalidTile { kind, tile })?;
        insert(scenery, kind, tile, &bytes)?;
    }
    Ok(())
}

fn plan(
    bounds: GeoBbox,
    profiles: [ArchiveProfile; 2],
    limit: u64,
) -> Result<([Vec<Window>; 2], u64), GroundError> {
    let mut used = 0;
    let mut layers = [Vec::new(), Vec::new()];
    for (windows, profile) in layers.iter_mut().zip(profiles) {
        if profile.max_zoom < profile.min_zoom || profile.max_zoom > 22 {
            return Err(GroundError::Coverage);
        }
        let base = Window::new(bounds, profile.min_zoom).ok_or(GroundError::Coverage)?;
        used += base.count() * TILE_BYTES;
        windows.push(base);
    }
    if used > limit {
        return Err(GroundError::Capacity {
            needed: used,
            limit,
        });
    }
    // Preserve the horizon, then buy near detail before intermediate
    // levels. Spend up to a third of the headroom on elevation first.
    let [terrain, imagery] = profiles;
    let [dem, ortho] = &mut layers;
    let mut room = limit - used;
    let mut first = room / 3;
    refine(bounds, terrain, dem, &mut first)?;
    room -= room / 3 - first;
    refine(bounds, imagery, ortho, &mut room)?;
    refine(bounds, terrain, dem, &mut room)?;
    used = limit - room;
    Ok((layers, used))
}

fn refine(
    bounds: GeoBbox,
    profile: ArchiveProfile,
    windows: &mut Vec<Window>,
    remaining: &mut u64,
) -> Result<(), GroundError> {
    for zoom in (profile.min_zoom + 1..=profile.max_zoom).rev() {
        let level = Window::new(bounds, zoom).ok_or(GroundError::Coverage)?;
        let bytes = level.count() * TILE_BYTES;
        if bytes <= *remaining && !windows.contains(&level) {
            windows.push(level);
            *remaining -= bytes;
        }
    }
    Ok(())
}

fn insert(
    scenery: &mut CatalogScenery,
    kind: ArtifactKind,
    tile: TileId,
    data: &[u8],
) -> Result<(), GroundError> {
    let format = if kind == TERRAIN {
        image::ImageFormat::Png
    } else {
        image::ImageFormat::Jpeg
    };
    let reader = || image::ImageReader::with_format(io::Cursor::new(data), format);
    let error = |source| GroundError::Image { tile, source };
    if data.len() > 512 * 1024 || reader().into_dimensions().map_err(error)? != (256, 256) {
        return Err(GroundError::InvalidTile { kind, tile });
    }
    let image = reader().decode().map_err(error)?;
    if kind == TERRAIN {
        if image.color().channel_count() < 3 {
            return Err(GroundError::InvalidTile { kind, tile });
        }
        // Coastal nodata can form false ridges beside a runway. Match the
        // simulator's live tile path before resolving any airport heights.
        let mut dem = TerrariumTile::from_rgb(256, 256, image.into_rgb8().as_raw())?;
        dem.sanitize_nodata(tile.zoom);
        scenery.insert_elevation(tile, dem)?;
    } else {
        scenery.insert_imagery(
            tile,
            ImageryRaster::new(256, 256, image.into_rgba8().into_raw())?,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
