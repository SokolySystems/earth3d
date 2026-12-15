//! Check the bounded, self-contained container profile. The renderer validates geometry.

use super::{ArtifactRecord, PublishError, json, reject};
use serde_json::Value;
use std::{fs::File, io::Read, path::Path};

fn read_blocking(file: &mut File, path: &Path, size: usize) -> Result<Vec<u8>, PublishError> {
    let mut data = vec![0; size];
    file.read_exact(&mut data)
        .map_err(|source| PublishError::Io {
            path: path.to_owned(),
            source,
        })?;
    Ok(data)
}

fn word(bytes: &[u8], i: usize) -> Result<u32, PublishError> {
    let v = bytes
        .get(i..i + 4)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| reject("short GLB header"))?;
    Ok(u32::from_le_bytes(v))
}

pub(in crate::download::release) fn check_blocking(
    file: &mut File,
    path: &Path,
    art: &ArtifactRecord,
) -> Result<(), PublishError> {
    let invalid = || reject(format!("unsupported offline landmark {}", path.display()));
    if art.path.ends_with(".json") {
        if art.size_bytes > 65536 {
            return Err(invalid());
        }
        let doc: Value = json(&read_blocking(file, path, art.size_bytes as usize)?)?;
        if !valid_index(&doc) {
            return Err(invalid());
        }
        return Ok(());
    }
    let header = read_blocking(file, path, 20)?;
    let size = word(&header, 12)? as u64;
    if !header.starts_with(b"glTF")
        || word(&header, 4)? != 2
        || word(&header, 8)? as u64 != art.size_bytes
        || header.get(16..) != Some(b"JSON")
        || size > 4 << 20
        || !size.is_multiple_of(4)
        || size + 28 >= art.size_bytes
    {
        return Err(invalid());
    }
    let doc: Value = json(&read_blocking(file, path, size as usize)?)?;
    let bin = read_blocking(file, path, 8)?;
    let n = word(&bin, 0)? as u64;
    if bin.get(4..) != Some(b"BIN\0")
        || size + 28 + n != art.size_bytes
        || !n.is_multiple_of(4)
        || doc.pointer("/asset/version").and_then(Value::as_str) != Some("2.0")
        || doc
            .get("buffers")
            .and_then(Value::as_array)
            .is_none_or(|b| b.len() != 1)
        || doc
            .pointer("/buffers/0/byteLength")
            .and_then(Value::as_u64)
            .is_none_or(|len| len > n || n - len > 3)
        || has_reference(&doc)
        || doc.get("images").is_some()
        || doc.get("extensionsRequired") != Some(&serde_json::json!(["EXT_mesh_gpu_instancing"]))
    {
        return Err(invalid());
    }
    Ok(())
}

fn has_reference(value: &Value) -> bool {
    match value {
        Value::Array(a) => a.iter().any(has_reference),
        Value::Object(o) => o
            .iter()
            .any(|(k, v)| matches!(k.as_str(), "uri" | "url" | "schemaUri") || has_reference(v)),
        _ => false,
    }
}

fn valid_index(doc: &Value) -> bool {
    let text = |key| doc.pointer(key).and_then(Value::as_str);
    let mut metadata = doc.clone();
    for key in ["/root/content", "/root/children/0/content"] {
        let Some(Value::Object(obj)) = metadata.pointer_mut(key) else {
            return false;
        };
        obj.remove("uri");
    }
    !has_reference(&metadata)
        && text("/asset/version") == Some("1.1")
        && text("/asset/gltfUpAxis") == Some("Y")
        && text("/root/refine") == Some("REPLACE")
        && text("/root/content/uri") == Some("coarse.glb")
        && text("/root/children/0/content/uri") == Some("fine.glb")
        && doc
            .pointer("/root/children")
            .and_then(Value::as_array)
            .is_some_and(|v| v.len() == 1)
        && doc
            .pointer("/root/transform")
            .and_then(Value::as_array)
            .is_some_and(|v| v.len() == 16 && v.iter().all(Value::is_number))
        && doc
            .pointer("/root/boundingVolume/sphere")
            .and_then(Value::as_array)
            .is_some_and(|v| v.len() == 4 && v.iter().all(Value::is_number))
        && doc.pointer("/root/boundingVolume") == doc.pointer("/root/children/0/boundingVolume")
        && doc
            .pointer("/root/geometricError")
            .and_then(Value::as_f64)
            .is_some_and(|e| e > 0.)
        && doc
            .pointer("/root/children/0/geometricError")
            .and_then(Value::as_f64)
            == Some(0.)
        && ["/root", "/root/children/0"].iter().all(|p| {
            ["contents", "implicitTiling", "extensions"]
                .iter()
                .all(|k| doc.pointer(&format!("{p}/{k}")).is_none())
        })
        && doc.pointer("/root/children/0/children").is_none()
        && doc.pointer("/root/children/0/transform").is_none()
}
