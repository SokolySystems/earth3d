//! Pure `no_std` geospatial projections: Web Mercator tiles, WGS84 ECEF/ENU, and EPSG:2263.

use core::f64::consts::PI;

use crate::building::GeoBbox;

/// Default altitude (meters above WGS84 ellipsoid) used when origin elevation is unspecified.
pub const ENU_ORIGIN_DEFAULT_ALT_M: f64 = 0.0;

const WGS84_A: f64 = 6_378_137.0;
const WGS84_F: f64 = 1.0 / 298.257_223_563;
const WGS84_E2: f64 = WGS84_F * (2.0 - WGS84_F);
const MAX_MERCATOR_LAT: f64 = 85.051_128_78;

/// Converts `(lon_deg, lat_deg)` into Web Mercator tile `(x, y)` at `zoom`.
#[must_use]
pub fn lon_lat_to_tile_xy(lon_deg: f64, lat_deg: f64, zoom: u8) -> (u32, u32) {
    let n = f64::from(1_u32 << zoom);
    let x_norm = ((lon_deg + 180.0) / 360.0).clamp(0.0, 0.999_999_99);
    let lat_rad = lat_deg
        .clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT)
        .to_radians();
    let y_norm = (0.5 * (1.0 - libm::log(libm::tan(lat_rad) + 1.0 / libm::cos(lat_rad)) / PI))
        .clamp(0.0, 0.999_999_99);
    let tx = libm::floor(x_norm * n) as u32;
    let ty = libm::floor(y_norm * n) as u32;
    (tx, ty)
}

/// Returns the WGS84 geographic bounding box of Web Mercator tile `(zoom, x, y)`.
#[must_use]
pub fn tile_bounds(zoom: u8, tile_x: u32, tile_y: u32) -> GeoBbox {
    let n = f64::from(1_u32 << zoom);
    let min_lon = (f64::from(tile_x) / n) * 360.0 - 180.0;
    let max_lon = (f64::from(tile_x.wrapping_add(1)) / n) * 360.0 - 180.0;
    let max_lat = mercator_y_to_lat_deg(f64::from(tile_y) / n);
    let min_lat = mercator_y_to_lat_deg(f64::from(tile_y.wrapping_add(1)) / n);
    GeoBbox {
        min_lon,
        min_lat,
        max_lon,
        max_lat,
    }
}

/// Projects `(lon_deg, lat_deg)` into fractional pixel/local coordinates inside `(zoom, x, y)` of size `extent`.
#[must_use]
pub fn lon_lat_to_tile_local(
    lon_deg: f64,
    lat_deg: f64,
    zoom: u8,
    tile_x: u32,
    tile_y: u32,
    extent: f64,
) -> (f64, f64) {
    let n = f64::from(1_u32 << zoom);
    let x_norm = (lon_deg + 180.0) / 360.0;
    let lat_rad = lat_deg
        .clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT)
        .to_radians();
    let y_norm = 0.5 * (1.0 - libm::log(libm::tan(lat_rad) + 1.0 / libm::cos(lat_rad)) / PI);
    (
        (x_norm * n - f64::from(tile_x)) * extent,
        (y_norm * n - f64::from(tile_y)) * extent,
    )
}

fn mercator_y_to_lat_deg(y_norm: f64) -> f64 {
    let n = PI - 2.0 * PI * y_norm;
    libm::atan(libm::sinh(n)).to_degrees()
}

/// Converts WGS84 geodetic `(lon_deg, lat_deg, alt_m)` to ECEF `(X, Y, Z)` in meters.
#[must_use]
pub fn geodetic_to_ecef(lon_deg: f64, lat_deg: f64, alt_m: f64) -> [f64; 3] {
    let lat = lat_deg.to_radians();
    let lon = lon_deg.to_radians();
    let sin_lat = libm::sin(lat);
    let cos_lat = libm::cos(lat);
    let sin_lon = libm::sin(lon);
    let cos_lon = libm::cos(lon);
    let n = WGS84_A / libm::sqrt(1.0 - WGS84_E2 * sin_lat * sin_lat);
    let x = (n + alt_m) * cos_lat * cos_lon;
    let y = (n + alt_m) * cos_lat * sin_lon;
    let z = (n * (1.0 - WGS84_E2) + alt_m) * sin_lat;
    [x, y, z]
}

/// Computes the column-major 4x4 transform matrix from local ENU `(east, north, up)` at `origin` to ECEF.
#[must_use]
pub fn enu_to_ecef_matrix(origin_lon: f64, origin_lat: f64, origin_alt_m: f64) -> [f64; 16] {
    let lat = origin_lat.to_radians();
    let lon = origin_lon.to_radians();
    let sin_lat = libm::sin(lat);
    let cos_lat = libm::cos(lat);
    let sin_lon = libm::sin(lon);
    let cos_lon = libm::cos(lon);
    let origin = geodetic_to_ecef(origin_lon, origin_lat, origin_alt_m);
    [
        -sin_lon,
        cos_lon,
        0.0,
        0.0,
        -sin_lat * cos_lon,
        -sin_lat * sin_lon,
        cos_lat,
        0.0,
        cos_lat * cos_lon,
        cos_lat * sin_lon,
        sin_lat,
        0.0,
        origin[0],
        origin[1],
        origin[2],
        1.0,
    ]
}

