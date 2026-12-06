//! Binary glTF 2.0 read and write, with just enough accessor decoding to place a model and
//! renumber its feature ids. The JSON stays a [`Value`] tree so everything the mirror does
//! not touch is written back as published.

use serde_json::{Map, Value, json};

use super::error::CityModelError;

const GLB_MAGIC: &[u8; 4] = b"glTF";
const CHUNK_JSON: u32 = 0x4E4F_534A;
const CHUNK_BIN: u32 = 0x004E_4942;

pub(super) const COMPONENT_UNSIGNED_BYTE: u64 = 5121;
pub(super) const COMPONENT_UNSIGNED_SHORT: u64 = 5123;
pub(super) const COMPONENT_UNSIGNED_INT: u64 = 5125;
pub(super) const COMPONENT_FLOAT: u64 = 5126;

/// A glTF asset: its JSON document and the one binary buffer of a `.glb`.
#[derive(Clone, Debug)]
pub(super) struct Gltf {
    pub json: Value,
    pub bin: Vec<u8>,
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let raw = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(raw.try_into().ok()?))
}

impl Gltf {
    /// An asset with no content yet.
    pub(super) fn empty() -> Self {
        Self {
            json: json!({ "asset": { "version": "2.0" } }),
            bin: Vec::new(),
        }
    }

    /// Parses a version-2 `.glb`.
    pub(super) fn parse(glb: &[u8], url: &str) -> Result<Self, CityModelError> {
        let bad = |reason: &str| CityModelError::content(url, format!("glb: {reason}"));
        if glb.get(..4) != Some(GLB_MAGIC) {
            return Err(bad("missing glTF magic"));
        }
        if u32_at(glb, 4) != Some(2) {
            return Err(CityModelError::unsupported(
                url,
                "binary glTF other than version 2",
            ));
        }
        let (mut json, mut bin) = (None, Vec::new());
        let mut cursor = 12_usize;
        while let (Some(len), Some(kind)) = (u32_at(glb, cursor), u32_at(glb, cursor + 4)) {
            let start = cursor + 8;
            let end = start
                .checked_add(len as usize)
                .ok_or_else(|| bad("chunk length overflows"))?;
            let body = glb.get(start..end).ok_or_else(|| bad("truncated chunk"))?;
            match kind {
                CHUNK_JSON => {
                    json = Some(
                        serde_json::from_slice::<Value>(body)
                            .map_err(|err| bad(&format!("JSON chunk: {err}")))?,
                    );
                }
                CHUNK_BIN if bin.is_empty() => bin = body.to_vec(),
                _ => {}
            }
            cursor = end;
        }
        let json = json.ok_or_else(|| bad("no JSON chunk"))?;
        if !json.is_object() {
            return Err(bad("JSON chunk is not an object"));
        }
        Ok(Self { json, bin })
    }

    /// Serialises to `.glb`, declaring the binary chunk as buffer 0.
    pub(super) fn to_glb(&self) -> Result<Vec<u8>, CityModelError> {
        let mut doc = self.json.clone();
        if let Some(obj) = doc.as_object_mut() {
            if self.bin.is_empty() {
                obj.remove("buffers");
            } else {
                obj.insert("buffers".into(), json!([{ "byteLength": self.bin.len() }]));
            }
        }
        let mut text = serde_json::to_vec(&doc).map_err(|err| CityModelError::Content {
            url: "glb output".into(),
            reason: err.to_string(),
        })?;
        pad_to_four(&mut text, b' ');
        let mut bin = self.bin.clone();
        pad_to_four(&mut bin, 0);
        let bin_chunk = if bin.is_empty() { 0 } else { 8 + bin.len() };
        let total = 12 + 8 + text.len() + bin_chunk;
        let as_u32 = |n: usize| {
            u32::try_from(n).map_err(|_| CityModelError::Content {
                url: "glb output".into(),
                reason: format!("{n} bytes exceed the 4 GiB glb limit"),
            })
        };
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(GLB_MAGIC);
        out.extend_from_slice(&2_u32.to_le_bytes());
        out.extend_from_slice(&as_u32(total)?.to_le_bytes());
        out.extend_from_slice(&as_u32(text.len())?.to_le_bytes());
        out.extend_from_slice(&CHUNK_JSON.to_le_bytes());
        out.extend_from_slice(&text);
        if !bin.is_empty() {
            out.extend_from_slice(&as_u32(bin.len())?.to_le_bytes());
            out.extend_from_slice(&CHUNK_BIN.to_le_bytes());
            out.extend_from_slice(&bin);
        }
        Ok(out)
    }

    /// The top-level array `key`, created empty when absent.
    pub(super) fn array_mut(&mut self, key: &str) -> Option<&mut Vec<Value>> {
        self.json
            .as_object_mut()?
            .entry(key)
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
    }

