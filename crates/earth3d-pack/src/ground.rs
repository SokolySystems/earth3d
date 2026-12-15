//! Ground imagery and elevation preserve the source image bytes inside PMTiles.

use crate::{
    PackError, PmtilesBuildStats,
    pmtiles_out::{ArchiveDocument, write_archive},
};
use earth3d_core::{GeoBbox, ground::Window};
use pmtiles::{TileCoord, TileId, TileType};
use std::path::Path;

/// Single-source raster encoding, common to every tile in an archive.
#[derive(Clone, Copy, Debug)]
pub enum GroundLayer {
    /// Terrarium elevation PNGs.
    Terrain,
    /// Orthophoto JPEGs.
    Imagery,
    /// Single-channel visual surface classifications.
    Cover,
    /// Annual IGBP classes, no-data encoded as zero.
    Igbp,
}

/// Write the exact, ordered coverage of a regional image pyramid.
/// The caller supplies validated images in ascending zoom and row order.
///
/// # Errors
/// Rejects missing or extra tiles, invalid coordinates and archive write failures.
pub fn build_ground_blocking(
    layer: GroundLayer,
    bounds: GeoBbox,
    levels: std::ops::RangeInclusive<u8>,
    attribution: &str,
    images: Vec<Vec<u8>>,
    path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    let invalid = || PackError::Pmtiles {
        path: path.to_owned(),
        reason: "incomplete raster pyramid".to_owned(),
    };
    let mut tiles = Vec::with_capacity(images.len());
    let mut data = images.into_iter();
    for zoom in levels.clone() {
        for (z, x, y) in Window::new(bounds, zoom).ok_or_else(invalid)?.tiles() {
            let coord = TileCoord::new(z, x, y).map_err(|_| invalid())?;
            let bytes = data.next().filter(|v| !v.is_empty()).ok_or_else(invalid)?;
            tiles.push((TileId::from(coord), bytes));
        }
    }
    if tiles.is_empty() || data.next().is_some() {
        return Err(invalid());
    }
    tiles.sort_by_key(|(id, _)| id.value());
    let (title, format, tile_type) = match layer {
        GroundLayer::Terrain => ("Terrarium", "png", TileType::Png),
        GroundLayer::Cover => ("Surface cover", "png", TileType::Png),
        GroundLayer::Igbp => ("IGBP land cover", "png", TileType::Png),
        GroundLayer::Imagery => ("Orthophotos", "jpg", TileType::Jpeg),
    };
    let cfg = ArchiveDocument {
        title,
        attribution,
        encoding: match layer {
            GroundLayer::Terrain => Some("terrarium"),
            GroundLayer::Cover => Some(earth3d_core::ground::COVER_ENCODING),
            GroundLayer::Igbp => Some(earth3d_core::ground::igbp::ENCODING),
            GroundLayer::Imagery => None,
        },
        format,
        tile_type,
        min_zoom: *levels.start(),
        max_zoom: *levels.end(),
    };
    write_archive(&tiles, Vec::new(), bounds, &cfg, path)
}
