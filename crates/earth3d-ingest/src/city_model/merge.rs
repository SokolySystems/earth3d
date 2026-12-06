//! Copies one glTF into another, renumbering every index, with the source's embedded images
//! handed to the caller to store once and reference by URI.

use serde_json::{Map, Value, json};

use super::glb::{Gltf, usize_field};

/// Texture slots of a core material.
const TEXTURE_SLOTS: [&str; 3] = ["normalTexture", "occlusionTexture", "emissiveTexture"];
const PBR_TEXTURE_SLOTS: [&str; 2] = ["baseColorTexture", "metallicRoughnessTexture"];

/// Index each array of the tile had before the source was appended.
struct Bases {
    accessors: usize,
    samplers: usize,
    images: usize,
    textures: usize,
    materials: usize,
    meshes: usize,
    nodes: usize,
}

fn shifted(value: &mut Map<String, Value>, key: &str, by: usize) {
    if let Some(index) = value.get(key).and_then(Value::as_u64) {
        value.insert(key.into(), json!(index + by as u64));
    }
}

fn shift_texture(slot: Option<&mut Value>, by: usize) {
    if let Some(info) = slot.and_then(Value::as_object_mut) {
        shifted(info, "index", by);
    }
}

fn view_bytes<'a>(source: &'a Gltf, view: &Value) -> &'a [u8] {
    let offset = usize_field(view, "byteOffset").unwrap_or(0);
    let len = usize_field(view, "byteLength").unwrap_or(0);
    source.bin.get(offset..offset + len).unwrap_or(&[])
}

/// Copies the buffer views that are not image payloads; the result maps a source view index
/// to its index in the tile.
fn append_views(tile: &mut Gltf, source: &Gltf) -> Vec<Option<usize>> {
    let image_views: Vec<usize> = source
        .array("images")
        .iter()
        .filter_map(|i| usize_field(i, "bufferView"))
        .collect();
    let mut map = Vec::new();
    for (index, view) in source.array("bufferViews").iter().enumerate() {
        if image_views.contains(&index) {
            map.push(None);
            continue;
        }
        let new_index = tile.push_view(view_bytes(source, view));
        if let (Some(src), Some(dst)) = (
            view.as_object(),
            tile.array_mut("bufferViews")
                .and_then(|v| v.get_mut(new_index))
                .and_then(Value::as_object_mut),
        ) {
            for key in ["byteStride", "target"] {
                if let Some(v) = src.get(key) {
                    dst.insert(key.into(), v.clone());
                }
            }
        }
        map.push(Some(new_index));
    }
    map
}

fn append_accessors(tile: &mut Gltf, source: &Gltf, views: &[Option<usize>]) {
    for accessor in source.array("accessors") {
        let mut accessor = accessor.clone();
        if let Some(obj) = accessor.as_object_mut() {
            let mapped = obj
                .get("bufferView")
                .and_then(Value::as_u64)
                .and_then(|i| views.get(usize::try_from(i).ok()?).copied().flatten());
            match mapped {
                Some(i) => obj.insert("bufferView".into(), json!(i)),
                None => obj.remove("bufferView"),
            };
        }
        tile.push("accessors", accessor);
    }
}

/// Appends the source's images, storing embedded ones through `store_image`.
fn append_images<E>(
    tile: &mut Gltf,
    source: &Gltf,
    store_image: &mut impl FnMut(&[u8], &str) -> Result<String, E>,
) -> Result<(), E> {
    for image in source.array("images") {
        let mut image = image.clone();
        let view =
            usize_field(&image, "bufferView").and_then(|i| source.array("bufferViews").get(i));
        if let Some(view) = view {
            let mime = image
                .get("mimeType")
                .and_then(Value::as_str)
                .unwrap_or("image/png")
                .to_string();
            let uri = store_image(view_bytes(source, view), &mime)?;
            if let Some(obj) = image.as_object_mut() {
                obj.remove("bufferView");
                obj.remove("mimeType");
                obj.insert("uri".into(), Value::String(uri));
            }
        }
        tile.push("images", image);
    }
    Ok(())
}

