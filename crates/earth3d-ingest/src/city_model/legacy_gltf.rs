//! Vertex positions of a binary glTF 1.0 model (`KHR_binary_glTF`), the payload of tiles
//! written by photomesh exporters. Only what locating the model on the globe needs is read:
//! the relative-to-centre origin, the node matrices and the `POSITION` accessors.

use serde_json::Value;

use super::error::CityModelError;
use super::frame::{IDENTITY, mul, transform as apply, vec3};

fn u32_at(bytes: &[u8], offset: usize) -> Option<usize> {
    let raw = bytes.get(offset..offset.checked_add(4)?)?;
    usize::try_from(u32::from_le_bytes(raw.try_into().ok()?)).ok()
}

fn matrix_of(node: &Value) -> [f64; 16] {
    node.get("matrix")
        .and_then(Value::as_array)
        .and_then(|raw| {
            let values: Vec<f64> = raw.iter().filter_map(Value::as_f64).collect();
            <[f64; 16]>::try_from(values).ok()
        })
        .unwrap_or(IDENTITY)
}

/// A binary glTF 1.0 model split into its scene JSON and binary body.
pub(super) struct LegacyGltf<'a> {
    json: Value,
    body: &'a [u8],
}

impl<'a> LegacyGltf<'a> {
    /// Whether `glb` is a version-1 binary glTF.
    pub(super) fn is_legacy(glb: &[u8]) -> bool {
        glb.get(..4) == Some(b"glTF") && u32_at(glb, 4) == Some(1)
    }

    pub(super) fn parse(glb: &'a [u8], url: &str) -> Result<Self, CityModelError> {
        let bad = |reason: &str| CityModelError::content(url, format!("glTF 1.0: {reason}"));
        let scene_len = u32_at(glb, 12).ok_or_else(|| bad("truncated header"))?;
        let scene = glb
            .get(20..20 + scene_len)
            .ok_or_else(|| bad("truncated scene"))?;
        let json = serde_json::from_slice(scene).map_err(|err| bad(&err.to_string()))?;
        let body = glb.get(20 + scene_len..).unwrap_or(&[]);
        Ok(Self { json, body })
    }

    /// The model's relative-to-centre origin, earth-centred.
    pub(super) fn rtc_center(&self) -> Option<[f64; 3]> {
        vec3(
            self.json
                .get("extensions")?
                .get("CESIUM_RTC")?
                .get("center")?,
        )
    }

    /// The extensions the model says it uses.
    pub(super) fn extensions_used(&self) -> Vec<String> {
        self.json
            .get("extensionsUsed")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|name| name.as_str().map(str::to_string))
            .collect()
    }

    fn positions_of(&self, accessor_id: &str) -> Vec<[f64; 3]> {
        let read = || {
            let accessor = self.json.get("accessors")?.get(accessor_id)?;
            let view = self
                .json
                .get("bufferViews")?
                .get(accessor.get("bufferView")?.as_str()?)?;
            let field = |v: &Value, key: &str| {
                v.get(key)
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
            };
            let is_float_vec3 = accessor.get("componentType")?.as_u64()? == 5126
                && accessor.get("type")?.as_str()? == "VEC3";
            if !is_float_vec3 {
                return None;
            }
            let base =
                field(view, "byteOffset").unwrap_or(0) + field(accessor, "byteOffset").unwrap_or(0);
            let stride = field(accessor, "byteStride")
                .filter(|s| *s > 0)
                .unwrap_or(12);
            let count = field(accessor, "count")?;
            let mut out = Vec::with_capacity(count);
            for i in 0..count {
                let raw = self.body.get(base + i * stride..base + i * stride + 12)?;
                let (chunks, _) = raw.as_chunks::<4>();
                let mut it = chunks.iter().map(|c| f64::from(f32::from_le_bytes(*c)));
                out.push([it.next()?, it.next()?, it.next()?]);
            }
            Some(out)
        };
        read().unwrap_or_default()
    }

    /// Every vertex of the default scene in the glTF's Y-up frame, relative to the origin.
    pub(super) fn positions(&self) -> Vec<[f64; 3]> {
        let roots: Vec<&str> = self
            .json
            .get("scene")
            .and_then(Value::as_str)
            .and_then(|id| self.json.get("scenes")?.get(id)?.get("nodes")?.as_array())
            .map(|nodes| nodes.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let mut out = Vec::new();
        let mut stack: Vec<(&str, [f64; 16], u8)> =
            roots.into_iter().map(|id| (id, IDENTITY, 0)).collect();
        while let Some((id, parent, depth)) = stack.pop() {
            let Some(node) = self.json.get("nodes").and_then(|n| n.get(id)) else {
                continue;
            };
            let world = mul(&parent, &matrix_of(node));
            let ids = |key: &str| {
                node.get(key)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
            };
            for mesh in ids("meshes") {
                let prims = self
                    .json
                    .get("meshes")
                    .and_then(|m| m.get(mesh)?.get("primitives")?.as_array());
                for accessor in prims
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.get("attributes")?.get("POSITION")?.as_str())
                {
                    out.extend(
                        self.positions_of(accessor)
                            .into_iter()
                            .map(|p| apply(&world, p)),
                    );
                }
            }
            // The depth bound keeps a cyclic node graph from hanging the walk.
            if depth < 32 {
                stack.extend(ids("children").map(|c| (c, world, depth.wrapping_add(1))));
            }
        }
        out
    }
}
