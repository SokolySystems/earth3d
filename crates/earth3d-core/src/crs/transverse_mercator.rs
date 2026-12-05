//! Inverse Transverse Mercator via Krüger's n-series (accurate to nanometres within a UTM zone).

use super::ellipsoid::Ellipsoid;

/// Transverse Mercator projection parameters with precomputed series coefficients.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TransverseMercator {
    lon0_rad: f64,
    k0: f64,
    false_easting: f64,
    false_northing: f64,
    /// Rectifying radius.
    a_hat: f64,
    beta: [f64; 4],
    delta: [f64; 4],
}

impl TransverseMercator {
    pub(crate) fn new(
        ellipsoid: Ellipsoid,
        lon0_deg: f64,
        k0: f64,
        false_easting: f64,
        false_northing: f64,
    ) -> Self {
        let n = ellipsoid.f() / (2.0 - ellipsoid.f());
        let (n2, n3, n4) = (n * n, n * n * n, n * n * n * n);
        let a_hat = ellipsoid.a / (1.0 + n) * (1.0 + n2 / 4.0 + n4 / 64.0);
        let beta = [
            n / 2.0 - 2.0 * n2 / 3.0 + 37.0 * n3 / 96.0 - n4 / 360.0,
            n2 / 48.0 + n3 / 15.0 - 437.0 * n4 / 1440.0,
            17.0 * n3 / 480.0 - 37.0 * n4 / 840.0,
            4397.0 * n4 / 161_280.0,
        ];
        let delta = [
            2.0 * n - 2.0 * n2 / 3.0 - 2.0 * n3 + 116.0 * n4 / 45.0,
            7.0 * n2 / 3.0 - 8.0 * n3 / 5.0 - 227.0 * n4 / 45.0,
            56.0 * n3 / 15.0 - 136.0 * n4 / 35.0,
            4279.0 * n4 / 630.0,
        ];
        Self {
            lon0_rad: lon0_deg.to_radians(),
            k0,
            false_easting,
            false_northing,
            a_hat,
            beta,
            delta,
        }
    }

    /// UTM zone `zone` (1..=60). `prefixed` adds the zone number to the false easting
    /// (`zone * 10^6 + 500 000`), as used by the `zE-N` ETRS89 variants.
    pub(crate) fn utm(ellipsoid: Ellipsoid, zone: u8, south: bool, prefixed: bool) -> Self {
        let lon0 = f64::from(zone) * 6.0 - 183.0;
        let easting = if prefixed {
            f64::from(zone) * 1_000_000.0 + 500_000.0
        } else {
            500_000.0
        };
        let northing = if south { 10_000_000.0 } else { 0.0 };
        Self::new(ellipsoid, lon0, 0.9996, easting, northing)
    }

    /// Planar-Earth estimate of the projected position, close enough to seed a Newton solve.
    pub(super) fn initial_guess(&self, lon_deg: f64, lat_deg: f64) -> (f64, f64) {
        let dlon = lon_deg - self.lon0_rad.to_degrees();
        let lat = lat_deg.to_radians();
        (
            self.false_easting + dlon * 111_320.0 * libm::cos(lat) * self.k0,
            self.false_northing + lat_deg * 110_574.0 * self.k0,
        )
    }

    /// Projected metres to `(lon_deg, lat_deg)` on the projection's own datum.
    pub(crate) fn inverse(&self, easting: f64, northing: f64) -> (f64, f64) {
        let scale = self.k0 * self.a_hat;
        let xi = (northing - self.false_northing) / scale;
        let eta = (easting - self.false_easting) / scale;
        let (mut xi_p, mut eta_p) = (xi, eta);
        for (j, b) in self.beta.iter().enumerate() {
            let m = 2.0 * (j + 1) as f64;
            xi_p -= b * libm::sin(m * xi) * libm::cosh(m * eta);
            eta_p -= b * libm::cos(m * xi) * libm::sinh(m * eta);
        }
        let chi = libm::asin(libm::sin(xi_p) / libm::cosh(eta_p));
        let mut lat = chi;
        for (j, d) in self.delta.iter().enumerate() {
            lat += d * libm::sin(2.0 * (j + 1) as f64 * chi);
        }
        let lon = self.lon0_rad + libm::atan2(libm::sinh(eta_p), libm::cos(xi_p));
        (lon.to_degrees(), lat.to_degrees())
    }
}
