//! glTF 2.0 `.glb` encoder for road ribbons (`tiles/roads_*.glb`).
//!
//! Positions and normals use `KHR_mesh_quantization` like building tiles, but both texture
//! coordinate sets stay `FLOAT` so metre-valued UVs keep full range and precision; no
//! `KHR_texture_transform` decode is needed.

use earth3d_geom::RoadMesh;

use crate::error::PackError;
use crate::glb::{
    PosBounds, assemble_glb, compute_pos_bounds, pad_to_4, write_quantized_normals,
    write_quantized_positions,
};

const ARRAY_BUFFER: u32 = 34_962;
const ELEMENT_ARRAY_BUFFER: u32 = 34_963;

fn push_f32_pairs(pairs: &[[f32; 2]], bin: &mut Vec<u8>) {
    for p in pairs {
        bin.extend_from_slice(&p[0].to_le_bytes());
        bin.extend_from_slice(&p[1].to_le_bytes());
    }
}

/// Encodes a road tile as binary glTF: `POSITION` (int16, quantized), `NORMAL` (int8
/// normalized), `COLOR_0` (uint8 normalized RGBA), `TEXCOORD_0` / `TEXCOORD_1` / `TEXCOORD_2`
/// (float32).
///
/// # Errors
///
/// Returns [`PackError::Glb`] for an empty mesh or index overflow.
pub fn encode_road_glb(mesh: &RoadMesh) -> Result<Vec<u8>, PackError> {
    let v_count = mesh.positions.len();
    let consistent = mesh.normals.len() == v_count
        && mesh.colors.len() == v_count
        && mesh.uv0.len() == v_count
        && mesh.uv1.len() == v_count
        && mesh.uv2.len() == v_count;
    if v_count == 0 || mesh.indices.is_empty() || !consistent {
        return Err(PackError::Glb(format!(
            "invalid road mesh ({v_count} vertices, {} indices)",
            mesh.indices.len()
        )));
    }
    let bounds = compute_pos_bounds(&mesh.positions);
    let mut bin = Vec::new();
    let mut views: Vec<(usize, usize, usize, u32)> = Vec::with_capacity(7);
    let mut mark = |bin: &Vec<u8>, start: usize, stride: usize, target: u32| {
        views.push((start, bin.len() - start, stride, target));
    };

    let start = bin.len();
    let qbounds = write_quantized_positions(&mesh.positions, &bounds, &mut bin);
    mark(&bin, start, 8, ARRAY_BUFFER);
    let start = bin.len();
    write_quantized_normals(&mesh.normals, &mut bin);
    mark(&bin, start, 4, ARRAY_BUFFER);
    let start = bin.len();
    for c in &mesh.colors {
        bin.extend_from_slice(c);
    }
    mark(&bin, start, 4, ARRAY_BUFFER);
    let start = bin.len();
    push_f32_pairs(&mesh.uv0, &mut bin);
    mark(&bin, start, 8, ARRAY_BUFFER);
    let start = bin.len();
    push_f32_pairs(&mesh.uv1, &mut bin);
    mark(&bin, start, 8, ARRAY_BUFFER);
    let start = bin.len();
    push_f32_pairs(&mesh.uv2, &mut bin);
    mark(&bin, start, 8, ARRAY_BUFFER);

    let start = bin.len();
    let use_u16 = v_count <= 65_535;
    for &idx in &mesh.indices {
        if use_u16 {
            let short = u16::try_from(idx)
                .map_err(|_| PackError::Glb(format!("road index {idx} overflows u16")))?;
            bin.extend_from_slice(&short.to_le_bytes());
        } else {
            bin.extend_from_slice(&idx.to_le_bytes());
        }
    }
    mark(&bin, start, 0, ELEMENT_ARRAY_BUFFER);
    pad_to_4(&mut bin, 0);

    let json = road_gltf_json(mesh, use_u16, bin.len(), &bounds, qbounds, &views);
    let mut json_bytes = json.to_string().into_bytes();
    pad_to_4(&mut json_bytes, 0x20);
    assemble_glb(&json_bytes, &bin)
}

fn uv_min_max(uvs: &[[f32; 2]]) -> ([f32; 2], [f32; 2]) {
    uvs.iter().fold(
        ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]),
        |(lo, hi), uv| {
            (
                [lo[0].min(uv[0]), lo[1].min(uv[1])],
                [hi[0].max(uv[0]), hi[1].max(uv[1])],
            )
        },
    )
}

fn road_gltf_json(
    mesh: &RoadMesh,
    use_u16: bool,
    bin_len: usize,
    bounds: &PosBounds,
    (qmin, qmax): ([i16; 3], [i16; 3]),
    views: &[(usize, usize, usize, u32)],
) -> serde_json::Value {
    let v_count = mesh.positions.len();
    let (uv0_min, uv0_max) = uv_min_max(&mesh.uv0);
    let (uv1_min, uv1_max) = uv_min_max(&mesh.uv1);
    let (uv2_min, uv2_max) = uv_min_max(&mesh.uv2);
    let buffer_views: Vec<serde_json::Value> = views
        .iter()
        .map(|&(off, len, stride, target)| {
            let mut v = serde_json::json!({
                "buffer": 0, "byteOffset": off, "byteLength": len, "target": target
            });
            if stride > 0
                && let Some(map) = v.as_object_mut()
            {
                map.insert("byteStride".to_string(), serde_json::json!(stride));
            }
            v
        })
        .collect();
    serde_json::json!({
        "asset": { "version": "2.0", "generator": "earth3d-pack roads" },
        "extensionsUsed": ["KHR_mesh_quantization"],
        "extensionsRequired": ["KHR_mesh_quantization"],
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0, "translation": bounds.min, "scale": bounds.scale }],
        "materials": [{
            "name": "earth3d_road_pbr",
            "alphaMode": "OPAQUE",
            "pbrMetallicRoughness": {
                "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                "metallicFactor": 0.0,
                "roughnessFactor": 0.92
            },
            "doubleSided": false
        }],
        "meshes": [{ "primitives": [{
            "attributes": { "POSITION": 0, "NORMAL": 1, "COLOR_0": 2, "TEXCOORD_0": 3, "TEXCOORD_1": 4, "TEXCOORD_2": 5 },
            "indices": 6,
            "material": 0
        }]}],
        "accessors": [
            { "bufferView": 0, "componentType": 5122, "count": v_count, "type": "VEC3", "min": qmin, "max": qmax },
            { "bufferView": 1, "componentType": 5120, "normalized": true, "count": v_count, "type": "VEC3" },
            { "bufferView": 2, "componentType": 5121, "normalized": true, "count": v_count, "type": "VEC4" },
            { "bufferView": 3, "componentType": 5126, "count": v_count, "type": "VEC2", "min": uv0_min, "max": uv0_max },
            { "bufferView": 4, "componentType": 5126, "count": v_count, "type": "VEC2", "min": uv1_min, "max": uv1_max },
            { "bufferView": 5, "componentType": 5126, "count": v_count, "type": "VEC2", "min": uv2_min, "max": uv2_max },
            {
                "bufferView": 6, "componentType": if use_u16 { 5123 } else { 5125 },
                "count": mesh.indices.len(), "type": "SCALAR"
            }
        ],
        "bufferViews": buffer_views,
        "buffers": [{ "byteLength": bin_len }]
    })
}

#[cfg(test)]
mod tests;
