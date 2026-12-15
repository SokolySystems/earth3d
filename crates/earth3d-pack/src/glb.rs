//! Pure-Rust glTF 2.0 `.glb` encoder using `KHR_mesh_quantization` (16-bit positions, 8-bit normals).

use earth3d_geom::BuildingMesh;

use crate::error::PackError;

/// Statistics describing a quantized `.glb` payload.
#[derive(Clone, Debug)]
pub struct QuantizedGlbStats {
    /// Vertex count.
    pub vertex_count: usize,
    /// Triangle count.
    pub triangle_count: usize,
    /// Total `.glb` byte size.
    pub byte_len: usize,
}

pub(crate) struct PosBounds {
    pub(crate) min: [f32; 3],
    pub(crate) scale: [f32; 3],
}

/// Encodes `mesh` as a binary glTF 2.0 (`.glb`) using `KHR_mesh_quantization`.
///
/// # Errors
///
/// Returns [`PackError::Glb`] if the mesh is empty or invalid.
pub fn encode_glb_quantized(
    mesh: &BuildingMesh,
) -> Result<(Vec<u8>, QuantizedGlbStats), PackError> {
    encode(mesh, None)
}

/// Shared opaque surface properties for one batched, vertex-coloured landmark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LandmarkSurface {
    /// Perceptual roughness.
    pub roughness: f32,
    /// Metallic fraction.
    pub metallic: f32,
    /// Preserve back faces of thin structures.
    pub double_sided: bool,
}

/// Encodes a Y-up static landmark without procedural building attributes.
///
/// # Errors
///
/// Returns [`PackError::Glb`] for incomplete geometry or invalid indices.
pub fn encode_landmark_glb(
    mesh: &BuildingMesh,
    surface: LandmarkSurface,
) -> Result<Vec<u8>, PackError> {
    if mesh.positions.len() != mesh.normals.len()
        || mesh.positions.len() != mesh.colors.len()
        || !mesh.indices.len().is_multiple_of(3)
        || mesh
            .indices
            .iter()
            .any(|&i| i as usize >= mesh.positions.len())
    {
        return Err(PackError::Glb("inconsistent landmark attributes".into()));
    }
    encode(mesh, Some(surface)).map(|(bytes, _)| bytes)
}

fn encode(
    mesh: &BuildingMesh,
    surface: Option<LandmarkSurface>,
) -> Result<(Vec<u8>, QuantizedGlbStats), PackError> {
    if mesh.positions.is_empty() || mesh.indices.is_empty() {
        return Err(PackError::Glb(
            "cannot encode empty BuildingMesh".to_string(),
        ));
    }
    let v_count = mesh.positions.len();
    let mut bounds = compute_pos_bounds(&mesh.positions);
    if surface.is_some() {
        // Non-uniform node scale would rotate the baked normals of diagonal struts.
        bounds.scale = [bounds.scale.into_iter().fold(0.0, f32::max); 3];
    }

    let mut bin = Vec::new();
    let pos_off = bin.len();
    let (qmin, qmax) = write_quantized_positions(&mesh.positions, &bounds, &mut bin);
    let pos_len = bin.len() - pos_off;

    let norm_off = bin.len();
    write_quantized_normals(&mesh.normals, &mut bin);
    let norm_len = bin.len() - norm_off;

    let col_off = bin.len();
    for c in &mesh.colors {
        bin.extend_from_slice(c);
    }
    let col_len = bin.len() - col_off;

    let mut views = vec![
        (pos_off, pos_len, 8),
        (norm_off, norm_len, 4),
        (col_off, col_len, 4),
    ];
    if surface.is_none() {
        let uv_off = bin.len();
        write_quantized_uvs(&mesh.uvs, &mut bin);
        views.push((uv_off, bin.len() - uv_off, 4));
        let fid_off = bin.len();
        for &fid in &mesh.feature_ids {
            bin.extend_from_slice(&(fid as f32).to_le_bytes());
        }
        views.push((fid_off, bin.len() - fid_off, 4));
    }

    let idx_off = bin.len();
    let use_u16 = v_count <= 65_535;
    write_indices(&mesh.indices, use_u16, &mut bin)?;
    views.push((idx_off, bin.len() - idx_off, 0));
    pad_to_4(&mut bin, 0x00);

    let json_val = build_gltf_json(
        v_count,
        mesh.indices.len(),
        use_u16,
        bin.len(),
        &bounds,
        (qmin, qmax),
        &views,
        surface,
    );
    let mut json_bytes = json_val.to_string().into_bytes();
    pad_to_4(&mut json_bytes, 0x20);

    let glb = assemble_glb(&json_bytes, &bin)?;
    let stats = QuantizedGlbStats {
        vertex_count: v_count,
        triangle_count: mesh.indices.len() / 3,
        byte_len: glb.len(),
    };
    Ok((glb, stats))
}

