//! Materialize only nearby mask texels as imagery for the existing catalog.
//! The DEM, simulator water model and runway datum remain independent.
use super::*;
use earth3d_core::{
    ground::{COVER_ZOOM as Z, Cover},
    lon_lat_to_tile_xy,
};
use image::{ImageBuffer, Rgba, imageops::interpolate_bilinear};
use std::collections::BTreeSet;

mod materials;
use earth3d_core::ground::igbp::{self, Class};
const IGBP: ArtifactKind = ArtifactKind::IgbpPmtiles;
const MASK: ArtifactKind = ArtifactKind::CoverPmtiles;
const SIDE: u32 = 1 << Z;
const MAX_TILES: u64 = 16;

#[cfg(test)]
mod tests;

// Two 3x3 neighbourhoods at z6, both ancestor chains, and one detail ring.
const PARENT_TILES: u64 = 2 * (9 + 6);
pub(in crate::preview) const POINT_BYTES: u64 = (PARENT_TILES + 9) * TILE_BYTES;

pub(in crate::preview) fn raster_limit(base: Option<&OpenMap>, limit: u64, alone: bool) -> u64 {
    // Regional floors and the smallest world starts take precedence.
    if !alone || limit < 4 << 20 || base.and_then(|m| m.profile(MASK)).is_none() {
        return limit;
    }
    let reserve = (limit / 4).min(MAX_TILES * TILE_BYTES);
    limit - reserve
}

pub(in crate::preview) fn point_limit(base: Option<&OpenMap>, limit: u64) -> u64 {
    if base.and_then(|m| m.profile(MASK)).is_none() || limit < 4 << 20 {
        return limit;
    }
    // Retain two 3x3 neighbourhoods at z6 and both ancestor chains.
    // Leave room for up to nine detail tiles before the distant 5x5 ring.
    (limit - (limit / 4).min(9 * TILE_BYTES)).min(PARENT_TILES * TILE_BYTES)
}

impl Ground {
    pub(in crate::preview) fn cover_blocking(
        &mut self,
        base: Option<&OpenMap>,
        points: &[[f64; 2]],
        budget: &ReadBudget,
        limit: u64,
        spacing: Option<f64>,
    ) -> Result<(), GroundError> {
        let Some(map) = base.filter(|map| map.profile(MASK).is_some()) else {
            return Ok(());
        };
        let count = (limit.saturating_sub(self.decoded_bytes) / TILE_BYTES).min(MAX_TILES);
        let mut ids = selection(&self.scenery, points, count);
        if ids.is_empty() {
            return Ok(());
        }
        let reader = crate::transport::reader_blocking(map, budget, MASK)?;
        let types = map
            .profile(IGBP)
            .map(|_| crate::transport::reader_blocking(map, budget, IGBP))
            .transpose()?;
        let room = limit - self.decoded_bytes - ids.len() as u64 * TILE_BYTES;
        let near = materials::detail(&ids, points, spacing.filter(|_| types.is_some()), room);
        // All children of a given source tile are contiguous. Only one
        // decoded classification tile is needed even on long flight plans.
        ids.sort_by_key(|(tile, _)| materials::ancestor(*tile, igbp::ZOOM));
        let mut classes = None;
        for (tile, parent) in ids {
            if let Some(data) = &types {
                let id = materials::ancestor(tile, igbp::ZOOM);
                if classes.as_ref().is_none_or(|(loaded, _)| loaded != &id) {
                    let payload = data
                        .get_tile(TileCoord::new(id.zoom, id.x, id.y)?)?
                        .ok_or_else(|| bad(id))?;
                    let block = decode(id, &payload)?;
                    if block.iter().any(|&c| Class::decode(c).is_none()) {
                        return Err(bad(id));
                    }
                    classes = Some((id, block));
                }
            }
            let bytes = reader
                .get_tile(TileCoord::new(Z, tile.x, tile.y)?)?
                .ok_or_else(|| bad(tile))?;
            let mask = decode(tile, &bytes)?;
            let source = self
                .scenery
                .imagery_tile(parent)
                .ok_or(GroundError::Coverage)?;
            let codes = classes.as_ref().map(|(_, v)| v.as_slice());
            let raster = compose(tile, parent.zoom, source, &mask, codes)?;
            if let Some(igbp) = codes {
                for &child in near
                    .iter()
                    .filter(|&&child| materials::ancestor(child, Z) == tile)
                {
                    let Some(detail) = materials::refine(child, &raster, &mask, igbp)? else {
                        continue;
                    };
                    Arc::make_mut(&mut self.scenery).insert_imagery(child, detail)?;
                    self.decoded_bytes += TILE_BYTES;
                }
            }
            Arc::make_mut(&mut self.scenery).insert_imagery(tile, raster)?;
            self.decoded_bytes += TILE_BYTES;
        }
        Ok(())
    }
}

