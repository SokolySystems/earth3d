//! Dutch RD New (EPSG:28992): inverse oblique stereographic on Bessel 1841 plus a Helmert
//! datum shift to ETRS89.

use core::f64::consts::{FRAC_PI_2, FRAC_PI_4};

use super::ellipsoid::{BESSEL_1841, Ellipsoid, GRS80};

const LAT0_DEG: f64 = 52.156_160_555_555_55;
const LON0_DEG: f64 = 5.387_638_888_888_89;
const K0: f64 = 0.999_907_9;
const FALSE_EASTING: f64 = 155_000.0;
const FALSE_NORTHING: f64 = 463_000.0;

/// Bessel to ETRS89 translation in metres (position-vector convention).
const HELMERT_T: [f64; 3] = [565.4171, 50.3319, 465.5524];
/// Rotations in arc-seconds.
const HELMERT_R_ARCSEC: [f64; 3] = [-0.398_957_388, 0.343_987_817, -1.877_401_640];
/// Scale in parts per million.
const HELMERT_PPM: f64 = 4.0725;

/// Precomputed Gauss conformal-sphere constants of the RD projection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RdNew {
    radius: f64,
    n: f64,
    chi0: f64,
    ln_k: f64,
}

fn isometric_lat(e: f64, lat: f64) -> f64 {
    let e_sin = e * libm::sin(lat);
    libm::log(libm::tan(0.5 * lat + FRAC_PI_4) * libm::pow((1.0 - e_sin) / (1.0 + e_sin), 0.5 * e))
}

impl RdNew {
    pub(crate) fn new() -> Self {
        let ell = BESSEL_1841;
        let e2 = ell.e2();
        let e = libm::sqrt(e2);
        let lat0 = LAT0_DEG.to_radians();
        let sin0 = libm::sin(lat0);
        let w = 1.0 - e2 * sin0 * sin0;
        let rho0 = ell.a * (1.0 - e2) / (w * libm::sqrt(w));
        let nu0 = ell.a / libm::sqrt(w);
        let cos0 = libm::cos(lat0);
        let n = libm::sqrt(1.0 + e2 * cos0 * cos0 * cos0 * cos0 / (1.0 - e2));
        let chi0 = libm::asin(sin0 / n);
        let ln_k = libm::log(libm::tan(0.5 * chi0 + FRAC_PI_4)) - n * isometric_lat(e, lat0);
        Self {
            radius: libm::sqrt(rho0 * nu0),
            n,
            chi0,
            ln_k,
        }
    }

    /// Planar-Earth estimate of the RD position of an ETRS89 point, to seed a Newton solve.
    pub(super) fn initial_guess(lon_deg: f64, lat_deg: f64) -> (f64, f64) {
        (
            FALSE_EASTING + (lon_deg - LON0_DEG) * 111_320.0 * libm::cos(lat_deg.to_radians()),
            FALSE_NORTHING + (lat_deg - LAT0_DEG) * 111_200.0,
        )
    }

    /// RD metres to ETRS89 `(lon_deg, lat_deg)`.
    pub(crate) fn inverse(&self, x: f64, y: f64) -> (f64, f64) {
        let (lon, lat) = self.inverse_bessel(x, y);
        let p = BESSEL_1841.lon_lat_to_ecef(lon, lat, 0.0);
        let (lon_e, lat_e) = GRS80.ecef_to_lon_lat(helmert(p));
        (lon_e.to_degrees(), lat_e.to_degrees())
    }

    /// Oblique stereographic inverse (EPSG method 9809) in radians on the Bessel ellipsoid.
    fn inverse_bessel(&self, x: f64, y: f64) -> (f64, f64) {
        let ell: Ellipsoid = BESSEL_1841;
        let e2 = ell.e2();
        let e = libm::sqrt(e2);
        let two_rk = 2.0 * self.radius * K0;
        let d_e = x - FALSE_EASTING;
        let d_n = y - FALSE_NORTHING;
        let g = two_rk * libm::tan(FRAC_PI_4 - 0.5 * self.chi0);
        let h = 2.0 * two_rk * libm::tan(self.chi0) + g;
        let i = libm::atan2(d_e, h + d_n);
        let j = libm::atan2(d_e, g - d_n) - i;
        let chi = self.chi0 + 2.0 * libm::atan((d_n - d_e * libm::tan(0.5 * j)) / two_rk);
        let lon = (j + 2.0 * i) / self.n + LON0_DEG.to_radians();
        let psi = (libm::atanh(libm::sin(chi)) - self.ln_k) / self.n;
        let mut lat = chi.clamp(-FRAC_PI_2, FRAC_PI_2);
        for _ in 0..8 {
            let sin_lat = libm::sin(lat);
            lat -= (isometric_lat(e, lat) - psi) * libm::cos(lat) * (1.0 - e2 * sin_lat * sin_lat)
                / (1.0 - e2);
        }
        (lon, lat)
    }
}

fn helmert(p: [f64; 3]) -> [f64; 3] {
    let arcsec = core::f64::consts::PI / 648_000.0;
    let [rx, ry, rz] = HELMERT_R_ARCSEC.map(|r| r * arcsec);
    let m = 1.0 + HELMERT_PPM * 1e-6;
    [
        HELMERT_T[0] + m * (p[0] - rz * p[1] + ry * p[2]),
        HELMERT_T[1] + m * (rz * p[0] + p[1] - rx * p[2]),
        HELMERT_T[2] + m * (-ry * p[0] + rx * p[1] + p[2]),
    ]
}
