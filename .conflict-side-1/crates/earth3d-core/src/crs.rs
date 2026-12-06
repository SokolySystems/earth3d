//! Horizontal coordinate reference systems of open 3D city datasets, with inverse projection to WGS84.
//!
//! ETRS89, NAD83 and JGD2011 are treated as WGS84 (differences are at the decimetre level);
//! the Dutch RD grid applies a Bessel-to-ETRS89 Helmert shift (sub-metre against RDNAPTRANS).

use alloc::string::String;
use core::fmt;

mod ellipsoid;
mod forward;
mod parse;
mod rd_new;
#[cfg(test)]
mod tests;
mod transverse_mercator;

use ellipsoid::GRS80;
use rd_new::RdNew;
use transverse_mercator::TransverseMercator;

/// Survey feet per metre factor for EPSG:2263 vertical values.
const US_SURVEY_FOOT_M: f64 = 1200.0 / 3937.0;
const WEB_MERCATOR_RADIUS_M: f64 = 6_378_137.0;

/// Failure to identify or support a coordinate reference system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CrsError {
    /// The EPSG code is well-formed but has no inverse projection implemented here.
    UnknownEpsg(u32),
    /// The text is not a recognisable EPSG code, URN, or URL.
    Unparseable(String),
}

impl fmt::Display for CrsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownEpsg(code) => {
                write!(
                    f,
                    "EPSG:{code} is not a supported coordinate reference system"
                )
            }
            Self::Unparseable(text) => {
                write!(f, "cannot read a coordinate reference system from {text:?}")
            }
        }
    }
}

impl core::error::Error for CrsError {}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Geographic { lat_first: bool },
    WebMercator,
    TransverseMercator(TransverseMercator),
    RdNew(RdNew),
    NyLongIslandFt,
}

/// A supported horizontal CRS that converts planar or geographic coordinates to WGS84 lon/lat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crs {
    epsg: u32,
    kind: Kind,
}

impl Crs {
    /// OGC `CRS84`: geographic WGS84 with longitude first.
    #[must_use]
    pub const fn lon_lat() -> Self {
        Self {
            epsg: 4326,
            kind: Kind::Geographic { lat_first: false },
        }
    }

    /// Resolves an EPSG code, including compound codes such as 7415 (RD New + NAP height),
    /// to its horizontal component.
    ///
    /// # Errors
    ///
    /// [`CrsError::UnknownEpsg`] when no inverse projection exists for `code`.
    pub fn from_epsg(code: u32) -> Result<Self, CrsError> {
        let kind = match code {
            4326 | 4979 | 4258 | 4937 | 4269 | 6697 | 6668 | 6667 | 9286 => {
                Kind::Geographic { lat_first: true }
            }
            3857 => Kind::WebMercator,
            28992 | 7415 => Kind::RdNew(RdNew::new()),
            2263 => Kind::NyLongIslandFt,
            _ => Kind::TransverseMercator(utm_for_code(code).ok_or(CrsError::UnknownEpsg(code))?),
        };
        Ok(Self { epsg: code, kind })
    }

    /// EPSG code this CRS was resolved from.
    #[must_use]
    pub fn epsg(&self) -> u32 {
        self.epsg
    }

    /// True when coordinates are angles in degrees rather than projected lengths.
    #[must_use]
    pub fn is_geographic(&self) -> bool {
        matches!(self.kind, Kind::Geographic { .. })
    }

    /// Converts a horizontal coordinate pair, in the CRS's native axis order, to WGS84 `(lon, lat)` degrees.
    ///
    /// Geographic CRSs with EPSG latitude-first order still accept swapped input when a
    /// value above 90 proves it is a longitude, since many writers emit lon/lat regardless.
    #[must_use]
    pub fn to_lon_lat(&self, x: f64, y: f64) -> (f64, f64) {
        match &self.kind {
            Kind::Geographic { lat_first: true } => {
                if libm::fabs(x) > 90.0 && libm::fabs(y) <= 90.0 {
                    (x, y)
                } else {
                    (y, x)
                }
            }
            Kind::Geographic { lat_first: false } => (x, y),
            Kind::WebMercator => (
                (x / WEB_MERCATOR_RADIUS_M).to_degrees(),
                libm::atan(libm::sinh(y / WEB_MERCATOR_RADIUS_M)).to_degrees(),
            ),
            Kind::TransverseMercator(tm) => tm.inverse(x, y),
            Kind::RdNew(rd) => rd.inverse(x, y),
            Kind::NyLongIslandFt => crate::geo::ny_long_island_ft_to_wgs84(x, y),
        }
    }

    /// Multiplier that converts this CRS's vertical/horizontal length unit to metres.
    #[must_use]
    pub fn length_unit_to_metres(&self) -> f64 {
        match self.kind {
            Kind::NyLongIslandFt => US_SURVEY_FOOT_M,
            _ => 1.0,
        }
    }
}

/// UTM and zone-prefixed ETRS89 grids (ETRS89/WGS84, northern and southern hemisphere).
fn utm_for_code(code: u32) -> Option<TransverseMercator> {
    let (zone, south, prefixed) = match code {
        32601..=32660 => (code - 32600, false, false),
        32701..=32760 => (code - 32700, true, false),
        25828..=25838 => (code - 25800, false, false),
        5554 => (31, false, false),
        5555 | 7416 => (32, false, false),
        5556 | 7417 => (33, false, false),
        5649 => (31, false, true),
        4647 => (32, false, true),
        5650 => (33, false, true),
        _ => return None,
    };
    let zone = u8::try_from(zone).ok()?;
    Some(TransverseMercator::utm(GRS80, zone, south, prefixed))
}