fn selection(scenery: &CatalogScenery, points: &[[f64; 2]], count: u64) -> Vec<(TileId, TileId)> {
    if count == 0 {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let covered: BTreeSet<_> = scenery
        .imagery_tiles()
        .filter(|id| id.zoom >= Z)
        .map(|t| (t.x >> (t.zoom - Z), t.y >> (t.zoom - Z)))
        .collect();
    for (dx, dy) in [
        (0_i32, 0_i32),
        (-1, 0),
        (1, 0),
        (0, 1),
        (0, -1),
        (-1, -1),
        (-1, 1),
        (1, -1),
        (1, 1),
    ] {
        for &[lon, lat] in points.iter().take(1).chain(points.last()).chain(points) {
            let (x, y) = lon_lat_to_tile_xy(lon, lat, Z);
            let x = x.wrapping_add_signed(dx) % SIDE;
            let Some(y) = y.checked_add_signed(dy).filter(|y| *y < SIDE) else {
                continue;
            };
            if covered.contains(&(x, y)) || !seen.insert((x, y)) {
                continue;
            }
            // Never paint over a finer local orthophoto, or synthesize
            // local colour from the very coarse horizon.
            let parent = (1..Z)
                .rev()
                .map(|zoom| TileId {
                    zoom,
                    x: x >> (Z - zoom),
                    y: y >> (Z - zoom),
                })
                .find(|id| scenery.imagery_tile(*id).is_some());
            if let Some(parent) = parent.filter(|id| id.zoom <= 6) {
                out.push((TileId { zoom: Z, x, y }, parent));
                if out.len() as u64 == count {
                    return out;
                }
            }
        }
    }
    out
}

fn bad(tile: TileId) -> GroundError {
    GroundError::InvalidTile {
        kind: if tile.zoom == igbp::ZOOM { IGBP } else { MASK },
        tile,
    }
}

fn decode(tile: TileId, bytes: &[u8]) -> Result<Vec<u8>, GroundError> {
    let reader =
        || image::ImageReader::with_format(io::Cursor::new(bytes), image::ImageFormat::Png);
    let error = |source| GroundError::Image { tile, source };
    if bytes.len() > 512 * 1024 || reader().into_dimensions().map_err(error)? != (256, 256) {
        return Err(bad(tile));
    }
    let image::DynamicImage::ImageLuma8(gray) = reader().decode().map_err(error)? else {
        return Err(bad(tile));
    };
    Ok(gray.into_raw())
}

fn compose(
    tile: TileId,
    zoom: u8,
    source: &ImageryRaster,
    mask: &[u8],
    codes: Option<&[u8]>,
) -> Result<ImageryRaster, GroundError> {
    let photo = ImageBuffer::<Rgba<u8>, _>::from_raw(256, 256, source.rgba8.as_slice())
        .ok_or(GroundError::Coverage)?;
    let scale = 1u32 << (Z - zoom);
    let at = |index: u32, pixel: u32| {
        (((index % scale * 256 + pixel) as f32 + 0.5) / scale as f32 - 0.5).clamp(0., 255.)
    };
    let mut pixels = Vec::with_capacity(TILE_BYTES as usize);
    for (i, &sample) in mask.iter().enumerate() {
        let x = at(tile.x, i as u32 % 256);
        let y = at(tile.y, i as u32 / 256);
        let Rgba([r, g, b, _]) = interpolate_bilinear(&photo, x, y).ok_or_else(|| bad(tile))?;
        let color = resolve(sample, [r, g, b]);
        let color = if let Some(codes) = codes
            && sample == materials::LAND
        {
            materials::regional(tile, i, color, codes)
        } else {
            color
        };
        pixels.extend(color);
        pixels.push(255);
    }
    Ok(ImageryRaster::new(256, 256, pixels)?)
}

fn resolve(sample: u8, rgb: [u8; 3]) -> [u8; 3] {
    let [first, b, c, d] = Cover::samples(sample);
    let color = shade(first, rgb);
    if [b, c, d] == [first; 3] {
        return color;
    }
    // Blend only mixed edge texels, after shading the categorical samples.
    let mut total = color.map(u16::from);
    for kind in [b, c, d] {
        for (sum, value) in total.iter_mut().zip(shade(kind, rgb)) {
            *sum += u16::from(value);
        }
    }
    total.map(|value| ((value + 2) / 4) as u8)
}

fn shade(kind: Cover, rgb: [u8; 3]) -> [u8; 3] {
    let [r, g, b] = rgb;
    // Retain the large-scale colour variation. On narrow peninsulas the
    // parent may sample only sea, so limit blue bleed onto mapped land.
    let (weight, [tr, tg, tb]): (f32, [u8; 3]) = match kind {
        Cover::Ocean => (0.88, [10, 43, 73]),
        Cover::Lake => (0.78, [29, 77, 91]),
        Cover::Glacier => (0.50, [200, 217, 229]),
        Cover::Land if b > g.saturating_add(12) && b > r.saturating_add(12) => {
            (0.76, [95, 104, 75])
        }
        Cover::Land => return rgb,
    };
    let mix = |a: u8, b: u8| (f32::from(a) * (1. - weight) + f32::from(b) * weight).round() as u8;
    [mix(r, tr), mix(g, tg), mix(b, tb)]
}
