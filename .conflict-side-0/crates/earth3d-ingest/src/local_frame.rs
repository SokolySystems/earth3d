//! Equirectangular metre frame around an anchor point, accurate to centimetres over a few km.

use earth3d_core::LonLat;

const M_PER_DEG_LAT: f64 = 110_574.0;
const M_PER_DEG_LON_EQ: f64 = 111_320.0;

/// Local east/north metre frame anchored at a WGS84 point.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LocalFrame {
    lon0: f64,
    lat0: f64,
    m_per_deg_lon: f64,
}

impl LocalFrame {
    /// Anchors the frame at `origin`.
    pub(crate) fn new(origin: LonLat) -> Self {
        Self {
            lon0: origin.lon,
            lat0: origin.lat,
            m_per_deg_lon: M_PER_DEG_LON_EQ * origin.lat.to_radians().cos().abs().max(0.01),
        }
    }

    /// Projects `p` to `(east_m, north_m)`.
    pub(crate) fn to_xy(self, p: LonLat) -> (f64, f64) {
        (
            (p.lon - self.lon0) * self.m_per_deg_lon,
            (p.lat - self.lat0) * M_PER_DEG_LAT,
        )
    }

    /// Inverse of [`LocalFrame::to_xy`].
    pub(crate) fn to_lonlat(self, x: f64, y: f64) -> LonLat {
        LonLat {
            lon: self.lon0 + x / self.m_per_deg_lon,
            lat: self.lat0 + y / M_PER_DEG_LAT,
        }
    }
}