fn write_indices(indices: &[u32], use_u16: bool, bin: &mut Vec<u8>) -> Result<(), PackError> {
    for &idx in indices {
        if use_u16 {
            let short = u16::try_from(idx)
                .map_err(|_| PackError::Glb("index overflow for u16".to_string()))?;
            bin.extend_from_slice(&short.to_le_bytes());
        } else {
            bin.extend_from_slice(&idx.to_le_bytes());
        }
    }
    Ok(())
}

pub(crate) fn compute_pos_bounds(positions: &[[f32; 3]]) -> PosBounds {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for p in positions {
        min[0] = min[0].min(p[0]);
        min[1] = min[1].min(p[1]);
        min[2] = min[2].min(p[2]);
        max[0] = max[0].max(p[0]);
        max[1] = max[1].max(p[1]);
        max[2] = max[2].max(p[2]);
    }
    let scale = [
        (max[0] - min[0]).max(0.001) / 32_767.0,
        (max[1] - min[1]).max(0.001) / 32_767.0,
        (max[2] - min[2]).max(0.001) / 32_767.0,
    ];
    PosBounds { min, scale }
}

pub(crate) fn write_quantized_positions(
    positions: &[[f32; 3]],
    bounds: &PosBounds,
    bin: &mut Vec<u8>,
) -> ([i16; 3], [i16; 3]) {
    let mut qmin = [i16::MAX; 3];
    let mut qmax = [i16::MIN; 3];
    for p in positions {
        let q0 = ((p[0] - bounds.min[0]) / bounds.scale[0])
            .round()
            .clamp(0.0, 32_767.0) as i16;
        let q1 = ((p[1] - bounds.min[1]) / bounds.scale[1])
            .round()
            .clamp(0.0, 32_767.0) as i16;
        let q2 = ((p[2] - bounds.min[2]) / bounds.scale[2])
            .round()
            .clamp(0.0, 32_767.0) as i16;
        qmin[0] = qmin[0].min(q0);
        qmin[1] = qmin[1].min(q1);
        qmin[2] = qmin[2].min(q2);
        qmax[0] = qmax[0].max(q0);
        qmax[1] = qmax[1].max(q1);
        qmax[2] = qmax[2].max(q2);
        bin.extend_from_slice(&q0.to_le_bytes());
        bin.extend_from_slice(&q1.to_le_bytes());
        bin.extend_from_slice(&q2.to_le_bytes());
        bin.extend_from_slice(&0_i16.to_le_bytes());
    }
    (qmin, qmax)
}

pub(crate) fn write_quantized_normals(normals: &[[f32; 3]], bin: &mut Vec<u8>) {
    for n in normals {
        let nx = (n[0] * 127.0).round().clamp(-127.0, 127.0) as i8;
        let ny = (n[1] * 127.0).round().clamp(-127.0, 127.0) as i8;
        let nz = (n[2] * 127.0).round().clamp(-127.0, 127.0) as i8;
        bin.push(nx as u8);
        bin.push(ny as u8);
        bin.push(nz as u8);
        bin.push(0);
    }
}

