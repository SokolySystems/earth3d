//! Streaming CityGML XML reader via `quick-xml`, supporting EPSG:2263 (NYC 3D), WGS84, and any
//! CRS declared on `gml:Envelope@srsName` that [`earth3d_core::Crs`] can invert.

mod delivery;
#[cfg(test)]
mod tests;
mod triangulate;

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use earth3d_core::{
    BuildingClass, BuildingRecord, Crs, CrsError, FootprintPolygon, GeoBbox, Lod2Mesh, LonLat,
    MeshSurfaceKind, RoofShape, SourceProvenance, SourceTier, assign_facade_style,
    style::RegionArchetype,
};
use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use crate::error::IngestError;
use crate::http_cache::HttpCache;
use delivery::fetch_matching_da_gmls;
use triangulate::triangulate_polygon;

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

#[derive(Default)]
struct ParseState {
    in_building: bool,
    current_id: String,
    bin_id: Option<String>,
    current_kind: MeshSurfaceKind,
    in_polygon: bool,
    in_interior: bool,
    in_pos_list: bool,
    in_height: bool,
    in_bin_attr: bool,
    in_attr_val: bool,
    text_buf: String,
    measured_height_m: Option<f32>,
    poly_ext: Option<Vec<[f64; 3]>>,
    poly_holes: Vec<Vec<[f64; 3]>>,
    vertices: Vec<[f64; 3]>,
    triangles: Vec<[u32; 3]>,
    kinds: Vec<MeshSurfaceKind>,
    ground_ring: Option<Vec<LonLat>>,
    min_z: f64,
    max_z: f64,
}

impl ParseState {
    fn reset_building(&mut self, id: String) {
        self.in_building = true;
        self.current_id = id;
        self.bin_id = None;
        self.current_kind = MeshSurfaceKind::Wall;
        self.in_polygon = false;
        self.in_interior = false;
        self.in_bin_attr = false;
        self.in_attr_val = false;
        self.measured_height_m = None;
        self.poly_ext = None;
        self.poly_holes.clear();
        self.vertices.clear();
        self.triangles.clear();
        self.kinds.clear();
        self.ground_ring = None;
        self.min_z = f64::INFINITY;
        self.max_z = f64::NEG_INFINITY;
    }

