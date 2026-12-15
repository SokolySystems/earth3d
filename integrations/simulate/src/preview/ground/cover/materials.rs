//! Resolve only on dry land. Keep the categorical source separate from
//! interpolation of the rendered colours and from the host's physics queries.
use super::*;
use Class::*;

#[cfg(test)]
mod tests;

pub(super) const LAND: u8 = 0b01010101;
const FINEST: u8 = 15;

pub(super) fn ancestor(id: TileId, zoom: u8) -> TileId {
    TileId {
        zoom,
        x: id.x >> (id.zoom - zoom),
        y: id.y >> (id.zoom - zoom),
    }
}

// A complete neighbourhood avoids one-sided refinement on a turn. For a
// wider display select the coarser of pixel spacing and view width / 768.
pub(super) fn detail(
    ids: &[(TileId, TileId)],
    points: &[[f64; 2]],
    spacing: Option<f64>,
    room: u64,
) -> Vec<TileId> {
    let ([[lon, lat]], Some(spacing)) = (points, spacing) else {
        return Vec::new();
    };
    let metres = std::f64::consts::TAU * sim_geo::WGS84_A * lat.to_radians().cos() / 256.;
    let zoom = (metres / spacing).log2().floor().min(f64::from(FINEST)) as u8;
    if zoom <= Z || room < 9 * TILE_BYTES {
        return Vec::new();
    }
    let (x, y) = lon_lat_to_tile_xy(*lon, *lat, zoom);
    let side = 1 << zoom;
    let mut near = Vec::new();
    for dy in -1..=1 {
        for dx in -1..=1 {
            let Some(y) = y.checked_add_signed(dy).filter(|y| *y < side) else {
                continue;
            };
            let id = TileId {
                zoom,
                x: x.wrapping_add_signed(dx) % side,
                y,
            };
            if !ids.iter().any(|(home, _)| *home == ancestor(id, Z)) {
                return Vec::new();
            }
            near.push(id);
        }
    }
    near
}

fn classify(tile: TileId, index: usize, codes: &[u8]) -> Class {
    let x = (tile.x as usize % 2) * 128 + index % 256 / 2;
    let y = (tile.y as usize % 2) * 128 + index / 512;
    codes
        .get(y * 256 + x)
        .and_then(|&v| Class::decode(v))
        .unwrap_or(Unknown)
}

fn tint([a, b, c]: [u8; 3], [x, y, z]: [u8; 3], weight: f32) -> [u8; 3] {
    let mix = |s: u8, t: u8| (s as f32 + (t as f32 - s as f32) * weight).round() as u8;
    [mix(a, x), mix(b, y), mix(c, z)]
}

pub(super) fn regional(tile: TileId, index: usize, rgb: [u8; 3], codes: &[u8]) -> [u8; 3] {
    // Preserve the satellite mosaic's seasonal hue and broad lighting.
    // Water, glacier and missing observations never grow vegetation.
    let (tone, strength) = match classify(tile, index, codes) {
        EvergreenNeedle => ([36, 61, 49], 0.39),
        EvergreenBroad => ([34, 75, 37], 0.38),
        DeciduousNeedle | DeciduousBroad | Mixed => ([57, 83, 43], 0.34),
        ClosedShrub | OpenShrub => ([140, 127, 79], 0.17),
        WoodySavanna | Savanna => ([117, 118, 61], 0.20),
        Grass => ([131, 145, 74], 0.24),
        Wetland => ([64, 94, 71], 0.27),
        Crop | Mosaic => ([147, 143, 73], 0.24),
        Barren => ([184, 149, 113], 0.12),
        Ice => ([207, 220, 227], 0.30),
        Unknown | Water | Urban => return rgb,
    };
    tint(rgb, tone, strength)
}

// Scan only the child's footprint in the parent mask. Empty ocean and
// unmapped polar areas need neither an upsampled texture nor an upload.
fn has_material(tile: TileId, mask: &[u8], codes: &[u8]) -> bool {
    let scale = 1 << (tile.zoom - Z);
    let size = 256 / scale;
    let x = (tile.x % scale) * size;
    let y = (tile.y % scale) * size;
    let parent = ancestor(tile, Z);
    (y..y + size).any(|row| {
        (x..x + size).any(|col| {
            let i = (row * 256 + col) as usize;
            mask.get(i) == Some(&LAND)
                && !matches!(classify(parent, i, codes), Unknown | Water | Ice | Urban)
        })
    })
}

