//! Pure-Rust CityJSON 1.1/2.0 and `CityJSONSequence` (`.city.jsonl` from `roofer` / 3DBAG) reader.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use earth3d_core::{
    BuildingClass, BuildingRecord, FootprintPolygon, Lod2Mesh, LonLat, MeshSurfaceKind, RoofShape,
    SourceTier, assign_facade_style, style::RegionArchetype,
};
use serde::Deserialize;

use crate::error::IngestError;

#[derive(Debug, Deserialize)]
struct CityJsonDoc {
    #[serde(default)]
    transform: Option<CityTransform>,
    #[serde(default)]
    vertices: Vec<[f64; 3]>,
    #[serde(rename = "CityObjects", default)]
    city_objects: std::collections::HashMap<String, CityObject>,
}

#[derive(Debug, Deserialize)]
struct CityTransform {
    scale: [f64; 3],
    translate: [f64; 3],
}

#[derive(Debug, Deserialize)]
struct CityObject {
    #[serde(rename = "type")]
    obj_type: String,
    #[serde(default)]
    attributes: serde_json::Value,
    #[serde(default)]
    geometry: Vec<CityGeometry>,
}

#[derive(Debug, Deserialize)]
struct CityGeometry {
    #[serde(rename = "type")]
    geom_type: String,
    #[serde(default)]
    lod: serde_json::Value,
    #[serde(default)]
    boundaries: serde_json::Value,
    #[serde(default)]
    semantics: Option<CitySemantics>,
}

