//! Project PLATEAU (Japan, MLIT) buildings: the data catalogue lists the CityGML building
//! files whose grid squares touch an area, each file is downloaded once through
//! [`HttpCache`], and the shared CityGML reader keeps LoD2 roof geometry where a building has
//! it and its LoD1 block otherwise.

mod catalog;
mod error;
mod terrain;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashSet};

use earth3d_core::{BuildingRecord, GeoBbox, SourceProvenance};
use rayon::prelude::*;

use self::catalog::{MeshFile, building_files, listing_url};
pub use self::error::PlateauError;
use crate::citygml::{CityGmlCrs, Dialect, read_citygml_reader};
use crate::http_cache::HttpCache;
use crate::raster::TerrariumDemSampler;

/// CityGML file listing endpoint of the PLATEAU VIEW data catalogue.
pub const PLATEAU_CATALOG_URL: &str = "https://api.plateauview.mlit.go.jp/datacatalog/citygml";

/// Terms stated by the PLATEAU site policy: Public Data License 1.0, under which the
/// Ministry also permits use on CC BY 4.0 terms.
const LICENSE: &str = "PDL 1.0 (CC BY 4.0 compatible)";
/// JGD2011 geographic 3D with elevation above Tokyo Bay mean sea level, in which PLATEAU
/// publishes coordinates as latitude, longitude, height.
const PLATEAU_EPSG: u32 = 6697;
const SOURCE: &str = "plateau";

const DIALECT: Dialect = Dialect {
    source: SOURCE,
    multi_lod: true,
};

/// Fetches PLATEAU buildings intersecting `bbox` from the catalogue at [`PLATEAU_CATALOG_URL`].
///
/// With `terrain`, each building is moved vertically to stand on that terrain model instead
/// of at its surveyed elevation, matching buildings of other sources seated on the same model.
///
/// # Errors
///
/// [`PlateauError::NoCoverage`] when the catalogue lists no building file for `bbox`, and
/// [`PlateauError`] for catalogue, download, or CityGML failures.
pub fn fetch_plateau_buildings(
    cache: &HttpCache,
    bbox: GeoBbox,
    terrain: Option<&TerrariumDemSampler>,
) -> Result<(Vec<BuildingRecord>, SourceProvenance), PlateauError> {
    fetch_plateau_buildings_from_catalog(cache, PLATEAU_CATALOG_URL, bbox, terrain)
}

/// Like [`fetch_plateau_buildings`] but with an explicit catalogue endpoint.
///
/// # Errors
///
/// Same as [`fetch_plateau_buildings`].
pub fn fetch_plateau_buildings_from_catalog(
    cache: &HttpCache,
    catalog_url: &str,
    bbox: GeoBbox,
    terrain: Option<&TerrariumDemSampler>,
) -> Result<(Vec<BuildingRecord>, SourceProvenance), PlateauError> {
    let url = listing_url(catalog_url, bbox);
    let files = building_files(&cache.get_text(&url)?, &url, bbox)?;
    if files.is_empty() {
        return Err(PlateauError::NoCoverage { bbox });
    }
    let per_file: Vec<Vec<BuildingRecord>> = files
        .par_iter()
        .map(|file| load_file(cache, file, bbox))
        .collect::<Result<_, _>>()?;
    let mut buildings = unique_buildings(per_file);

    let mut seated = String::new();
    if let Some(dem) = terrain {
        let centres: Vec<(f64, f64)> = buildings
            .iter()
            .filter_map(|b| b.footprint.centroid().map(|c| (c.lon, c.lat)))
            .collect();
        dem.prefetch_points(&centres);
        let s = terrain::seat_on_terrain(&mut buildings, |footprint| {
            dem.footprint_elevation_range_m(footprint)
                .map(|(lowest, _)| lowest)
        });
        seated = format!(
            "; {} seated on the terrain model (median shift {:+.1} m; {} held above and {} below a local terrain pit or spike)",
            s.moved, s.median_shift_m, s.held_above, s.held_below
        );
    }

    let lod2 = buildings.iter().filter(|b| has_lod2_roof(b)).count();
    let provenance = SourceProvenance {
        source: SOURCE.to_string(),
        license: LICENSE.to_string(),
        reference: format!(
            "{}; {lod2} buildings with LoD2 roofs, {} LoD1 blocks{seated}",
            describe(&files),
            buildings.len().saturating_sub(lod2)
        ),
        feature_count: buildings.len(),
    };
    Ok((buildings, provenance))
}

/// True when `building` came from PLATEAU with LoD2 roof and wall surfaces rather than as a
/// LoD1 block.
#[must_use]
pub fn has_lod2_roof(building: &BuildingRecord) -> bool {
    building.source == "plateau-lod2"
}

fn load_file(
    cache: &HttpCache,
    file: &MeshFile,
    bbox: GeoBbox,
) -> Result<Vec<BuildingRecord>, PlateauError> {
    let in_file = |source| PlateauError::File {
        mesh_code: file.mesh_code.clone(),
        url: file.url.clone(),
        source,
    };
    let reader = cache.open_gzip_cached(&file.url).map_err(in_file)?;
    read_citygml_reader(reader, CityGmlCrs::Epsg(PLATEAU_EPSG), DIALECT, Some(bbox))
        .map_err(in_file)
}

/// Flattens per-file buildings, keeping the first record of each `gml:id`.
///
/// Prefecture-wide datasets (the Tokyo wards) list the same grid-square file under every
/// ward it touches, so the same building arrives once per ward.
fn unique_buildings(per_file: Vec<Vec<BuildingRecord>>) -> Vec<BuildingRecord> {
    let mut seen = HashSet::new();
    per_file
        .into_iter()
        .flatten()
        .filter(|rec| seen.insert(rec.id.clone()))
        .collect()
}

/// Names the editions, municipalities and grid squares the buildings were read from.
fn describe(files: &[MeshFile]) -> String {
    let join = |set: BTreeSet<String>| set.into_iter().collect::<Vec<_>>().join(",");
    let years = join(
        files
            .iter()
            .filter_map(|f| f.year.map(|y| y.to_string()))
            .collect(),
    );
    let cities = join(
        files
            .iter()
            .map(|f| {
                format!("{} {}", f.city_code, f.city_name)
                    .trim()
                    .to_string()
            })
            .collect(),
    );
    let squares = join(files.iter().map(|f| f.mesh_code.clone()).collect());
    format!("Project PLATEAU {years}; {cities}; grid squares {squares}")
}
