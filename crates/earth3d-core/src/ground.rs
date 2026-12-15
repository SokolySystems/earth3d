//! Closed XYZ tile windows shared by offline builders and resident scenery readers.

use crate::{GeoBbox, lon_lat_to_tile_xy};

/// Annual MODIS land cover, distinct from shoreline coverage.
pub mod igbp;

/// PMTiles metadata encoding for four 2-bit surface classes per PNG texel.
pub const COVER_ENCODING: &str = "earth3d-cover-2x2-v1";
/// One fixed detail level keeps the mask separate from imagery pyramids.
pub const COVER_ZOOM: u8 = 9;

/// Stable PNG sample values. These are visual classes, never collision surfaces.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    /// Salt water outside mapped land.
    Ocean = 0,
    /// Land without a more specific class.
    Land = 1,
    /// Inland water, independent of sea level.
    Lake = 2,
    /// Mapped ice over land.
    Glacier = 3,
}

impl Cover {
    /// Unpack a mask texel in row-major order, starting at the north-west corner.
    #[must_use]
    pub fn samples(value: u8) -> [Self; 4] {
        [0, 2, 4, 6].map(|shift| match (value >> shift) & 3u8 {
            0 => Self::Ocean,
            1 => Self::Land,
            2 => Self::Lake,
            _ => Self::Glacier,
        })
    }
}

/// Inclusive XYZ coverage of a geographic region at one level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    zoom: u8,
    west: u32,
    east: u32,
    north: u32,
    south: u32,
}

impl Window {
    /// A window within Web Mercator. Split antimeridian crossings before calling.
    #[must_use]
    pub fn new(bounds: GeoBbox, zoom: u8) -> Option<Self> {
        GeoBbox::new(
            bounds.min_lon,
            bounds.min_lat,
            bounds.max_lon,
            bounds.max_lat,
        )?;
        if bounds.min_lon < -180.0
            || bounds.max_lon > 180.0
            || zoom > 22
            || bounds.min_lat < -85.05112878
            || bounds.max_lat > 85.05112878
        {
            return None;
        }
        let (west, north) = lon_lat_to_tile_xy(bounds.min_lon, bounds.max_lat, zoom);
        let (east, south) = lon_lat_to_tile_xy(bounds.max_lon, bounds.min_lat, zoom);
        (west <= east && north <= south).then_some(Self {
            zoom,
            west,
            east,
            north,
            south,
        })
    }

    /// Check against the tile budget before allocating or requesting any data.
    #[must_use]
    pub fn count(self) -> u64 {
        u64::from(self.east - self.west + 1) * u64::from(self.south - self.north + 1)
    }

    /// Restrict a focus neighbourhood to actual archive coverage at this zoom.
    #[must_use]
    pub fn around(self, x: u32, y: u32, radius: u32) -> Option<Self> {
        let west = self.west.max(x.saturating_sub(radius));
        let east = self.east.min(x.saturating_add(radius));
        let north = self.north.max(y.saturating_sub(radius));
        let south = self.south.min(y.saturating_add(radius));
        (west <= east && north <= south).then_some(Self {
            zoom: self.zoom,
            west,
            east,
            north,
            south,
        })
    }

    /// Coordinates in stable row order.
    pub fn tiles(self) -> impl Iterator<Item = (u8, u32, u32)> {
        (self.north..=self.south)
            .flat_map(move |y| (self.west..=self.east).map(move |x| (self.zoom, x, y)))
    }
}

#[cfg(test)]
mod tests;