#[derive(Debug, Deserialize)]
struct CitySemantics {
    #[serde(default)]
    surfaces: Vec<SemanticSurface>,
    #[serde(default)]
    values: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct SemanticSurface {
    #[serde(rename = "type")]
    surf_type: String,
}

/// Reads a CityJSON (`.city.json`) or `CityJSONSequence` (`.city.jsonl`) file into [`BuildingRecord`]s.
///
/// # Errors
///
/// Returns [`IngestError`] on file I/O or JSON parsing failure.
pub fn read_cityjson_file(path: &Path) -> Result<Vec<BuildingRecord>, IngestError> {
    let raw = std::fs::read_to_string(path).map_err(|source| IngestError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if let Ok(doc) = serde_json::from_str::<CityJsonDoc>(trimmed) {
        return Ok(extract_doc_buildings(&doc, None));
    }

    // CityJSONSequence: first line is metadata/transform header, subsequent lines are CityJSONFeature objects
    let file = File::open(path).map_err(|source| IngestError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let reader = BufReader::new(file);
    let mut header_transform: Option<CityTransform> = None;
    let mut out = Vec::new();
    for line_res in reader.lines() {
        let line = line_res.map_err(|source| IngestError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let line_trim = line.trim();
        if line_trim.is_empty() {
            continue;
        }
        let doc: CityJsonDoc =
            serde_json::from_str(line_trim).map_err(|err| IngestError::Json {
                context: path.display().to_string(),
                reason: err.to_string(),
            })?;
        if doc.city_objects.is_empty() && doc.transform.is_some() {
            header_transform = doc.transform;
            continue;
        }
        out.extend(extract_doc_buildings(&doc, header_transform.as_ref()));
    }
    Ok(out)
}

fn extract_doc_buildings(
    doc: &CityJsonDoc,
    fallback_transform: Option<&CityTransform>,
) -> Vec<BuildingRecord> {
    let tx = doc.transform.as_ref().or(fallback_transform);
    let scaled_verts: Vec<[f64; 3]> = doc
        .vertices
        .iter()
        .map(|v| match tx {
            Some(t) => [
                v[0] * t.scale[0] + t.translate[0],
                v[1] * t.scale[1] + t.translate[1],
                v[2] * t.scale[2] + t.translate[2],
            ],
            None => *v,
        })
        .collect();

    let mut out = Vec::new();
    for (id, obj) in &doc.city_objects {
        if !matches!(obj.obj_type.as_str(), "Building" | "BuildingPart") {
            continue;
        }
        if let Some(rec) = build_cityobject_record(id, obj, &scaled_verts) {
            out.push(rec);
        }
    }
    out
}

fn build_cityobject_record(
    id: &str,
    obj: &CityObject,
    verts: &[[f64; 3]],
) -> Option<BuildingRecord> {
    let geom = select_best_geometry(&obj.geometry)?;
    let (mesh, min_z, max_z, footprint) = triangulate_city_geom(geom, verts)?;
    let height_m = obj
        .attributes
        .get("measuredHeight")
        .or_else(|| obj.attributes.get("b3_h_dak_max"))
        .and_then(|v| v.as_f64())
        .map(|v| (v - min_z).max(1.0) as f32)
        .unwrap_or_else(|| (max_z - min_z).max(2.0) as f32);
    let center = footprint.centroid()?;
    let (facade_style_id, floor_height_m) = assign_facade_style(
        BuildingClass::Unknown,
        height_m,
        footprint.area_m2(),
        None,
        None,
        RegionArchetype::from_lon_lat(center.lon, center.lat),
    );
    Some(BuildingRecord {
        id: id.to_string(),
        parent_id: None,
        is_part: obj.obj_type == "BuildingPart",
        has_parts: false,
        tier: SourceTier::Tier2LidarRoofer,
        source: "cityjson-lod2".to_string(),
        footprint,
        height_m,
        min_height_m: 0.0,
        ground_elev_m: min_z as f32,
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
        explicit_lod2: Some(mesh),
    })
}

fn select_best_geometry(geoms: &[CityGeometry]) -> Option<&CityGeometry> {
    geoms.iter().max_by_key(|g| {
        let lod_score = match &g.lod {
            serde_json::Value::String(s) => (s.parse::<f64>().unwrap_or(1.0) * 10.0) as i32,
            serde_json::Value::Number(n) => (n.as_f64().unwrap_or(1.0) * 10.0) as i32,
            _ => 10,
        };
        let type_score = i32::from(g.geom_type == "Solid" || g.geom_type == "MultiSurface");
        lod_score.saturating_mul(10).saturating_add(type_score)
    })
}

fn triangulate_city_geom(
    geom: &CityGeometry,
    verts: &[[f64; 3]],
) -> Option<(Lod2Mesh, f64, f64, FootprintPolygon)> {
    let mut surfaces: Vec<(&serde_json::Value, MeshSurfaceKind)> = Vec::new();
    collect_surfaces(
        geom.geom_type.as_str(),
        &geom.boundaries,
        geom.semantics.as_ref(),
        &mut surfaces,
    );
    if surfaces.is_empty() {
        return None;
    }

    let mut mesh_verts: Vec<[f64; 3]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    let mut kinds: Vec<MeshSurfaceKind> = Vec::new();
    let mut ground_ring: Option<Vec<LonLat>> = None;
    let mut min_z = f64::INFINITY;
    let mut max_z = f64::NEG_INFINITY;

    for (face_val, kind) in surfaces {
        append_city_face(
            face_val,
            kind,
            verts,
            &mut mesh_verts,
            &mut triangles,
            &mut kinds,
            &mut ground_ring,
            &mut min_z,
            &mut max_z,
        );
    }

    let footprint = FootprintPolygon {
        exterior: ground_ring?,
        interiors: Vec::new(),
    };
    if triangles.is_empty() {
        return None;
    }
    Some((
        Lod2Mesh {
            vertices: mesh_verts,
            triangles,
            surface_kinds: kinds,
        },
        min_z,
        max_z,
        footprint,
    ))
}

#[allow(clippy::too_many_arguments)]
fn append_city_face(
    face_val: &serde_json::Value,
    kind: MeshSurfaceKind,
    verts: &[[f64; 3]],
    mesh_verts: &mut Vec<[f64; 3]>,
    triangles: &mut Vec<[u32; 3]>,
    kinds: &mut Vec<MeshSurfaceKind>,
    ground_ring: &mut Option<Vec<LonLat>>,
    min_z: &mut f64,
    max_z: &mut f64,
) {
    let Some(outer_idx) = face_val
        .as_array()
        .and_then(|rings| rings.first())
        .and_then(|r| r.as_array())
    else {
        return;
    };
    let mut ring_pts = Vec::with_capacity(outer_idx.len());
    for idx_val in outer_idx {
        let Some(vi) = idx_val.as_u64().and_then(|u| usize::try_from(u).ok()) else {
            continue;
        };
        let Some(&pt) = verts.get(vi) else {
            continue;
        };
        *min_z = (*min_z).min(pt[2]);
        *max_z = (*max_z).max(pt[2]);
        ring_pts.push(pt);
    }
    if ring_pts.len() < 3 {
        return;
    }
    if kind == MeshSurfaceKind::Ground || ground_ring.is_none() {
        *ground_ring = Some(
            ring_pts
                .iter()
                .map(|p| LonLat {
                    lon: p[0],
                    lat: p[1],
                })
                .collect(),
        );
    }
    let Ok(base_idx) = u32::try_from(mesh_verts.len()) else {
        return;
    };
    mesh_verts.extend_from_slice(&ring_pts);
    for k in 1..ring_pts.len().saturating_sub(1) {
        if let (Ok(i1), Ok(i2)) = (u32::try_from(k), u32::try_from(k.wrapping_add(1)))
            && let (Some(a), Some(b)) = (base_idx.checked_add(i1), base_idx.checked_add(i2))
        {
            triangles.push([base_idx, a, b]);
            kinds.push(kind);
        }
    }
}

fn collect_surfaces<'a>(
    geom_type: &str,
    boundaries: &'a serde_json::Value,
    semantics: Option<&CitySemantics>,
    out: &mut Vec<(&'a serde_json::Value, MeshSurfaceKind)>,
) {
    match geom_type {
        "MultiSurface" | "CompositeSurface" => {
            let sem_vals = semantics.and_then(|s| s.values.as_array());
            if let Some(arr) = boundaries.as_array() {
                for (i, face) in arr.iter().enumerate() {
                    let kind = sem_vals
                        .and_then(|v| v.get(i))
                        .and_then(|idx| idx.as_u64())
                        .and_then(|u| usize::try_from(u).ok())
                        .and_then(|idx| semantics.and_then(|s| s.surfaces.get(idx)))
                        .map(|s| surface_kind_from_tag(&s.surf_type))
                        .unwrap_or(MeshSurfaceKind::Wall);
                    out.push((face, kind));
                }
            }
        }
        "Solid" => {
            if let Some(shells) = boundaries.as_array() {
                let sem_shells = semantics.and_then(|s| s.values.as_array());
                for (si, shell) in shells.iter().enumerate() {
                    let Some(faces) = shell.as_array() else {
                        continue;
                    };
                    let sem_faces = sem_shells
                        .and_then(|v| v.get(si))
                        .and_then(|v| v.as_array());
                    for (fi, face) in faces.iter().enumerate() {
                        let kind = sem_faces
                            .and_then(|v| v.get(fi))
                            .and_then(|idx| idx.as_u64())
                            .and_then(|u| usize::try_from(u).ok())
                            .and_then(|idx| semantics.and_then(|s| s.surfaces.get(idx)))
                            .map(|s| surface_kind_from_tag(&s.surf_type))
                            .unwrap_or(MeshSurfaceKind::Wall);
                        out.push((face, kind));
                    }
                }
            }
        }
        _ => {}
    }
}

fn surface_kind_from_tag(tag: &str) -> MeshSurfaceKind {
    match tag {
        "RoofSurface" => MeshSurfaceKind::Roof,
        "GroundSurface" => MeshSurfaceKind::Ground,
        "WallSurface" => MeshSurfaceKind::Wall,
        _ => MeshSurfaceKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cityjson_sample() {
        let sample = r#"{
          "type": "CityJSON",
          "version": "1.1",
          "transform": { "scale": [1.0, 1.0, 1.0], "translate": [0.0, 0.0, 0.0] },
          "vertices": [
            [-73.985, 40.748, 10.0],
            [-73.984, 40.748, 10.0],
            [-73.984, 40.749, 10.0],
            [-73.985, 40.749, 10.0],
            [-73.985, 40.748, 30.0],
            [-73.984, 40.748, 30.0],
            [-73.984, 40.749, 30.0],
            [-73.985, 40.749, 30.0]
          ],
          "CityObjects": {
            "bldg_1": {
              "type": "Building",
              "attributes": { "measuredHeight": 30.0 },
              "geometry": [{
                "type": "Solid",
                "lod": "2.2",
                "boundaries": [[
                  [[0, 1, 2, 3]],
                  [[4, 5, 6, 7]],
                  [[0, 1, 5, 4]]
                ]],
                "semantics": {
                  "surfaces": [
                    { "type": "GroundSurface" },
                    { "type": "RoofSurface" },
                    { "type": "WallSurface" }
                  ],
                  "values": [[0, 1, 2]]
                }
              }]
            }
          }
        }"#;
        let tmp = std::env::temp_dir().join("earth3d_test_city.json");
        std::fs::write(&tmp, sample).expect("write tmp");
        let recs = read_cityjson_file(&tmp).expect("parse cityjson");
        drop(std::fs::remove_file(&tmp));
        assert_eq!(recs.len(), 1);
        assert!(recs[0].explicit_lod2.is_some());
        assert!((recs[0].height_m - 20.0).abs() < 0.1);
    }
}