pub(super) fn refine(
    tile: TileId,
    parent: &ImageryRaster,
    mask: &[u8],
    codes: &[u8],
) -> Result<Option<ImageryRaster>, GroundError> {
    if !has_material(tile, mask, codes) {
        return Ok(None);
    }
    let photo = ImageBuffer::<Rgba<u8>, _>::from_raw(256, 256, parent.rgba8.as_slice())
        .ok_or(GroundError::Coverage)?;
    let scale = 1u32 << (tile.zoom - Z);
    let at = |n: u32, i: u32| ((n % scale * 256 + i) as f32 + 0.5) / scale as f32;
    let parent_id = ancestor(tile, Z);
    let step = 1u32 << (16 - tile.zoom);
    let pos = |n: u32, i: u32| (n * 256 + i) * step + step / 2;
    let mut out = Vec::with_capacity(TILE_BYTES as usize);
    for row in 0..256 {
        let v = at(tile.y, row);
        for col in 0..256 {
            let u = at(tile.x, col);
            let coord = |s: f32| (s - 0.5).clamp(0., 255.);
            let Rgba([r, g, b, _]) =
                interpolate_bilinear(&photo, coord(u), coord(v)).ok_or_else(|| bad(parent_id))?;
            let index = v as usize * 256 + u as usize;
            let mut rgb = [r, g, b];
            if mask.get(index) == Some(&LAND) {
                let kind = classify(parent_id, index, codes);
                rgb = pattern(kind, rgb, pos(tile.x, col), pos(tile.y, row), step);
            }
            out.extend(rgb);
            out.push(255);
        }
    }
    Ok(Some(ImageryRaster::new(256, 256, out)?))
}

// Integer world coordinates keep sample positions stable across pans and
// adjacent tile boundaries. Limit fine frequencies at coarse resolutions.
fn hash(x: u32, y: u32) -> u32 {
    let n = x.wrapping_mul(0x9e3779b1) ^ y.wrapping_mul(0x85ebca77);
    let m = (n ^ (n >> 16)).wrapping_mul(0x7feb352d);
    m ^ (m >> 15)
}

fn unit(x: u32, y: u32) -> f32 {
    (hash(x, y) & 65535) as f32 / 65535. - 0.5
}

fn noise(x: u32, y: u32, period: u32) -> f32 {
    let (i, j) = (x / period, y / period);
    let t = |q: u32| (q % period) as f32 / period as f32;
    let row = |a: u32| unit(i, a) * (1. - t(x)) + unit(i + 1, a) * t(x);
    row(j) * (1. - t(y)) + row(j + 1) * t(y)
}

fn pattern(kind: Class, rgb: [u8; 3], x: u32, y: u32, step: u32) -> [u8; 3] {
    let grain = unit(x, y);
    let texture = noise(x, y, 64);
    let value = match kind {
        EvergreenNeedle | EvergreenBroad | DeciduousNeedle | DeciduousBroad | Mixed => {
            0.46 * grain + 0.30 * texture + 0.26 * noise(x, y, 16)
        }
        Crop | Mosaic => return fields(rgb, x, y, step, kind == Mosaic),
        ClosedShrub | OpenShrub | Wetland | Grass | Savanna | WoodySavanna => {
            0.20 * texture + 0.19 * grain
        }
        Barren => {
            let bend = (48. * (0.5 + texture)) as u32;
            let ridges = noise(x + y / 2 + bend, y / 4, 28);
            0.16 * texture + 0.08 * grain + 0.23 * ridges
        }
        Unknown | Water | Ice | Urban => return rgb,
    };
    rgb.map(|c| (c as f32 * (1. + value)).round() as u8)
}

fn fields(rgb: [u8; 3], x: u32, y: u32, step: u32, mixed: bool) -> [u8; 3] {
    // Subdivide large parcels differently, so neighbouring fields vary
    // without carrying prebuilt textures or implying surveyed boundaries.
    let district = hash(x / 256, y / 256);
    let width = if district & 1 == 0 { 128 } else { 64 };
    let height = if district & 2 == 0 { 256 } else { 128 };
    let seed = hash(x / width, y / height + district % 4096);
    let crop = match seed % 6 {
        0 => [128, 145, 58],
        1 => [81, 107, 47],
        2 => [165, 147, 91],
        3 => [104, 123, 62],
        4 => [127, 110, 68],
        _ => [157, 162, 88],
    };
    let field = tint(rgb, crop, if mixed { 0.27 } else { 0.45 });
    let along = if seed & 8 == 0 { x } else { y };
    let rows = if step <= 4 {
        0.07 * unit(along / 4, seed)
    } else {
        0.
    };
    let edge = (x % width).min(y % height);
    let hedge = if edge < step && step <= 8 {
        0.18 * 2. / step as f32
    } else {
        0.
    };
    let v = 1. + rows + 0.085 * unit(x, y) + 0.14 * noise(x, y, 24) - hedge;
    field.map(|c| (c as f32 * v).round() as u8)
}
