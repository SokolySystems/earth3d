//! Streaming CityGML XML reader via `quick-xml`, supporting EPSG:2263 (NYC 3D), WGS84, and any
//! CRS declared on `gml:Envelope@srsName` that [`earth3d_core::Crs`] can invert.

mod delivery;
mod lod;
mod state;
#[cfg(test)]
mod tests;
mod triangulate;

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use earth3d_core::{BuildingRecord, Crs, CrsError, GeoBbox, SourceProvenance};
use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use crate::error::IngestError;
use crate::http_cache::HttpCache;
use delivery::fetch_matching_da_gmls;
use state::{ParseState, handle_end, handle_start};

const NYC_3D_GML_ZIP_URL: &str = "https://maps.nyc.gov/download/3dmodel/DA_WISE_GML.zip";

/// Coordinate system of input CityGML `gml:posList` tuples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CityGmlCrs {
    /// WGS84 `(lon, lat, elev_m)`.
    Wgs84,
    /// EPSG:2263 NAD83 / New York Long Island US survey feet `(x_ft, y_ft, z_ft)`.
    ///
    /// Used as the assumption for files that do not declare their own CRS; a projected or
    /// geographic `srsName` on `gml:Envelope` takes precedence.
    Epsg2263Feet,
    /// Any EPSG code supported by [`earth3d_core::Crs`], in its native axis order.
    Epsg(u32),
}

impl CityGmlCrs {
    fn resolve(self) -> Result<Crs, IngestError> {
        let crs = match self {
            Self::Wgs84 => Ok(Crs::lon_lat()),
            Self::Epsg2263Feet => Crs::from_epsg(2263),
            Self::Epsg(code) => Crs::from_epsg(code),
        };
        crs.map_err(|err| IngestError::CityGml(err.to_string()))
    }
}

/// How a producer lays buildings out in CityGML, which decides the geometry a record keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Dialect {
    /// Source id stamped on every record.
    pub(crate) source: &'static str,
    /// Buildings list several levels of detail side by side; the reader keeps the most
    /// detailed one and suffixes `source` with `-lod1` or `-lod2` accordingly.
    pub(crate) multi_lod: bool,
}

impl Dialect {
    /// One level of detail per building: every polygon is part of its mesh.
    pub(crate) const SINGLE_LOD: Self = Self {
        source: "nyc-citygml-3d",
        multi_lod: false,
    };
}

impl Default for Dialect {
    fn default() -> Self {
        Self::SINGLE_LOD
    }
}

/// Parses a CityGML file on disk into [`BuildingRecord`]s using streaming XML parsing.
///
/// # Errors
///
/// Returns [`IngestError`] if the file cannot be read or contains malformed XML.
pub fn read_citygml_file(path: &Path, crs: CityGmlCrs) -> Result<Vec<BuildingRecord>, IngestError> {
    let file = File::open(path).map_err(|source| IngestError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    read_citygml_reader(BufReader::new(file), crs, Dialect::SINGLE_LOD, None)
}

/// Streams `.gml` members inside a ZIP archive (such as NYC `DA_WISE_GML.zip`), filtering to `bbox`.
///
/// # Errors
///
/// Returns [`IngestError`] on archive I/O or XML parsing errors.
pub fn read_citygml_zip(
    zip_path: &Path,
    crs: CityGmlCrs,
    bbox: GeoBbox,
) -> Result<Vec<BuildingRecord>, IngestError> {
    let file = File::open(zip_path).map_err(|source| IngestError::Io {
        path: zip_path.to_path_buf(),
        source,
    })?;
    let mut archive =
        ZipArchive::new(file).map_err(|err| IngestError::CityGml(format!("ZIP open: {err}")))?;
    let mut out = Vec::new();
    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|err| IngestError::CityGml(format!("ZIP entry {idx}: {err}")))?;
        if !entry.name().to_ascii_lowercase().ends_with(".gml") {
            continue;
        }
        let chunk =
            read_citygml_reader(BufReader::new(entry), crs, Dialect::SINGLE_LOD, Some(bbox))?;
        out.extend(chunk);
    }
    Ok(out)
}

