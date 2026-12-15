//! Repeated parts of a local Y-up landmark use the same GPU instance layout as city tiles.

use serde_json::json;

use super::CityModelError;
use super::glb::Gltf;
use super::instances::{InstanceTransforms, attach_node};

/// One placement, expressed in metres and a unit quaternion.
pub struct LandmarkPlacement {
    /// Local offset.
    pub translation: [f32; 3],
    /// XYZW orientation.
    pub rotation: [f32; 4],
    /// Positive axis scales.
    pub scale: [f32; 3],
}

/// An opaque flat-colour prototype shared by one or more placements.
pub struct LandmarkPrototype {
    /// Local Y-up vertices.
    pub positions: Vec<[f32; 3]>,
    /// Unit normals.
    pub normals: Vec<[f32; 3]>,
    /// Triangle list.
    pub indices: Vec<u32>,
    /// Linear RGB.
    pub color: [f32; 3],
    /// PBR surface roughness.
    pub roughness: f32,
    /// Metallic fraction.
    pub metallic: f32,
    /// Draw both sides.
    pub double_sided: bool,
    /// Instance transforms.
    pub placements: Vec<LandmarkPlacement>,
}

/// Encodes validated local primitives as a self-contained `EXT_mesh_gpu_instancing` GLB.
///
/// # Errors
///
/// Returns [`CityModelError`] for empty or inconsistent prototypes and encoding failures.
pub fn instance_landmark(parts: &[LandmarkPrototype]) -> Result<Vec<u8>, CityModelError> {
    if parts.is_empty() || parts.len() > 64 {
        return Err(CityModelError::unsupported(
            "landmark",
            "expected 1..64 prototypes",
        ));
    }
    let mut tile = Gltf::empty();
    tile.json = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":(0..parts.len()).collect::<Vec<_>>()}]});
    for part in parts {
        if part.placements.is_empty()
            || part.positions.is_empty()
            || part.positions.len() != part.normals.len()
            || part.indices.is_empty()
            || !part.indices.len().is_multiple_of(3)
            || part
                .indices
                .iter()
                .any(|&i| i as usize >= part.positions.len())
        {
            return Err(CityModelError::content("landmark", "incomplete prototype"));
        }
        let index = append(&mut tile, part);
        let transforms = InstanceTransforms {
            translations: part.placements.iter().flat_map(|p| p.translation).collect(),
            rotations: part.placements.iter().flat_map(|p| p.rotation).collect(),
            scales: part.placements.iter().flat_map(|p| p.scale).collect(),
        };
        attach_node(&mut tile, index, &transforms);
    }
    tile.to_glb()
}

fn append(tile: &mut Gltf, part: &LandmarkPrototype) -> usize {
    let position = tile.push_f32_accessor(part.positions.as_flattened(), "VEC3", 3);
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for p in &part.positions {
        for ((lo, hi), v) in min.iter_mut().zip(&mut max).zip(p) {
            *lo = lo.min(*v);
            *hi = hi.max(*v);
        }
    }
    if let Some(a) = tile
        .array_mut("accessors")
        .and_then(|a| a.get_mut(position))
        .and_then(serde_json::Value::as_object_mut)
    {
        a.insert("min".into(), json!(min));
        a.insert("max".into(), json!(max));
    }
    let normal = tile.push_f32_accessor(part.normals.as_flattened(), "VEC3", 3);
    let indices = tile.push_index_accessor(&part.indices);
    let [r, g, b] = part.color;
    let material=tile.push("materials",json!({
        "doubleSided":part.double_sided,
        "pbrMetallicRoughness":{"baseColorFactor":[r,g,b,1.0],"roughnessFactor":part.roughness,"metallicFactor":part.metallic}
    }));
    let mesh = tile.push(
        "meshes",
        json!({"primitives":[{
            "attributes":{"POSITION":position,"NORMAL":normal},"indices":indices,"material":material
        }]}),
    );
    tile.push("nodes", json!({"mesh":mesh}))
}
