//! Rewrites one I3S node as a glTF tile.
//!
//! A node's uncompressed buffer lists every triangle corner on its own: positions as
//! offsets from the node's centre in the layer's own coordinates (east, north, metres up),
//! then optional normals, then texture coordinates. The tile keeps each distinct corner once.

use std::collections::HashMap;

use earth3d_core::geodetic_to_ecef;
use serde_json::{Value, json};

use crate::city_model::convert::ConvertedTile;
use crate::city_model::error::CityModelError;
use crate::city_model::frame::{sub3, z_up_to_y_up};
use crate::city_model::glb::Gltf;
use crate::http_cache::HttpCache;

const POSITION_BYTES: usize = 12;
const UV_BYTES: usize = 8;
const JPEG_MAGIC: [u8; 2] = [0xFF, 0xD8];
const LINEAR: u32 = 9729;
const LINEAR_MIPMAP_LINEAR: u32 = 9987;
const CLAMP_TO_EDGE: u32 = 33071;

/// Where the attributes of an uncompressed geometry buffer start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::city_model) struct Layout {
    /// Bytes before the positions; the vertex count is the first four.
    pub header: usize,
    /// Whether normals stand between the positions and the texture coordinates.
    pub normal: bool,
}

const EQUATORIAL_RADIUS_M: f64 = 6_378_137.0;

/// The horizontal coordinates a scene layer is written in. Heights are metres in both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::city_model) enum Frame {
    /// WGS 84 longitude and latitude in degrees.
    Degrees,
    /// Web Mercator metres on the WGS 84 sphere.
    WebMercator,
}

impl Frame {
    /// `[lon°, lat°, height]` of the point `offset` away from `center`, both in this frame.
    pub(in crate::city_model) fn place(self, center: [f64; 3], offset: [f64; 3]) -> [f64; 3] {
        let [x, y, height] = [0, 1, 2].map(|axis| {
            center.get(axis).copied().unwrap_or(0.0) + offset.get(axis).copied().unwrap_or(0.0)
        });
        match self {
            Self::Degrees => [x, y, height],
            Self::WebMercator => {
                let lon = (x / EQUATORIAL_RADIUS_M).to_degrees();
                let lat = (2.0 * (y / EQUATORIAL_RADIUS_M).exp().atan()
                    - std::f64::consts::FRAC_PI_2)
                    .to_degrees();
                [lon, lat, height]
            }
        }
    }

    /// Metres on the ground per horizontal unit of a length written at latitude `lat°`, for
    /// lengths the layer states in metres: a Mercator metre shrinks toward the poles.
    pub(in crate::city_model) fn ground_scale(self, lat: f64) -> f64 {
        match self {
            Self::Degrees => 1.0,
            Self::WebMercator => lat.to_radians().cos(),
        }
    }
}

/// Where one node's model is read from.
#[derive(Clone, Debug)]
pub(in crate::city_model) struct NodeContent {
    /// The point the node's positions are offsets from, in the layer's frame.
    pub center: [f64; 3],
    pub frame: Frame,
    pub geometry_url: String,
    pub texture_url: Option<String>,
    pub layout: Layout,
}

fn f32_at(bytes: &[u8], offset: usize) -> Option<f32> {
    let raw = bytes.get(offset..offset.checked_add(4)?)?;
    Some(f32::from_le_bytes(raw.try_into().ok()?))
}

