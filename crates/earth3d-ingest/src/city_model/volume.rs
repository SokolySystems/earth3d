//! Bounding volumes of published tiles, reduced to the one form the planner compares with a
//! region's box and the index writes: a geographic region. A region is published as such; a
//! sphere or an oriented box is earth-centred, moves with the tile's transform, and gets the
//! smallest region this module can show to contain it.

use std::f64::consts::{FRAC_PI_2, PI};

use serde::Deserialize;

use super::frame::{ecef_to_geodetic, transform};

/// A tile's `boundingVolume` as published.
#[derive(Deserialize)]
pub(super) struct SourceVolume {
    region: Option<[f64; 6]>,
    sphere: Option<[f64; 4]>,
    #[serde(rename = "box")]
    oriented_box: Option<[f64; 12]>,
}

/// Shortest radius of curvature of the ellipsoid, which bounds how fast a surface of constant
/// height falls away from a tangent plane.
const MIN_CURVATURE_RADIUS_M: f64 = 6_335_000.0;

/// Largest ratio of a step in geodetic latitude to the same step in geocentric latitude.
const GEODETIC_PER_GEOCENTRIC: f64 = 1.007;

impl SourceVolume {
    /// `[west, south, east, north]` in radians and the height range in metres of a region
    /// containing the volume, for a tile whose accumulated transform is `world`. `None` when
    /// the volume names no form this module reads.
    pub(super) fn region(&self, world: &[f64; 16]) -> Option<[f64; 6]> {
        if let Some(region) = self.region {
            // A region is geographic by definition; tile transforms do not move it.
            return Some(region);
        }
        if let Some([x, y, z, radius]) = self.sphere {
            let centre = transform(world, [x, y, z]);
            return Some(around(centre, radius * largest_scale(world)));
        }
        self.oriented_box.map(|values| box_region(&values, world))
    }
}

/// Longest image of a unit axis under the matrix's linear part: the factor renderers scale a
/// bounding sphere's radius by.
fn largest_scale(m: &[f64; 16]) -> f64 {
    [0, 4, 8]
        .into_iter()
        .map(|i| {
            let at = |k: usize| m.get(i + k).copied().unwrap_or(0.0);
            (at(0).powi(2) + at(1).powi(2) + at(2).powi(2)).sqrt()
        })
        .fold(0.0, f64::max)
}

/// The linear part of `m` applied to a direction.
fn rotate(m: &[f64; 16], v: [f64; 3]) -> [f64; 3] {
    let origin = transform(m, [0.0; 3]);
    let moved = transform(m, v);
    [
        moved[0] - origin[0],
        moved[1] - origin[1],
        moved[2] - origin[2],
    ]
}

const WHOLE_GLOBE: [f64; 4] = [-PI, -FRAC_PI_2, PI, FRAC_PI_2];

/// Region containing every point within `radius` of `centre`.
fn around(centre: [f64; 3], radius: f64) -> [f64; 6] {
    let (lon, lat, height) = ecef_to_geodetic(centre);
    let (lon, lat) = (lon.to_radians(), lat.to_radians());
    let from_axis = centre[0].hypot(centre[1]);
    let from_centre = from_axis.hypot(centre[2]);
    // A ball that reaches the rotation axis spans every longitude, and its latitudes are
    // not worth bounding.
    let [west, south, east, north] = if radius >= from_axis {
        WHOLE_GLOBE
    } else {
        let d_lon = (radius / from_axis).asin();
        let d_lat = (radius / from_centre).asin() * GEODETIC_PER_GEOCENTRIC;
        [
            lon - d_lon,
            (lat - d_lat).max(-FRAC_PI_2),
            lon + d_lon,
            (lat + d_lat).min(FRAC_PI_2),
        ]
    };
    // Height above the ellipsoid changes by at most a metre per metre moved.
    [west, south, east, north, height - radius, height + radius]
}

/// Region containing an oriented box: a centre and three half-axis vectors, placed by `world`.
fn box_region(values: &[f64; 12], world: &[f64; 16]) -> [f64; 6] {
    let [cx, cy, cz, ax, ay, az, bx, by, bz, hx, hy, hz] = *values;
    let centre = transform(world, [cx, cy, cz]);
    let axes = [[ax, ay, az], [bx, by, bz], [hx, hy, hz]].map(|axis| rotate(world, axis));
    let reach: f64 = axes
        .iter()
        .map(|a| (a[0].powi(2) + a[1].powi(2) + a[2].powi(2)).sqrt())
        .sum();
    let ball = around(centre, reach);
    let from_axis = centre[0].hypot(centre[1]);
    if reach >= from_axis {
        return ball;
    }
    let mut region = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    let centre_lon = centre[1].atan2(centre[0]);
    for corner in 0..8_u8 {
        let mut point = centre;
        for (bit, axis) in axes.iter().enumerate() {
            let sign = if (corner >> bit) & 1 == 1 { 1.0 } else { -1.0 };
            for (p, a) in point.iter_mut().zip(axis) {
                *p += sign * a;
            }
        }
        let (lon, lat, height) = ecef_to_geodetic(point);
        // Longitudes are taken relative to the centre's so a box across the antimeridian
        // stays one interval.
        let lon = centre_lon + wrap(lon.to_radians() - centre_lon);
        region[0] = region[0].min(lon);
        region[1] = region[1].min(lat.to_radians());
        region[2] = region[2].max(lon);
        region[3] = region[3].max(lat.to_radians());
        region[4] = region[4].min(height);
        region[5] = region[5].max(height);
    }
    // Longitude, latitude and height are linear across a box only to first order, so their
    // extremes sit at corners up to a second-order term: the ground curving away under the
    // box. Height is convex in position, so its maximum is exactly at a corner.
    let diagonal = 2.0 * reach;
    let angular = 2.0 * (diagonal / (from_axis - reach)).powi(2);
    let sag = diagonal.powi(2) / (2.0 * MIN_CURVATURE_RADIUS_M);
    [
        (region[0] - angular).max(ball[0]),
        (region[1] - angular).max(ball[1]),
        (region[2] + angular).min(ball[2]),
        (region[3] + angular).min(ball[3]),
        (region[4] - sag).max(ball[4]),
        region[5],
    ]
}

/// An angle brought into `[-π, π]`.
fn wrap(angle: f64) -> f64 {
    (angle + PI).rem_euclid(2.0 * PI) - PI
}