    fn finish_building(&mut self) -> Option<BuildingRecord> {
        self.in_building = false;
        if self.triangles.is_empty() {
            return None;
        }
        let exterior = self.ground_ring.take()?;
        let footprint = FootprintPolygon {
            exterior,
            interiors: Vec::new(),
        };
        let center = footprint.centroid()?;
        let ground_elev_m = if self.min_z.is_finite() {
            self.min_z as f32
        } else {
            0.0
        };
        let height_m = self
            .measured_height_m
            .unwrap_or_else(|| (self.max_z - self.min_z).max(2.0) as f32);
        let (facade_style_id, floor_height_m) = assign_facade_style(
            BuildingClass::Unknown,
            height_m,
            footprint.area_m2(),
            None,
            None,
            RegionArchetype::from_lon_lat(center.lon, center.lat),
        );
        let id = self
            .bin_id
            .take()
            .filter(|b| !b.is_empty())
            .map_or_else(|| self.current_id.clone(), |b| format!("nyc_bin_{b}"));
        Some(BuildingRecord {
            id,
            parent_id: None,
            is_part: false,
            has_parts: false,
            tier: SourceTier::Tier1MunicipalLod2,
            source: "nyc-citygml-3d".to_string(),
            footprint,
            height_m,
            min_height_m: 0.0,
            ground_elev_m,
            skirt_depth_m: 3.0,
            num_floors: None,
            floor_height_m,
            roof_shape: RoofShape::Flat,
            roof_height_m: 0.0,
            roof_direction_deg: None,
            roof_rgb: [132, 128, 124],
            facade_rgb: None,
            facade_style_id,
            class: BuildingClass::Unknown,
            explicit_lod2: Some(Lod2Mesh {
                vertices: std::mem::take(&mut self.vertices),
                triangles: std::mem::take(&mut self.triangles),
                surface_kinds: std::mem::take(&mut self.kinds),
            }),
        })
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
    read_citygml_reader(BufReader::new(file), crs, None)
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
        let chunk = read_citygml_reader(BufReader::new(entry), crs, Some(bbox))?;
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
        let chunk =
            read_citygml_reader(BufReader::new(file), CityGmlCrs::Epsg2263Feet, Some(bbox))?;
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

fn read_citygml_reader<R: BufRead>(
    buf_reader: R,
    crs: CityGmlCrs,
    filter_bbox: Option<GeoBbox>,
) -> Result<Vec<BuildingRecord>, IngestError> {
    let assumed = crs;
    let mut crs = crs.resolve()?;
    let mut reader = Reader::from_reader(buf_reader);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut state = ParseState::default();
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
                if state.in_pos_list || state.in_height || state.in_attr_val {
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

fn handle_start(
    name: &str,
    e: &quick_xml::events::BytesStart<'_>,
    state: &mut ParseState,
    seq: &mut usize,
) {
    match name {
        "Building" => {
            *seq = seq.wrapping_add(1);
            let bid = attr_value(e, "id").unwrap_or_else(|| format!("gml_{seq}"));
            state.reset_building(bid);
        }
        "stringAttribute" if state.in_building && state.bin_id.is_none() => {
            state.in_bin_attr = attr_value(e, "name").as_deref() == Some("BIN");
        }
        "value" if state.in_bin_attr => {
            state.in_attr_val = true;
            state.text_buf.clear();
        }
        "RoofSurface" if state.in_building => state.current_kind = MeshSurfaceKind::Roof,
        "WallSurface" if state.in_building => state.current_kind = MeshSurfaceKind::Wall,
        "GroundSurface" if state.in_building => state.current_kind = MeshSurfaceKind::Ground,
        "Polygon" if state.in_building => {
            state.in_polygon = true;
            state.in_interior = false;
            state.poly_ext = None;
            state.poly_holes.clear();
        }
        "interior" if state.in_polygon => state.in_interior = true,
        "exterior" if state.in_polygon => state.in_interior = false,
        "posList" if state.in_building => {
            state.in_pos_list = true;
            state.text_buf.clear();
        }
        "measuredHeight" if state.in_building => {
            state.in_height = true;
            state.text_buf.clear();
        }
        _ => {}
    }
}

fn attr_value(e: &quick_xml::events::BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|attr| local_name(attr.key.as_ref()) == key)
        .map(|attr| String::from_utf8_lossy(&attr.value).to_string())
}

fn handle_end(
    name: &str,
    crs: &Crs,
    filter_bbox: Option<GeoBbox>,
    state: &mut ParseState,
    out: &mut Vec<BuildingRecord>,
) {
    match name {
        "value" if state.in_attr_val => {
            state.in_attr_val = false;
            state.bin_id = Some(std::mem::take(&mut state.text_buf).trim().to_string());
        }
        "stringAttribute" if state.in_bin_attr => state.in_bin_attr = false,
        "interior" if state.in_polygon => state.in_interior = false,
        "posList" if state.in_pos_list => {
            state.in_pos_list = false;
            let text = std::mem::take(&mut state.text_buf);
            push_ring(&text, crs, state);
        }
        "Polygon" if state.in_polygon => {
            state.in_polygon = false;
            if let Some(ext) = state.poly_ext.take() {
                triangulate_polygon(
                    &ext,
                    &state.poly_holes,
                    state.current_kind,
                    &mut state.vertices,
                    &mut state.triangles,
                    &mut state.kinds,
                );
            }
            state.poly_holes.clear();
        }
        "measuredHeight" if state.in_height => {
            state.in_height = false;
            if let Ok(val) = state.text_buf.trim().parse::<f64>() {
                state.measured_height_m = Some((val * crs.length_unit_to_metres()) as f32);
            }
            state.text_buf.clear();
        }
        "Building" if state.in_building => {
            if let Some(rec) = state.finish_building()
                && filter_bbox
                    .and_then(|fb| rec.footprint.bbox().map(|b| b.intersects(&fb)))
                    .unwrap_or(true)
            {
                out.push(rec);
            }
        }
        _ => {}
    }
}

fn push_ring(text: &str, crs: &Crs, state: &mut ParseState) {
    let nums: Vec<f64> = text
        .split_whitespace()
        .filter_map(|t| t.parse::<f64>().ok())
        .collect();
    if nums.len() < 9 {
        return;
    }
    let mut ring = Vec::with_capacity(nums.len() / 3);
    for &[x, y, z] in nums.as_chunks::<3>().0 {
        let (lon, lat) = crs.to_lon_lat(x, y);
        let elev_m = z * crs.length_unit_to_metres();
        state.min_z = state.min_z.min(elev_m);
        state.max_z = state.max_z.max(elev_m);
        ring.push([lon, lat, elev_m]);
    }
    if ring.len() < 3 {
        return;
    }
    if (state.current_kind == MeshSurfaceKind::Ground || state.ground_ring.is_none())
        && !state.in_interior
    {
        state.ground_ring = Some(
            ring.iter()
                .map(|p| LonLat {
                    lon: p[0],
                    lat: p[1],
                })
                .collect(),
        );
    }
    if state.in_polygon {
        if state.in_interior {
            state.poly_holes.push(ring);
        } else if state.poly_ext.is_none() {
            state.poly_ext = Some(ring);
        }
    } else {
        triangulate_polygon(
            &ring,
            &[],
            state.current_kind,
            &mut state.vertices,
            &mut state.triangles,
            &mut state.kinds,
        );
    }
}
