//! WGS84 lon/lat to native CRS coordinates, by Newton iteration on the exact inverse so the
//! two directions can never disagree.

use super::{Crs, Kind, RdNew, WEB_MERCATOR_RADIUS_M};

const MAX_ITERATIONS: usize = 12;
const CONVERGED_M: f64 = 1e-6;
/// Finite-difference step for the Jacobian; small against the grid, large against rounding.
const STEP_M: f64 = 1.0;

impl Crs {
    /// Converts WGS84 `(lon, lat)` degrees to this CRS's native `(x, y)` axis order.
    ///
    /// Returns `None` for EPSG:2263, which has no forward implementation.
    #[must_use]
    pub fn from_lon_lat(&self, lon: f64, lat: f64) -> Option<(f64, f64)> {
        let guess = match &self.kind {
            Kind::Geographic { lat_first: true } => return Some((lat, lon)),
            Kind::Geographic { lat_first: false } => return Some((lon, lat)),
            Kind::WebMercator => {
                let x = lon.to_radians() * WEB_MERCATOR_RADIUS_M;
                let y = WEB_MERCATOR_RADIUS_M
                    * libm::log(libm::tan(
                        core::f64::consts::FRAC_PI_4 + 0.5 * lat.to_radians(),
                    ));
                return Some((x, y));
            }
            Kind::TransverseMercator(tm) => tm.initial_guess(lon, lat),
            Kind::RdNew(_) => RdNew::initial_guess(lon, lat),
            Kind::NyLongIslandFt => return None,
        };
        Some(self.newton(lon, lat, guess))
    }

    fn newton(&self, lon: f64, lat: f64, guess: (f64, f64)) -> (f64, f64) {
        let (mut x, mut y) = guess;
        for _ in 0..MAX_ITERATIONS {
            let (lon_c, lat_c) = self.to_lon_lat(x, y);
            let (lon_x, lat_x) = self.to_lon_lat(x + STEP_M, y);
            let (lon_y, lat_y) = self.to_lon_lat(x, y + STEP_M);
            let (a, b) = (lon_x - lon_c, lon_y - lon_c);
            let (c, d) = (lat_x - lat_c, lat_y - lat_c);
            let det = a * d - b * c;
            if libm::fabs(det) < f64::MIN_POSITIVE {
                break;
            }
            let (r_lon, r_lat) = (lon - lon_c, lat - lat_c);
            let dx = STEP_M * (d * r_lon - b * r_lat) / det;
            let dy = STEP_M * (a * r_lat - c * r_lon) / det;
            x += dx;
            y += dy;
            if libm::fabs(dx) < CONVERGED_M && libm::fabs(dy) < CONVERGED_M {
                break;
            }
        }
        (x, y)
    }
}
