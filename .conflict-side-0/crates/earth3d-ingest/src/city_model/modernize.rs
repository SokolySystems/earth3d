//! Rewrites a published glTF so current renderers accept it: `KHR_techniques_webgl` materials
//! become core PBR materials, the relative-to-centre origin moves out of the asset, batch ids
//! become feature ids, and JSON that strict loaders reject is repaired. Vertex data and
//! embedded textures are left byte-for-byte as published.

use serde_json::{Map, Value, json};

use super::frame::vec3;
use super::glb::{Gltf, drop_extension};

const TECHNIQUES: &str = "KHR_techniques_webgl";
const CESIUM_RTC: &str = "CESIUM_RTC";
const MESH_FEATURES: &str = "EXT_mesh_features";
/// Uniform semantic 3D Tiles 1.0 exporters give the diffuse colour and the diffuse texture.
const DIFFUSE_SEMANTIC: &str = "_3DTILESDIFFUSE";
const GL_SAMPLER_2D: u64 = 35678;

/// Takes the relative-to-centre origin out of the asset, returning it. The origin is kept in
/// the glTF `CESIUM_RTC` extension by 1.0 exporters that predate the feature-table field.
pub(super) fn take_gltf_rtc_center(gltf: &mut Gltf) -> Option<[f64; 3]> {
    let center = gltf
        .json
        .get("extensions")
        .and_then(|e| e.get(CESIUM_RTC))
        .and_then(|rtc| vec3(rtc.get("center")?));
    if let Some(root) = gltf.json.as_object_mut() {
        drop_extension(root, CESIUM_RTC);
    }
    center
}

