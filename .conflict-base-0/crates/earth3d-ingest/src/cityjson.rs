//! Pure-Rust CityJSON 1.1/2.0 and `CityJSONSequence` (`.city.jsonl` from `roofer` / 3DBAG) reader.
//!
//! Vertices are converted to WGS84 lon/lat using `metadata.referenceSystem`; a file without
//! one is accepted only when its coordinates are already degrees.

mod frame;
mod geometry;
mod schema;
#[cfg(test)]
mod tests;

use std::io::Read;
use std::path::Path;

use earth3d_core::{
    BuildingClass, BuildingRecord, RoofShape, SourceTier, assign_facade_style,
    style::RegionArchetype,
};

use self::frame::Frame;
use self::geometry::{select_best_geometry, triangulate_city_geom};
use self::schema::{CityJsonDoc, CityObject};
use crate::error::IngestError;

const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];
/// Upper bound on inflated input, so a corrupt or hostile archive cannot exhaust memory.
const MAX_DECOMPRESSED_BYTES: u64 = 1 << 30;

/// Reads a CityJSON (`.city.json`) or `CityJSONSequence` (`.city.jsonl`) file into [`BuildingRecord`]s.
///
/// Gzip-compressed input (as published by 3DBAG) is detected by its magic bytes.
///
/// # Errors
///
/// Returns [`IngestError`] on file I/O, JSON parsing failure, an unsupported
/// `metadata.referenceSystem`, or coordinates that are not valid under the declared (or
/// absent) CRS.
pub fn read_cityjson_file(path: &Path) -> Result<Vec<BuildingRecord>, IngestError> {
    let io_err = |source| IngestError::Io {
        path: path.to_path_buf(),
        source,
    };
    let bytes = std::fs::read(path).map_err(io_err)?;
    let text = if bytes.starts_with(&GZIP_MAGIC) {
        let mut text = String::new();
        flate2::read::GzDecoder::new(bytes.as_slice())
            .take(MAX_DECOMPRESSED_BYTES)
            .read_to_string(&mut text)
            .map_err(io_err)?;
        text
    } else {
        String::from_utf8(bytes).map_err(|err| IngestError::Json {
            context: path.display().to_string(),
            reason: err.to_string(),
        })?
    };
    read_cityjson_str(&text, &path.display().to_string())
}

/// Parses CityJSON or `CityJSONSequence` text; `context` names the source in error messages.
///
/// # Errors
///
/// Same conditions as [`read_cityjson_file`], minus file I/O.
pub fn read_cityjson_str(text: &str, context: &str) -> Result<Vec<BuildingRecord>, IngestError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if let Ok(doc) = serde_json::from_str::<CityJsonDoc>(trimmed) {
        let frame = Frame::from_header(&doc, context)?;
        return extract_doc_buildings(&doc, &frame, context);
    }

    // CityJSONSequence: first line is the metadata/transform header, the rest are features.
    let mut header = Frame::default();
    let mut out = Vec::new();
    for line in trimmed.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let doc: CityJsonDoc = serde_json::from_str(line).map_err(|err| IngestError::Json {
            context: context.to_string(),
            reason: err.to_string(),
        })?;
        let frame = Frame::from_header(&doc, context)?;
        if doc.city_objects.is_empty() && frame.declares_anything() {
            header = frame;
            continue;
        }
        out.extend(extract_doc_buildings(
            &doc,
            &frame.overlaid_on(&header),
            context,
        )?);
    }
    Ok(out)
}

fn extract_doc_buildings(
    doc: &CityJsonDoc,
    frame: &Frame,
    context: &str,
) -> Result<Vec<BuildingRecord>, IngestError> {
    let verts = frame.to_lon_lat_vertices(&doc.vertices, context)?;
    let mut out = Vec::new();
    for (id, obj) in &doc.city_objects {
        if !matches!(obj.obj_type.as_str(), "Building" | "BuildingPart") {
            continue;
        }
        let parent = obj.parents.first().and_then(|p| doc.city_objects.get(p));
        let attrs = Attributes {
            own: &obj.attributes,
            parent: parent.map(|p| &p.attributes),
        };
        let parent_id = obj.parents.first().cloned();
        if let Some(rec) = build_cityobject_record(id, parent_id, obj, &attrs, &verts) {
            out.push(rec);
        }
    }
    Ok(out)
}

/// Attribute lookup that falls back to the parent `Building`, because 3DBAG stores attributes
/// on the building and geometry on its `BuildingPart`s.
struct Attributes<'a> {
    own: &'a serde_json::Value,
    parent: Option<&'a serde_json::Value>,
}

impl Attributes<'_> {
    fn get(&self, key: &str) -> Option<&serde_json::Value> {
        self.own
            .get(key)
            .or_else(|| self.parent.and_then(|p| p.get(key)))
            .filter(|v| !v.is_null())
    }

    fn f64(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(serde_json::Value::as_f64)
    }
}

fn build_cityobject_record(
    id: &str,
    parent_id: Option<String>,
    obj: &CityObject,
    attrs: &Attributes<'_>,
    verts: &[[f64; 3]],
) -> Option<BuildingRecord> {
    let geom = select_best_geometry(&obj.geometry)?;
    let tri = triangulate_city_geom(geom, verts)?;
    let (ground_z, height_m) = vertical_extent(attrs, tri.min_z, tri.max_z);
    let center = tri.footprint.centroid()?;
    let (facade_style_id, floor_height_m) = assign_facade_style(
        BuildingClass::Unknown,
        height_m,
        tri.footprint.area_m2(),
        None,
        None,
        RegionArchetype::from_lon_lat(center.lon, center.lat),
    );
    let num_floors = attrs
        .get("b3_bouwlagen")
        .and_then(serde_json::Value::as_u64)
        .and_then(|n| u16::try_from(n).ok())
        .filter(|&n| n > 0);
    Some(BuildingRecord {
        id: id.to_string(),
        is_part: parent_id.is_some() || obj.obj_type == "BuildingPart",
        parent_id,
        has_parts: false,
        tier: SourceTier::Tier2LidarRoofer,
        source: "cityjson-lod2".to_string(),
        footprint: tri.footprint,
        height_m,
        min_height_m: 0.0,
        ground_elev_m: ground_z as f32,
        skirt_depth_m: 3.0,
        num_floors,
        floor_height_m,
        roof_shape: RoofShape::Flat,
        roof_height_m: 0.0,
        roof_direction_deg: None,
        roof_rgb: [132, 128, 124],
        facade_rgb: None,
        facade_style_id,
        class: BuildingClass::Unknown,
        explicit_lod2: Some(tri.mesh),
    })
}

/// Returns `(ground elevation, building height)` in metres, preferring 3DBAG's surveyed
/// ground level and roof maximum over the mesh extent.
fn vertical_extent(attrs: &Attributes<'_>, min_z: f64, max_z: f64) -> (f64, f32) {
    let ground = attrs.f64("b3_h_maaiveld").unwrap_or(min_z);
    let height = if let Some(top) = attrs.f64("b3_h_dak_max") {
        top - ground
    } else if let Some(measured) = attrs.f64("measuredHeight") {
        measured - min_z
    } else {
        max_z - ground
    };
    let floor = if attrs.get("measuredHeight").is_some() || attrs.get("b3_h_dak_max").is_some() {
        1.0
    } else {
        2.0
    };
    (ground, height.max(floor) as f32)
}
