//! Shared local route input for the CLI and native Simulate panel.
use super::{PublishError, Waypoint, reject};
use serde::Deserialize;
use std::{fs::File, io::Read, path::Path};

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Line {
    LineString { coordinates: Vec<Vec<f64>> },
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Input {
    Feature { geometry: Line },
    LineString { coordinates: Vec<Vec<f64>> },
}

/// Read a local GeoJSON LineString or Feature without retaining its properties.
/// Positions contain longitude, latitude and optional ellipsoid height in metres.
///
/// # Errors
///
/// Fails on unreadable files, malformed coordinates or a non-line geometry.
pub fn read_geojson_blocking(path: &Path) -> Result<Vec<Waypoint>, PublishError> {
    let file = File::open(path).map_err(|source| super::super::io(path, source))?;
    let mut raw = Vec::new();
    let limit = super::super::super::MAX_METADATA_BYTES;
    file.take(limit + 1)
        .read_to_end(&mut raw)
        .map_err(|e| super::super::io(path, e))?;
    if raw.len() as u64 > limit {
        return Err(reject("route exceeds metadata budget"));
    }
    let route: Input = serde_json::from_slice(&raw)
        .map_err(|_| reject("expected a GeoJSON LineString or LineString Feature"))?;
    let coordinates = match route {
        Input::Feature {
            geometry: Line::LineString { coordinates },
        }
        | Input::LineString { coordinates } => coordinates,
    };
    if coordinates.len() < 2 {
        return Err(reject("need at least two route positions"));
    }
    coordinates
        .iter()
        .map(|position| {
            let [lon, lat, altitude @ ..] = position.as_slice() else {
                return Err(reject("missing longitude or latitude"));
            };
            if !(-180. ..=180.).contains(lon) || !(-90. ..=90.).contains(lat) {
                return Err(reject("invalid longitude or latitude"));
            }
            if altitude.len() > 1 {
                return Err(reject("too many position ordinates"));
            }
            Ok(Waypoint {
                lon_deg: *lon,
                lat_deg: *lat,
                altitude_m: altitude.first().copied(),
            })
        })
        .collect()
}