fn append_textures_and_materials(tile: &mut Gltf, source: &Gltf, bases: &Bases) {
    for sampler in source.array("samplers") {
        tile.push("samplers", sampler.clone());
    }
    for texture in source.array("textures") {
        let mut texture = texture.clone();
        if let Some(obj) = texture.as_object_mut() {
            shifted(obj, "sampler", bases.samplers);
            shifted(obj, "source", bases.images);
        }
        tile.push("textures", texture);
    }
    for material in source.array("materials") {
        let mut material = material.clone();
        if let Some(obj) = material.as_object_mut() {
            for slot in TEXTURE_SLOTS {
                shift_texture(obj.get_mut(slot), bases.textures);
            }
            if let Some(pbr) = obj
                .get_mut("pbrMetallicRoughness")
                .and_then(Value::as_object_mut)
            {
                for slot in PBR_TEXTURE_SLOTS {
                    shift_texture(pbr.get_mut(slot), bases.textures);
                }
            }
        }
        tile.push("materials", material);
    }
}

fn append_meshes_and_nodes(tile: &mut Gltf, source: &Gltf, bases: &Bases) {
    for mesh in source.array("meshes") {
        let mut mesh = mesh.clone();
        let prims = mesh.get_mut("primitives").and_then(Value::as_array_mut);
        for prim in prims.into_iter().flatten().filter_map(Value::as_object_mut) {
            shifted(prim, "indices", bases.accessors);
            shifted(prim, "material", bases.materials);
            if let Some(attrs) = prim.get_mut("attributes").and_then(Value::as_object_mut) {
                let keys: Vec<String> = attrs.keys().cloned().collect();
                for key in keys {
                    shifted(attrs, &key, bases.accessors);
                }
            }
        }
        tile.push("meshes", mesh);
    }
    for node in source.array("nodes") {
        let mut node = node.clone();
        if let Some(obj) = node.as_object_mut() {
            shifted(obj, "mesh", bases.meshes);
            // Cameras and skins are not carried over; a dangling index would be invalid.
            obj.remove("camera");
            obj.remove("skin");
            if let Some(children) = obj.get_mut("children").and_then(Value::as_array_mut) {
                for child in children.iter_mut() {
                    if let Some(i) = child.as_u64() {
                        *child = json!(i + bases.nodes as u64);
                    }
                }
            }
        }
        tile.push("nodes", node);
    }
}

/// Adds the source's scene roots to the tile's one scene.
fn append_scene_roots(tile: &mut Gltf, source: &Gltf, node_base: usize) {
    let scene = usize_field(&source.json, "scene").unwrap_or(0);
    let roots: Vec<Value> = source
        .array("scenes")
        .get(scene)
        .and_then(|s| s.get("nodes"))
        .and_then(Value::as_array)
        .map(|nodes| {
            nodes
                .iter()
                .filter_map(Value::as_u64)
                .map(|i| json!(i + node_base as u64))
                .collect()
        })
        .unwrap_or_default();
    if tile.array("scenes").is_empty() {
        tile.push("scenes", json!({ "nodes": [] }));
        if let Some(obj) = tile.json.as_object_mut() {
            obj.insert("scene".into(), json!(0));
        }
    }
    if let Some(nodes) = tile
        .array_mut("scenes")
        .and_then(|s| s.first_mut()?.get_mut("nodes")?.as_array_mut())
    {
        nodes.extend(roots);
    }
}

/// Appends everything of `source` to `tile` and adds the source's scene roots to the tile's
/// scene. Returns the index the first appended node received.
///
/// Each embedded image is passed to `store_image` as `(bytes, mime type)`; the URI it returns
/// replaces the embedded copy, and the image's bytes are not copied into the tile.
pub(super) fn append_gltf<E>(
    tile: &mut Gltf,
    source: &Gltf,
    mut store_image: impl FnMut(&[u8], &str) -> Result<String, E>,
) -> Result<usize, E> {
    let bases = Bases {
        accessors: tile.array("accessors").len(),
        samplers: tile.array("samplers").len(),
        images: tile.array("images").len(),
        textures: tile.array("textures").len(),
        materials: tile.array("materials").len(),
        meshes: tile.array("meshes").len(),
        nodes: tile.array("nodes").len(),
    };
    let views = append_views(tile, source);
    append_accessors(tile, source, &views);
    append_images(tile, source, &mut store_image)?;
    append_textures_and_materials(tile, source, &bases);
    append_meshes_and_nodes(tile, source, &bases);
    append_scene_roots(tile, source, bases.nodes);
    for name in source.array("extensionsUsed").to_vec() {
        if let Some(name) = name.as_str() {
            tile.use_extension(name);
        }
    }
    Ok(bases.nodes)
}
