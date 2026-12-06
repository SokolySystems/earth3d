//! Reference ellipsoids and geodetic/geocentric conversions shared by the datum-aware projections.

/// Oblate reference ellipsoid defined by semi-major axis and inverse flattening.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Ellipsoid {
    pub(crate) a: f64,
    pub(crate) inv_f: f64,
}

/// GRS80, which matches WGS84 and ETRS89 to well below a millimetre.
pub(crate) const GRS80: Ellipsoid = Ellipsoid {
    a: 6_378_137.0,
    inv_f: 298.257_222_101,
};

/// Bessel 1841, the datum of the Dutch RD grid.
pub(crate) const BESSEL_1841: Ellipsoid = Ellipsoid {
    a: 6_377_397.155,
    inv_f: 299.152_812_8,
};

impl Ellipsoid {
    pub(crate) fn f(self) -> f64 {
        1.0 / self.inv_f
    }

    pub(crate) fn e2(self) -> f64 {
        let f = self.f();
        f * (2.0 - f)
    }

    /// Geodetic `(lon, lat)` in radians plus ellipsoidal height to Earth-centred Cartesian metres.
    pub(crate) fn lon_lat_to_ecef(self, lon: f64, lat: f64, h: f64) -> [f64; 3] {
        let e2 = self.e2();
        let sin_lat = libm::sin(lat);
        let n = self.a / libm::sqrt(1.0 - e2 * sin_lat * sin_lat);
        [
            (n + h) * libm::cos(lat) * libm::cos(lon),
            (n + h) * libm::cos(lat) * libm::sin(lon),
            (n * (1.0 - e2) + h) * sin_lat,
        ]
    }

    /// Earth-centred Cartesian metres to geodetic `(lon, lat)` in radians.
    ///
    /// Fixed-point iteration converges to sub-micrometre accuracy within a handful of steps
    /// for any point near the surface.
    pub(crate) fn ecef_to_lon_lat(self, p: [f64; 3]) -> (f64, f64) {
        let e2 = self.e2();
        let rho = libm::hypot(p[0], p[1]);
        let mut lat = libm::atan2(p[2], rho * (1.0 - e2));
        for _ in 0..8 {
            let sin_lat = libm::sin(lat);
            let n = self.a / libm::sqrt(1.0 - e2 * sin_lat * sin_lat);
            let h = rho / libm::cos(lat) - n;
            lat = libm::atan2(p[2], rho * (1.0 - e2 * n / (n + h)));
        }
        (libm::atan2(p[1], p[0]), lat)
    }
}
