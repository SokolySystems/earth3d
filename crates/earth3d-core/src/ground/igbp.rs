//! MODIS Land Cover Type 1 uses the International Geosphere-Biosphere
//! Programme classes. Values refer to areas, never individual trees.

/// Grayscale PNG with one categorical sample per pixel.
pub const ENCODING: &str = "modis-igbp-lc-type1-v1";
/// One tile supplies four adjacent z9 visual masks.
pub const ZOOM: u8 = 8;

/// MODIS MCD12Q1 LC_Type1 codes with a sentinel for missing coverage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Class {
    /// No observation. Preserve the base appearance.
    Unknown = 0,
    /// Evergreen needleleaf forest.
    EvergreenNeedle = 1,
    /// Evergreen broadleaf forest.
    EvergreenBroad = 2,
    /// Deciduous needleleaf forest.
    DeciduousNeedle = 3,
    /// Deciduous broadleaf forest.
    DeciduousBroad = 4,
    /// Mixed forest.
    Mixed = 5,
    /// Closed shrublands.
    ClosedShrub = 6,
    /// Open shrublands.
    OpenShrub = 7,
    /// Woody savannas.
    WoodySavanna = 8,
    /// Savannas.
    Savanna = 9,
    /// Grasslands.
    Grass = 10,
    /// Permanent wetlands.
    Wetland = 11,
    /// Croplands.
    Crop = 12,
    /// Built-up areas.
    Urban = 13,
    /// Crops interspersed with natural vegetation.
    Mosaic = 14,
    /// Persistent snow or ice.
    Ice = 15,
    /// Barren or sparsely vegetated land.
    Barren = 16,
    /// Water bodies, without distinguishing marine and inland water.
    Water = 17,
}

impl Class {
    /// Decode a sample without conflating unsupported codes with missing data.
    #[must_use]
    pub fn decode(sample: u8) -> Option<Self> {
        use Class::*;
        [
            Unknown,
            EvergreenNeedle,
            EvergreenBroad,
            DeciduousNeedle,
            DeciduousBroad,
            Mixed,
            ClosedShrub,
            OpenShrub,
            WoodySavanna,
            Savanna,
            Grass,
            Wetland,
            Crop,
            Urban,
            Mosaic,
            Ice,
            Barren,
            Water,
        ]
        .get(usize::from(sample))
        .copied()
    }
}