fn write_quantized_uvs(uvs: &[[f32; 2]], bin: &mut Vec<u8>) {
    for uv in uvs {
        let u = (uv[0] * 10.0).round().clamp(-32_767.0, 32_767.0) as i16;
        let v = (uv[1] * 10.0).round().clamp(-32_767.0, 32_767.0) as i16;
        bin.extend_from_slice(&u.to_le_bytes());
        bin.extend_from_slice(&v.to_le_bytes());
    }
}

fn build_gltf_accessors(
    v_count: usize,
    i_count: usize,
    use_u16: bool,
    (qmin, qmax): ([i16; 3], [i16; 3]),
    index: usize,
) -> serde_json::Value {
    let idx_comp = if use_u16 { 5123 } else { 5125 };
    let mut accessors = vec![
        serde_json::json!({
            "bufferView": 0, "componentType": 5122, "count": v_count, "type": "VEC3",
            "min": qmin, "max": qmax
        }),
        serde_json::json!({
            "bufferView": 1, "componentType": 5120, "normalized": true,
            "count": v_count, "type": "VEC3"
        }),
        serde_json::json!({
            "bufferView": 2, "componentType": 5121, "normalized": true,
            "count": v_count, "type": "VEC4"
        }),
    ];
    if index == 5 {
        accessors.push(serde_json::json!({ "bufferView": 3, "componentType": 5122, "count": v_count, "type": "VEC2" }));
        accessors.push(serde_json::json!({ "bufferView": 4, "componentType": 5126, "count": v_count, "type": "SCALAR" }));
    }
    accessors.push(serde_json::json!({ "bufferView": index, "componentType": idx_comp, "count": i_count, "type": "SCALAR" }));
    serde_json::Value::Array(accessors)
}

#[allow(clippy::too_many_arguments)]
fn build_gltf_json(
    v_count: usize,
    i_count: usize,
    use_u16: bool,
    bin_len: usize,
    bounds: &PosBounds,
    qbounds: ([i16; 3], [i16; 3]),
    views: &[(usize, usize, usize)],
    surface: Option<LandmarkSurface>,
) -> serde_json::Value {
    let index = views.len() - 1;
    let attributes = if surface.is_some() {
        serde_json::json!({"POSITION": 0, "NORMAL": 1, "COLOR_0": 2})
    } else {
        serde_json::json!({"POSITION": 0, "NORMAL": 1, "COLOR_0": 2, "TEXCOORD_0": 3, "_FEATURE_ID_0": 4})
    };
    let buffer_views: Vec<serde_json::Value> = views
        .iter()
        .enumerate()
        .map(|(idx, &(off, len, stride))| {
            let target = if idx == index { 34_963 } else { 34_962 };
            let mut obj = serde_json::json!({
                "buffer": 0,
                "byteOffset": off,
                "byteLength": len,
                "target": target
            });
            if stride > 0
                && let Some(map) = obj.as_object_mut()
            {
                map.insert("byteStride".to_string(), serde_json::json!(stride));
            }
            obj
        })
        .collect();

    serde_json::json!({
        "asset": { "version": "2.0", "generator": "earth3d-pack" },
        "extensionsUsed": ["KHR_mesh_quantization"],
        "extensionsRequired": ["KHR_mesh_quantization"],
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0, "translation": bounds.min, "scale": bounds.scale }],
        "materials": [{
            "name": if surface.is_some() { "earth3d_landmark_pbr" } else { "earth3d_building_pbr" },
            "alphaMode": "OPAQUE",
            "pbrMetallicRoughness": {
                "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                "metallicFactor": surface.map_or(0.1, |s| s.metallic),
                "roughnessFactor": surface.map_or(0.78, |s| s.roughness)
            },
            "doubleSided": surface.is_some_and(|s| s.double_sided)
        }],
        "meshes": [{
            "primitives": [{
                "attributes": attributes,
                "indices": index,
                "material": 0
            }]
        }],
        "accessors": build_gltf_accessors(v_count, i_count, use_u16, qbounds, index),
        "bufferViews": buffer_views,
        "buffers": [{ "byteLength": bin_len }]
    })
}

pub(crate) fn pad_to_4(buf: &mut Vec<u8>, pad_byte: u8) {
    while !buf.len().is_multiple_of(4) {
        buf.push(pad_byte);
    }
}

