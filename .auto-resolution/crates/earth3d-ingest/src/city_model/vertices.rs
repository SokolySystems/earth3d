//! Vertex positions of a binary glTF 2.0 model, whether its geometry is stored plainly or
//! Draco-compressed (`KHR_draco_mesh_compression`), which is how photomesh exporters keep a
//! city's worth of triangles downloadable.

use draco_core::{DecoderBuffer, Mesh, MeshDecoder};
use serde_json::Value;

use super::error::CityModelError;
use super::frame::{placed_meshes, transform, vec3};
use super::glb::{Gltf, usize_field};

const DRACO: &str = "KHR_draco_mesh_compression";

/// Where a model's geometry is.
pub(super) struct ModelVertices {
    /// Every vertex of the default scene, in the model's own frame.
    pub positions: Vec<[f64; 3]>,
    /// The earth-centred origin the model declares for itself (`CESIUM_RTC`), if any.
    pub centre: Option<[f64; 3]>,
}

/// Reads the vertices of a binary glTF 2.0 model.
///
/// # Errors
///
/// [`CityModelError::Unsupported`] when the model stores or places its positions in a form
/// this module does not read, so a caller can tell that from a model with no geometry;
/// [`CityModelError::Content`] when the model is malformed.
pub(super) fn model_vertices(glb: &[u8], url: &str) -> Result<ModelVertices, CityModelError> {
    let gltf = Gltf::parse(glb, url)?;
    let centre = gltf
        .json
        .get("extensions")
        .and_then(|e| e.get("CESIUM_RTC"))
        .and_then(|rtc| vec3(rtc.get("center")?));
    let placed = placed_meshes(&gltf).ok_or_else(|| {
        CityModelError::unsupported(url, "glTF nodes placed by translation, rotation or scale")
    })?;
    let mut positions = Vec::new();
    for mesh in placed {
        let primitives = gltf
            .array("meshes")
            .get(mesh.mesh)
            .and_then(|m| m.get("primitives"))
            .and_then(Value::as_array);
        for primitive in primitives.into_iter().flatten() {
            let rows = primitive_positions(&gltf, primitive, url)?;
            positions.extend(rows.into_iter().map(|p| transform(&mesh.matrix, p)));
        }
    }
    Ok(ModelVertices { positions, centre })
}

fn primitive_positions(
    gltf: &Gltf,
    primitive: &Value,
    url: &str,
) -> Result<Vec<[f64; 3]>, CityModelError> {
    if let Some(compressed) = primitive.get("extensions").and_then(|e| e.get(DRACO)) {
        return draco_positions(gltf, compressed, url);
    }
    let Some(accessor) = primitive
        .get("attributes")
        .and_then(|a| usize_field(a, "POSITION"))
    else {
        return Ok(Vec::new());
    };
    let rows = gltf.read_accessor(accessor).ok_or_else(|| {
        CityModelError::unsupported(
            url,
            "glTF positions that are neither a plain accessor nor Draco-compressed",
        )
    })?;
    Ok(rows
        .iter()
        .map(|row| [0, 1, 2].map(|i| f64::from(row.get(i).copied().unwrap_or(0.0))))
        .collect())
}

/// Decodes the Draco stream a primitive points at and returns its `POSITION` attribute.
fn draco_positions(
    gltf: &Gltf,
    compressed: &Value,
    url: &str,
) -> Result<Vec<[f64; 3]>, CityModelError> {
    let bad = |reason: String| CityModelError::content(url, format!("Draco geometry: {reason}"));
    let Some(id) = compressed
        .get("attributes")
        .and_then(|a| a.get("POSITION"))
        .and_then(Value::as_u64)
        .and_then(|id| u32::try_from(id).ok())
    else {
        return Ok(Vec::new());
    };
    let stream = usize_field(compressed, "bufferView")
        .and_then(|view| gltf.array("bufferViews").get(view))
        .and_then(|view| {
            let start = usize_field(view, "byteOffset").unwrap_or(0);
            let end = start.checked_add(usize_field(view, "byteLength")?)?;
            gltf.bin.get(start..end)
        })
        .ok_or_else(|| bad("buffer view outside the binary chunk".to_string()))?;
    let mut mesh = Mesh::new();
    MeshDecoder::new()
        .decode(&mut DecoderBuffer::new(stream), &mut mesh)
        .map_err(|err| bad(err.to_string()))?;
    let positions = mesh
        .attribute_by_unique_id(id)
        .ok_or_else(|| bad(format!("no attribute with id {id}")))?
        .read_f32s(mesh.num_points(), 3);
    Ok(positions
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| p.map(f64::from))
        .collect())
}