    /// The top-level array `key`, empty when absent.
    pub(super) fn array(&self, key: &str) -> &[Value] {
        self.json
            .get(key)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    /// Appends `bytes` 4-byte aligned as a new buffer view and returns its index.
    pub(super) fn push_view(&mut self, bytes: &[u8]) -> usize {
        pad_to_four(&mut self.bin, 0);
        let offset = self.bin.len();
        self.bin.extend_from_slice(bytes);
        let view = json!({ "buffer": 0, "byteOffset": offset, "byteLength": bytes.len() });
        self.push("bufferViews", view)
    }

    /// Appends `value` to the top-level array `key` and returns its index.
    pub(super) fn push(&mut self, key: &str, value: Value) -> usize {
        match self.array_mut(key) {
            Some(arr) => {
                arr.push(value);
                arr.len() - 1
            }
            None => 0,
        }
    }

    /// Appends `values` as a float accessor of `kind` (`SCALAR`, `VEC3`, …) with `width`
    /// components and returns its index.
    pub(super) fn push_f32_accessor(&mut self, values: &[f32], kind: &str, width: usize) -> usize {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.push_view(&bytes);
        let accessor = json!({
            "bufferView": view,
            "componentType": COMPONENT_FLOAT,
            "count": values.len() / width.max(1),
            "type": kind,
        });
        self.push("accessors", accessor)
    }

    /// Appends `indices` as an unsigned 32-bit index accessor and returns its index.
    pub(super) fn push_index_accessor(&mut self, indices: &[u32]) -> usize {
        let bytes: Vec<u8> = indices.iter().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.push_view(&bytes);
        let accessor = json!({
            "bufferView": view,
            "componentType": COMPONENT_UNSIGNED_INT,
            "count": indices.len(),
            "type": "SCALAR",
        });
        self.push("accessors", accessor)
    }

    /// Records `name` in `extensionsUsed` once.
    pub(super) fn use_extension(&mut self, name: &str) {
        if let Some(used) = self.array_mut("extensionsUsed")
            && !used.iter().any(|v| v == name)
        {
            used.push(Value::String(name.into()));
        }
    }

    /// Decodes accessor `index` as rows of `f32` (integer components are widened).
    pub(super) fn read_accessor(&self, index: usize) -> Option<Vec<Vec<f32>>> {
        let acc = self.array("accessors").get(index)?;
        let width = match acc.get("type")?.as_str()? {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            _ => return None,
        };
        let component = acc.get("componentType")?.as_u64()?;
        let size = match component {
            COMPONENT_UNSIGNED_BYTE => 1,
            COMPONENT_UNSIGNED_SHORT => 2,
            COMPONENT_UNSIGNED_INT | COMPONENT_FLOAT => 4,
            _ => return None,
        };
        let count = usize_field(acc, "count")?;
        let view = self
            .array("bufferViews")
            .get(usize_field(acc, "bufferView")?)?;
        let base = usize_field(view, "byteOffset").unwrap_or(0)
            + usize_field(acc, "byteOffset").unwrap_or(0);
        let stride = usize_field(view, "byteStride")
            .filter(|s| *s > 0)
            .unwrap_or(width * size);
        let mut rows = Vec::with_capacity(count);
        for i in 0..count {
            let at = base.checked_add(i.checked_mul(stride)?)?;
            let mut row = Vec::with_capacity(width);
            for c in 0..width {
                let raw = self.bin.get(at + c * size..at + (c + 1) * size)?;
                row.push(match (component, raw) {
                    (COMPONENT_UNSIGNED_BYTE, [b]) => f32::from(*b),
                    (COMPONENT_UNSIGNED_SHORT, [a, b]) => f32::from(u16::from_le_bytes([*a, *b])),
                    (COMPONENT_UNSIGNED_INT, [a, b, c, d]) => {
                        u32::from_le_bytes([*a, *b, *c, *d]) as f32
                    }
                    (_, [a, b, c, d]) => f32::from_le_bytes([*a, *b, *c, *d]),
                    _ => return None,
                });
            }
            rows.push(row);
        }
        Some(rows)
    }
}

pub(super) fn usize_field(value: &Value, key: &str) -> Option<usize> {
    usize::try_from(value.get(key)?.as_u64()?).ok()
}

fn pad_to_four(bytes: &mut Vec<u8>, fill: u8) {
    while !bytes.len().is_multiple_of(4) {
        bytes.push(fill);
    }
}

/// Removes `name` from the asset's extension declarations and its top-level extension object,
/// dropping declarations left empty (an empty `extensionsUsed` is invalid glTF).
pub(super) fn drop_extension(root: &mut Map<String, Value>, name: &str) {
    for key in ["extensionsUsed", "extensionsRequired"] {
        let emptied = root.get_mut(key).and_then(Value::as_array_mut).map(|list| {
            list.retain(|v| v != name);
            list.is_empty()
        });
        if emptied == Some(true) {
            root.remove(key);
        }
    }
    let emptied = root
        .get_mut("extensions")
        .and_then(Value::as_object_mut)
        .map(|ext| {
            ext.remove(name);
            ext.is_empty()
        });
    if emptied == Some(true) {
        root.remove("extensions");
    }
}