/// Makes `gltf` plain glTF 2.0: technique materials become PBR materials and invalid node and
/// material fields are repaired. `copyright` is recorded in the asset.
pub(super) fn modernize(gltf: &mut Gltf, copyright: &str) {
    let techniques = gltf
        .json
        .get("extensions")
        .and_then(|e| e.get(TECHNIQUES))
        .and_then(|t| t.get("techniques"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(materials) = gltf.array_mut("materials") {
        for material in materials.iter_mut().filter_map(Value::as_object_mut) {
            replace_technique(material, &techniques);
            repair_emissive(material);
        }
    }
    if let Some(nodes) = gltf.array_mut("nodes") {
        for node in nodes.iter_mut().filter_map(Value::as_object_mut) {
            repair_node(node);
        }
    }
    keep_default_scene(gltf);
    if let Some(root) = gltf.json.as_object_mut() {
        drop_extension(root, TECHNIQUES);
        if let Some(asset) = root.get_mut("asset").and_then(Value::as_object_mut) {
            asset.insert("copyright".into(), Value::String(copyright.into()));
        }
    }
}

/// Leaves the default scene as the only one. Exporters repeat it as a second scene over the
/// same nodes, and a loader that builds every scene moves the nodes into the last one built,
/// leaving the default scene, the one a tile shows, empty.
fn keep_default_scene(gltf: &mut Gltf) {
    let default = gltf
        .json
        .get("scene")
        .and_then(Value::as_u64)
        .and_then(|i| usize::try_from(i).ok())
        .unwrap_or(0);
    let Some(scenes) = gltf.array_mut("scenes") else {
        return;
    };
    if scenes.len() < 2 || default >= scenes.len() {
        return;
    }
    let kept = scenes.swap_remove(default);
    scenes.clear();
    scenes.push(kept);
    if let Some(root) = gltf.json.as_object_mut() {
        root.insert("scene".into(), json!(0));
    }
}

/// A technique material is a shader plus uniform values. Its diffuse texture and colour carry
/// over to a rough non-metal PBR material: the published shader is a soft diffuse light with a
/// faint highlight, and surfaces without a photo texture need shading to read as volumes, so
/// an unlit material would misrepresent both.
fn replace_technique(material: &mut Map<String, Value>, techniques: &[Value]) {
    let Some(ext) = material
        .get_mut("extensions")
        .and_then(Value::as_object_mut)
        .and_then(|e| e.remove(TECHNIQUES))
    else {
        return;
    };
    if material
        .get("extensions")
        .and_then(Value::as_object)
        .is_some_and(Map::is_empty)
    {
        material.remove("extensions");
    }
    let uniforms = ext
        .get("technique")
        .and_then(Value::as_u64)
        .and_then(|i| techniques.get(usize::try_from(i).ok()?))
        .and_then(|t| t.get("uniforms"))
        .and_then(Value::as_object);
    let empty = Map::new();
    let values = ext
        .get("values")
        .and_then(Value::as_object)
        .unwrap_or(&empty);

    let mut texture = None;
    let mut factor = None;
    for (name, value) in values {
        let uniform = uniforms.and_then(|u| u.get(name));
        let semantic = uniform
            .and_then(|u| u.get("semantic"))
            .and_then(Value::as_str);
        let is_diffuse = semantic == Some(DIFFUSE_SEMANTIC)
            || (semantic.is_none() && name.to_ascii_lowercase().contains("diffuse"));
        if !is_diffuse {
            continue;
        }
        let is_sampler = uniform.and_then(|u| u.get("type")).and_then(Value::as_u64)
            == Some(GL_SAMPLER_2D)
            || value.get("index").is_some();
        if is_sampler {
            texture = value.get("index").cloned().map(|index| {
                json!({ "index": index, "texCoord": value.get("texCoord").cloned().unwrap_or(json!(0)) })
            });
        } else if value.as_array().is_some_and(|a| a.len() == 4) {
            factor = Some(value.clone());
        }
    }
    let mut pbr = Map::new();
    pbr.insert("metallicFactor".into(), json!(0.0));
    pbr.insert("roughnessFactor".into(), json!(1.0));
    match (texture, factor) {
        // The published textured shader outputs the texel alone and ignores the colour.
        (Some(texture), _) => {
            pbr.insert("baseColorTexture".into(), texture);
        }
        (None, Some(factor)) => {
            pbr.insert("baseColorFactor".into(), factor);
        }
        (None, None) => {}
    }
    material.insert("pbrMetallicRoughness".into(), Value::Object(pbr));
}

/// glTF 2.0 emissive colours have three components; some exporters write an alpha too.
fn repair_emissive(material: &mut Map<String, Value>) {
    if let Some(emissive) = material
        .get_mut("emissiveFactor")
        .and_then(Value::as_array_mut)
    {
        emissive.truncate(3);
    }
}

/// A node may give a matrix or translation / rotation / scale, not both; where an exporter
/// wrote both, the matrix is the one its own viewer applies.
fn repair_node(node: &mut Map<String, Value>) {
    if node.contains_key("matrix") {
        for key in ["translation", "rotation", "scale"] {
            node.remove(key);
        }
    }
}

/// Turns the 1.0 `_BATCHID` vertex attribute into an `EXT_mesh_features` feature id, and
/// records the batch table's `id` column as `extras.featureIds` so feature `n` can still be
/// traced to the owner's object id. The ids are rewritten as floats in a view of their own
/// because published tiles store them at 2-byte strides, which glTF 2.0 forbids for vertex
/// attributes.
pub(super) fn batch_ids_to_features(gltf: &mut Gltf, feature_table: &Value, batch_table: &Value) {
    let count = feature_table
        .get("BATCH_LENGTH")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut renamed = 0_usize;
    let mesh_count = gltf.array("meshes").len();
    for mesh in 0..mesh_count {
        let prim_count = primitives(gltf, mesh).map_or(0, |p| p.len());
        for prim in 0..prim_count {
            let Some(source) = primitives(gltf, mesh)
                .and_then(|p| p.get(prim)?.get("attributes")?.get("_BATCHID")?.as_u64())
                .and_then(|i| usize::try_from(i).ok())
            else {
                continue;
            };
            let accessor = gltf
                .read_accessor(source)
                .filter(|_| count > 0)
                .map(|rows| {
                    let ids: Vec<f32> = rows.iter().filter_map(|r| r.first().copied()).collect();
                    gltf.push_f32_accessor(&ids, "SCALAR", 1)
                });
            let Some(primitive) = gltf
                .array_mut("meshes")
                .and_then(|m| m.get_mut(mesh)?.get_mut("primitives")?.get_mut(prim))
                .and_then(Value::as_object_mut)
            else {
                continue;
            };
            if let Some(attrs) = primitive
                .get_mut("attributes")
                .and_then(Value::as_object_mut)
            {
                attrs.remove("_BATCHID");
                if let Some(accessor) = accessor {
                    attrs.insert("_FEATURE_ID_0".into(), json!(accessor));
                }
            }
            if accessor.is_some() {
                primitive.insert(
                    "extensions".into(),
                    json!({ MESH_FEATURES: { "featureIds": [{ "featureCount": count, "attribute": 0 }] } }),
                );
                renamed = renamed.wrapping_add(1);
            }
        }
    }
    if renamed == 0 {
        return;
    }
    gltf.use_extension(MESH_FEATURES);
    if let (Some(ids), Some(root)) = (batch_table.get("id"), gltf.json.as_object_mut()) {
        root.insert("extras".into(), json!({ "featureIds": ids }));
    }
    release_unused_views(gltf);
}

/// Buffer views no accessor or image reads any more keep their bytes but lose the vertex
/// layout hints, which would otherwise still be validated (and rejected) as attribute data.
fn release_unused_views(gltf: &mut Gltf) {
    let referenced: Vec<u64> = gltf
        .array("accessors")
        .iter()
        .chain(gltf.array("images"))
        .filter_map(|v| v.get("bufferView")?.as_u64())
        .collect();
    if let Some(views) = gltf.array_mut("bufferViews") {
        for (index, view) in views.iter_mut().enumerate() {
            if !referenced.contains(&(index as u64))
                && let Some(view) = view.as_object_mut()
            {
                view.remove("byteStride");
                view.remove("target");
            }
        }
    }
}

fn primitives(gltf: &Gltf, mesh: usize) -> Option<&Vec<Value>> {
    gltf.array("meshes")
        .get(mesh)?
        .get("primitives")?
        .as_array()
}