/// The position and texture-coordinate bytes of the buffer, one run per corner.
fn corner_runs<'a>(
    bytes: &'a [u8],
    layout: Layout,
    url: &str,
) -> Result<(&'a [u8], &'a [u8]), CityModelError> {
    let short = || CityModelError::content(url, "a geometry buffer shorter than its vertex count");
    let count = bytes
        .get(..4)
        .and_then(|raw| raw.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(short)? as usize;
    if count == 0 || !count.is_multiple_of(3) {
        return Err(CityModelError::content(
            url,
            format!("{count} vertices do not make whole triangles"),
        ));
    }
    let positions_end = layout.header + count * POSITION_BYTES;
    // Some writers declare normals for every buffer and leave them out of the smallest
    // ones. A buffer too short for the declared runs yet long enough without the normals
    // is read as written.
    let with_normals = positions_end + count * (POSITION_BYTES + UV_BYTES);
    let uv_start = if layout.normal && bytes.len() >= with_normals {
        positions_end + count * POSITION_BYTES
    } else {
        positions_end
    };
    let positions = bytes.get(layout.header..positions_end).ok_or_else(short)?;
    let uvs = bytes
        .get(uv_start..uv_start + count * UV_BYTES)
        .ok_or_else(short)?;
    Ok((positions, uvs))
}

/// The distinct corners of a node, in glTF's frame around the node's centre.
#[derive(Default)]
struct Welded {
    positions: Vec<f32>,
    uvs: Vec<f32>,
    indices: Vec<u32>,
    lon_lat: Vec<(f64, f64)>,
}

fn weld(positions: &[u8], uvs: &[u8], node: &NodeContent) -> Welded {
    let [lon, lat, height] = node.frame.place(node.center, [0.0; 3]);
    let origin = geodetic_to_ecef(lon, lat, height);
    let mut seen: HashMap<(&[u8; POSITION_BYTES], &[u8; UV_BYTES]), u32> = HashMap::new();
    let mut out = Welded::default();
    let (positions, uvs) = (
        positions.as_chunks::<POSITION_BYTES>().0,
        uvs.as_chunks::<UV_BYTES>().0,
    );
    for (position, uv) in positions.iter().zip(uvs) {
        let next = u32::try_from(seen.len()).unwrap_or(u32::MAX);
        let index = *seen.entry((position, uv)).or_insert(next);
        out.indices.push(index);
        if index != next {
            continue;
        }
        let offset = [0, 4, 8].map(|at| f64::from(f32_at(position, at).unwrap_or(0.0)));
        let [lon, lat, height] = node.frame.place(node.center, offset);
        let local = sub3(geodetic_to_ecef(lon, lat, height), origin);
        out.positions.extend(z_up_to_y_up(local).map(|v| v as f32));
        out.uvs
            .extend([0, 4].map(|at| f32_at(uv, at).unwrap_or(0.0)));
        out.lon_lat.push((lon, lat));
    }
    out
}

fn bounds(positions: &[f32]) -> (Value, Value) {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for corner in positions.as_chunks::<3>().0 {
        for ((lo, hi), v) in min.iter_mut().zip(max.iter_mut()).zip(corner) {
            *lo = lo.min(*v);
            *hi = hi.max(*v);
        }
    }
    (json!(min), json!(max))
}

fn fetch_jpeg(cache: &HttpCache, url: &str) -> Result<Vec<u8>, CityModelError> {
    let bytes = cache.get_bytes_unkept(url)?;
    if !bytes.starts_with(&JPEG_MAGIC) {
        return Err(CityModelError::unsupported(
            url,
            "a texture that is not a JPEG",
        ));
    }
    Ok(bytes)
}

fn build_gltf(mesh: &Welded, jpeg: Option<&[u8]>, copyright: &str) -> Gltf {
    let mut gltf = Gltf::empty();
    if let Some(asset) = gltf.json.get_mut("asset").and_then(Value::as_object_mut) {
        asset.insert("copyright".into(), Value::String(copyright.into()));
    }
    let position = gltf.push_f32_accessor(&mesh.positions, "VEC3", 3);
    let (min, max) = bounds(&mesh.positions);
    if let Some(accessor) = gltf
        .array_mut("accessors")
        .and_then(|a| a.get_mut(position))
        .and_then(Value::as_object_mut)
    {
        accessor.insert("min".into(), min);
        accessor.insert("max".into(), max);
    }
    let uv = gltf.push_f32_accessor(&mesh.uvs, "VEC2", 2);
    let indices = gltf.push_index_accessor(&mesh.indices);
    // The texture is a photograph, so the surface is drawn as taken, from either side.
    let mut pbr = json!({ "metallicFactor": 0.0, "roughnessFactor": 1.0 });
    if let Some(jpeg) = jpeg {
        let view = gltf.push_view(jpeg);
        let image = gltf.push(
            "images",
            json!({ "bufferView": view, "mimeType": "image/jpeg" }),
        );
        let sampler = gltf.push(
            "samplers",
            json!({
                "magFilter": LINEAR, "minFilter": LINEAR_MIPMAP_LINEAR,
                "wrapS": CLAMP_TO_EDGE, "wrapT": CLAMP_TO_EDGE
            }),
        );
        let texture = gltf.push("textures", json!({ "source": image, "sampler": sampler }));
        if let Some(pbr) = pbr.as_object_mut() {
            pbr.insert("baseColorTexture".into(), json!({ "index": texture }));
        }
    }
    let material = gltf.push(
        "materials",
        json!({
            "pbrMetallicRoughness": pbr,
            "doubleSided": true,
            "extensions": { "KHR_materials_unlit": {} }
        }),
    );
    gltf.use_extension("KHR_materials_unlit");
    let primitive = json!({
        "attributes": { "POSITION": position, "TEXCOORD_0": uv },
        "indices": indices, "material": material, "mode": 4
    });
    let mesh_index = gltf.push("meshes", json!({ "primitives": [primitive] }));
    let node = gltf.push("nodes", json!({ "mesh": mesh_index }));
    let scene = gltf.push("scenes", json!({ "nodes": [node] }));
    if let Some(root) = gltf.json.as_object_mut() {
        root.insert("scene".into(), json!(scene));
    }
    gltf
}

/// Every corner of the node as `(lon°, lat°, height)`.
///
/// # Errors
///
/// [`CityModelError`] when the geometry cannot be fetched or is shorter than it says.
pub(in crate::city_model) fn node_vertices(
    cache: &HttpCache,
    node: &NodeContent,
) -> Result<Vec<(f64, f64, f64)>, CityModelError> {
    let bytes = cache.get_bytes_unkept(&node.geometry_url)?;
    let (positions, _) = corner_runs(&bytes, node.layout, &node.geometry_url)?;
    Ok(positions
        .as_chunks::<POSITION_BYTES>()
        .0
        .iter()
        .map(|position| {
            let offset = [0, 4, 8].map(|at| f64::from(f32_at(position, at).unwrap_or(0.0)));
            let [lon, lat, height] = node.frame.place(node.center, offset);
            (lon, lat, height)
        })
        .collect())
}

/// Converts the node described by `node`. `want_triangles` asks for its plan-view triangles.
///
/// # Errors
///
/// [`CityModelError`] when a file of the node cannot be fetched, the geometry buffer is
/// shorter than it says, or the texture is not a JPEG.
pub(in crate::city_model) fn convert_node(
    cache: &HttpCache,
    node: &NodeContent,
    copyright: &str,
    want_triangles: bool,
) -> Result<ConvertedTile, CityModelError> {
    let bytes = cache.get_bytes_unkept(&node.geometry_url)?;
    let (positions, uvs) = corner_runs(&bytes, node.layout, &node.geometry_url)?;
    let mesh = weld(positions, uvs, node);
    let jpeg = match &node.texture_url {
        Some(url) => Some(fetch_jpeg(cache, url)?),
        None => None,
    };
    let triangles = if want_triangles {
        let corner = |i: &u32| mesh.lon_lat.get(*i as usize).copied().unwrap_or_default();
        mesh.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| t.map(|i| corner(&i)))
            .collect()
    } else {
        Vec::new()
    };
    Ok(ConvertedTile {
        glb: build_gltf(&mesh, jpeg.as_deref(), copyright).to_glb()?,
        origin: {
            let [lon, lat, height] = node.frame.place(node.center, [0.0; 3]);
            geodetic_to_ecef(lon, lat, height)
        },
        features: 0,
        triangles,
        instance_extent: None,
        skipped: 0,
    })
}
