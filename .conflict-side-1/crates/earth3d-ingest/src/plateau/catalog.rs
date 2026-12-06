//! Building-file listing of the PLATEAU data catalogue for an area, and the standard
//! grid-square ("mesh") codes its files are cut by.

use earth3d_core::GeoBbox;
use serde::Deserialize;

use super::error::PlateauError;

/// One CityGML building file: the buildings of one municipality inside one grid square.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct MeshFile {
    /// Standard grid-square code the file covers.
    pub(super) mesh_code: String,
    /// Municipality code (JIS X 0402) of the dataset the file belongs to.
    pub(super) city_code: String,
    /// Municipality name as published.
    pub(super) city_name: String,
    /// Dataset edition year, when the catalogue states one.
    pub(super) year: Option<u64>,
    /// Download URL of the `.gml` file.
    pub(super) url: String,
}

#[derive(Deserialize)]
struct Listing {
    #[serde(default)]
    cities: Vec<City>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct City {
    city_code: String,
    #[serde(default)]
    city_name: String,
    #[serde(default)]
    year: serde_json::Value,
    #[serde(default)]
    files: Files,
}

#[derive(Default, Deserialize)]
struct Files {
    #[serde(default)]
    bldg: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    code: String,
    url: String,
}

/// Catalogue query listing every CityGML file whose grid square touches `bbox`.
pub(super) fn listing_url(catalog_url: &str, bbox: GeoBbox) -> String {
    format!(
        "{}/r:{},{},{},{}",
        catalog_url.trim_end_matches('/'),
        bbox.min_lon,
        bbox.min_lat,
        bbox.max_lon,
        bbox.max_lat
    )
}

/// Building files of a catalogue listing that can hold buildings inside `bbox`, in a stable
/// order.
///
/// Every municipality's file of a grid square is kept: a square on a boundary is split
/// between its municipalities, each file holding only that municipality's buildings.
pub(super) fn building_files(
    listing_json: &str,
    url: &str,
    bbox: GeoBbox,
) -> Result<Vec<MeshFile>, PlateauError> {
    let listing: Listing =
        serde_json::from_str(listing_json).map_err(|err| PlateauError::Catalog {
            url: url.to_string(),
            reason: err.to_string(),
        })?;
    let mut files: Vec<MeshFile> = listing
        .cities
        .into_iter()
        .flat_map(|city| {
            let year = city.year.as_u64();
            let (code, name) = (city.city_code, city.city_name);
            city.files.bldg.into_iter().map(move |file| MeshFile {
                mesh_code: file.code,
                city_code: code.clone(),
                city_name: name.clone(),
                year,
                url: file.url,
            })
        })
        // A code this reader cannot place is kept: skipping it could only lose buildings.
        .filter(|file| mesh_bounds(&file.mesh_code).is_none_or(|b| b.intersects(&bbox)))
        .collect();
    files.sort();
    files.dedup_by(|a, b| a.url == b.url);
    Ok(files)
}

/// Area of a second-level (6-digit, 5′ × 7.5′) or third-level (8-digit, 30″ × 45″) standard
/// grid square (JIS X 0410).
pub(super) fn mesh_bounds(code: &str) -> Option<GeoBbox> {
    let digits: Vec<f64> = code
        .chars()
        .map(|c| c.to_digit(10).map(f64::from))
        .collect::<Option<_>>()?;
    let d = |i: usize| digits.get(i).copied();
    let mut lat = (d(0)? * 10.0 + d(1)?) / 1.5 + d(4)? / 12.0;
    let mut lon = 100.0 + d(2)? * 10.0 + d(3)? + d(5)? / 8.0;
    let (lat_span, lon_span) = match digits.len() {
        6 => (1.0 / 12.0, 1.0 / 8.0),
        8 => {
            lat += d(6)? / 120.0;
            lon += d(7)? / 80.0;
            (1.0 / 120.0, 1.0 / 80.0)
        }
        _ => return None,
    };
    GeoBbox::new(lon, lat, lon + lon_span, lat + lat_span)
}