/// Range-fetches ONLY matching Delivery Area `.gml` members from NYC's CityGML ZIP for `bbox`.
///
/// # Errors
///
/// Returns [`IngestError`] if the archive index or matching `.gml` cannot be fetched/parsed.
pub fn fetch_nyc_citygml_3d(
    cache: &HttpCache,
    bbox: GeoBbox,
) -> Result<(Vec<BuildingRecord>, SourceProvenance), IngestError> {
    let gml_paths = fetch_matching_da_gmls(cache, NYC_3D_GML_ZIP_URL, bbox)?;
    let mut out = Vec::new();
    for path in &gml_paths {
        let file = File::open(path).map_err(|source| IngestError::Io {
            path: path.clone(),
            source,
        })?;
        let chunk = read_citygml_reader(
            BufReader::new(file),
            CityGmlCrs::Epsg2263Feet,
            Dialect::SINGLE_LOD,
            Some(bbox),
        )?;
        out.extend(chunk);
    }
    let prov = SourceProvenance {
        source: "nyc-citygml-3d".to_string(),
        license: "NYC Open Data Terms of Use".to_string(),
        reference: NYC_3D_GML_ZIP_URL.to_string(),
        feature_count: out.len(),
    };
    Ok((out, prov))
}

/// Streams buildings out of CityGML read from `buf_reader`, keeping those whose footprint
/// intersects `filter_bbox`.
pub(crate) fn read_citygml_reader<R: BufRead>(
    buf_reader: R,
    crs: CityGmlCrs,
    dialect: Dialect,
    filter_bbox: Option<GeoBbox>,
) -> Result<Vec<BuildingRecord>, IngestError> {
    let assumed = crs;
    let mut crs = crs.resolve()?;
    let mut reader = Reader::from_reader(buf_reader);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut state = ParseState::new(dialect);
    let mut out = Vec::new();
    let mut seq = 0_usize;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = local_name(e.name().as_ref());
                if name == "Envelope" {
                    crs = declared_crs(e, assumed, crs)?;
                }
                handle_start(&name, e, &mut state, &mut seq);
            }
            Ok(Event::Text(ref e)) => {
                if state.wants_text() {
                    let txt = e
                        .decode()
                        .map_err(|err| IngestError::CityGml(err.to_string()))?;
                    state.text_buf.push_str(&txt);
                }
            }
            Ok(Event::End(ref e)) => {
                let name = local_name(e.name().as_ref());
                handle_end(&name, &crs, filter_bbox, &mut state, &mut out);
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(IngestError::CityGml(err.to_string())),
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

/// Applies the CRS declared on `gml:Envelope@srsName`, keeping `current` when none is declared.
///
/// A caller that explicitly asked for WGS84 keeps it, because `EPSG:4326` posLists in the
/// wild are frequently lon/lat despite the EPSG lat/lon axis order.
fn declared_crs(
    envelope: &quick_xml::events::BytesStart<'_>,
    assumed: CityGmlCrs,
    current: Crs,
) -> Result<Crs, IngestError> {
    let Some(srs_name) = attr_value(envelope, "srsName") else {
        return Ok(current);
    };
    if assumed == CityGmlCrs::Wgs84 {
        return Ok(current);
    }
    match Crs::parse(&srs_name) {
        Ok(declared) => Ok(declared),
        Err(CrsError::Unparseable(_)) => Ok(current),
        Err(err @ CrsError::UnknownEpsg(_)) => Err(IngestError::CityGml(format!(
            "gml:Envelope srsName {srs_name:?}: {err}"
        ))),
    }
}

fn local_name(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    s.rsplit(':').next().unwrap_or(&s).to_string()
}

fn attr_value(e: &quick_xml::events::BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|attr| local_name(attr.key.as_ref()) == key)
        .map(|attr| String::from_utf8_lossy(&attr.value).to_string())
}