/// Converts WGS84 `(lon_deg, lat_deg, alt_m)` to local ENU meters relative to `origin`.
#[must_use]
pub fn geodetic_to_enu(
    lon_deg: f64,
    lat_deg: f64,
    alt_m: f64,
    origin: (f64, f64, f64),
) -> [f64; 3] {
    let p = geodetic_to_ecef(lon_deg, lat_deg, alt_m);
    let o = geodetic_to_ecef(origin.0, origin.1, origin.2);
    let dx = p[0] - o[0];
    let dy = p[1] - o[1];
    let dz = p[2] - o[2];
    let lat = origin.1.to_radians();
    let lon = origin.0.to_radians();
    let sin_lat = libm::sin(lat);
    let cos_lat = libm::cos(lat);
    let sin_lon = libm::sin(lon);
    let cos_lon = libm::cos(lon);
    let east = -sin_lon * dx + cos_lon * dy;
    let north = -sin_lat * cos_lon * dx - sin_lat * sin_lon * dy + cos_lat * dz;
    let up = cos_lat * cos_lon * dx + cos_lat * sin_lon * dy + sin_lat * dz;
    [east, north, up]
}

/// Inverse-projects EPSG:2263 (NAD83 / New York Long Island US survey feet) `(x_ft, y_ft)` to WGS84 `(lon_deg, lat_deg)`.
#[must_use]
pub fn ny_long_island_ft_to_wgs84(x_ft: f64, y_ft: f64) -> (f64, f64) {
    const FT_US_TO_M: f64 = 1200.0 / 3937.0;
    const GRS80_F: f64 = 1.0 / 298.257_222_101;
    const E2: f64 = GRS80_F * (2.0 - GRS80_F);
    let e = libm::sqrt(E2);
    let phi_0 = (40.0_f64 + 10.0 / 60.0).to_radians();
    let phi_1 = (40.0_f64 + 40.0 / 60.0).to_radians();
    let phi_2 = (41.0_f64 + 2.0 / 60.0).to_radians();
    let lam_0 = (-74.0_f64).to_radians();
    let x_m = x_ft * FT_US_TO_M - 300_000.0;
    let y_m = y_ft * FT_US_TO_M;

    let (m1, t1) = lcc_mt(phi_1, e, E2);
    let (m2, t2) = lcc_mt(phi_2, e, E2);
    let (_, t0) = lcc_mt(phi_0, e, E2);
    let n = (libm::log(m1) - libm::log(m2)) / (libm::log(t1) - libm::log(t2));
    let f_const = m1 / (n * libm::pow(t1, n));
    let rho_0 = WGS84_A * f_const * libm::pow(t0, n);
    let dy = rho_0 - y_m;
    let rho = libm::copysign(libm::hypot(x_m, dy), n);
    let theta = libm::atan2(x_m, dy);
    let t = libm::pow(rho / (WGS84_A * f_const), 1.0 / n);
    let mut phi = 0.5 * PI - 2.0 * libm::atan(t);
    for _ in 0..6 {
        let esin = e * libm::sin(phi);
        phi = 0.5 * PI - 2.0 * libm::atan(t * libm::pow((1.0 - esin) / (1.0 + esin), 0.5 * e));
    }
    let lam = lam_0 + theta / n;
    (lam.to_degrees(), phi.to_degrees())
}

fn lcc_mt(phi: f64, e: f64, e2: f64) -> (f64, f64) {
    let sin_phi = libm::sin(phi);
    let m = libm::cos(phi) / libm::sqrt(1.0 - e2 * sin_phi * sin_phi);
    let esin = e * sin_phi;
    let t = libm::tan(0.25 * PI - 0.5 * phi) / libm::pow((1.0 - esin) / (1.0 + esin), 0.5 * e);
    (m, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enu_roundtrip_empire_state() {
        let origin = (-73.985_7, 40.748_4, 15.0);
        let enu = geodetic_to_enu(-73.984_5, 40.749_3, 396.0, origin);
        assert!((enu[0] - 101.2).abs() < 2.0);
        assert!((enu[1] - 100.0).abs() < 2.0);
        assert!((enu[2] - 381.0).abs() < 2.0);

        let mat = enu_to_ecef_matrix(origin.0, origin.1, origin.2);
        let ecef_from_mat = [
            mat[0] * enu[0] + mat[4] * enu[1] + mat[8] * enu[2] + mat[12],
            mat[1] * enu[0] + mat[5] * enu[1] + mat[9] * enu[2] + mat[13],
            mat[2] * enu[0] + mat[6] * enu[1] + mat[10] * enu[2] + mat[14],
        ];
        let ecef_direct = geodetic_to_ecef(-73.984_5, 40.749_3, 396.0);
        assert!((ecef_from_mat[0] - ecef_direct[0]).abs() < 1e-4);
        assert!((ecef_from_mat[1] - ecef_direct[1]).abs() < 1e-4);
        assert!((ecef_from_mat[2] - ecef_direct[2]).abs() < 1e-4);
    }

    #[test]
    fn epsg_2263_empire_state_check() {
        // Empire State Building approximate NY Long Island State Plane ftUS (~988212, ~211955)
        let (lon, lat) = ny_long_island_ft_to_wgs84(988_212.0, 211_955.0);
        assert!((lon - (-73.985_7)).abs() < 0.002, "lon={lon}");
        assert!((lat - 40.748_4).abs() < 0.002, "lat={lat}");
    }
}