pub(crate) fn assemble_glb(json_bytes: &[u8], bin_bytes: &[u8]) -> Result<Vec<u8>, PackError> {
    let total_len = 12_usize
        .checked_add(8)
        .and_then(|v| v.checked_add(json_bytes.len()))
        .and_then(|v| v.checked_add(8))
        .and_then(|v| v.checked_add(bin_bytes.len()))
        .ok_or_else(|| PackError::Glb("GLB size overflow".to_string()))?;
    let total_u32 =
        u32::try_from(total_len).map_err(|_| PackError::Glb("GLB exceeds 4GB".to_string()))?;
    let json_u32 = u32::try_from(json_bytes.len())
        .map_err(|_| PackError::Glb("JSON chunk too large".to_string()))?;
    let bin_u32 = u32::try_from(bin_bytes.len())
        .map_err(|_| PackError::Glb("BIN chunk too large".to_string()))?;

    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2_u32.to_le_bytes());
    out.extend_from_slice(&total_u32.to_le_bytes());

    out.extend_from_slice(&json_u32.to_le_bytes());
    out.extend_from_slice(&0x4E4F_534A_u32.to_le_bytes());
    out.extend_from_slice(json_bytes);

    out.extend_from_slice(&bin_u32.to_le_bytes());
    out.extend_from_slice(&0x004E_4942_u32.to_le_bytes());
    out.extend_from_slice(bin_bytes);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use earth3d_core::{
        BuildingClass, BuildingRecord, FootprintPolygon, LonLat, RoofShape, SourceTier,
    };
    use earth3d_geom::generate_tile_mesh;

    #[test]
    fn encodes_valid_quantized_glb_verified_by_gltf_crate() {
        let rec = BuildingRecord {
            id: "esb".to_string(),
            parent_id: None,
            is_part: false,
            has_parts: false,
            tier: SourceTier::Tier0Landmark,
            source: "test".to_string(),
            footprint: FootprintPolygon {
                exterior: vec![
                    LonLat {
                        lon: -73.9860,
                        lat: 40.7480,
                    },
                    LonLat {
                        lon: -73.9854,
                        lat: 40.7480,
                    },
                    LonLat {
                        lon: -73.9854,
                        lat: 40.7488,
                    },
                    LonLat {
                        lon: -73.9860,
                        lat: 40.7488,
                    },
                ],
                interiors: Vec::new(),
            },
            height_m: 381.0,
            min_height_m: 0.0,
            ground_elev_m: 15.0,
            skirt_depth_m: 3.0,
            num_floors: Some(102),
            floor_height_m: 3.7,
            roof_shape: RoofShape::Pyramidal,
            roof_height_m: 60.0,
            roof_direction_deg: None,
            roof_rgb: [200, 195, 190],
            facade_rgb: None,
            facade_style_id: 6,
            class: BuildingClass::Skyscraper,
            explicit_lod2: None,
        };
        let mesh = generate_tile_mesh(&[&rec], (-73.9857, 40.7484, 0.0));
        let (glb, stats) = encode_glb_quantized(&mesh).expect("encode glb");
        assert!(stats.vertex_count > 10);
        assert!(stats.triangle_count > 6);

        let parsed =
            gltf::Gltf::from_slice_without_validation(&glb).expect("gltf crate parses glb");
        assert!(
            parsed
                .extensions_used()
                .any(|e| e == "KHR_mesh_quantization")
        );
        let prim = parsed
            .meshes()
            .next()
            .expect("mesh")
            .primitives()
            .next()
            .expect("primitive");
        assert!(prim.get(&gltf::Semantic::Positions).is_some());
        assert!(prim.get(&gltf::Semantic::Normals).is_some());
        assert!(
            prim.get(&gltf::Semantic::Extras("FEATURE_ID_0".to_string()))
                .is_some()
        );
        let node = parsed.nodes().next().expect("node exists");
        assert!(matches!(
            node.transform(),
            gltf::scene::Transform::Decomposed { .. }
        ));
    }
}
