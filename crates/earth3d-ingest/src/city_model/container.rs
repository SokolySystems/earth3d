//! 3D Tiles 1.0 tile containers: `cmpt` composites and the `b3dm` / `i3dm` payloads inside.

use serde_json::Value;

use super::error::CityModelError;

/// A batched model: one glTF with a per-vertex batch id.
pub(super) struct BatchedModel<'a> {
    /// Feature table JSON (`BATCH_LENGTH`, optional `RTC_CENTER`).
    pub feature_table: Value,
    /// Batch table JSON, `Null` when the tile has none.
    pub batch_table: Value,
    /// Binary glTF.
    pub glb: &'a [u8],
}

/// An instanced model: one glTF placed many times.
pub(super) struct InstancedModel<'a> {
    /// Feature table JSON (instance count and attribute offsets).
    pub feature_table: Value,
    /// Feature table binary body the offsets point into.
    pub feature_binary: &'a [u8],
    /// The model: embedded binary glTF, or a URI relative to the tile.
    pub model: InstancedGltf<'a>,
}

/// Where an instanced tile keeps its model.
pub(super) enum InstancedGltf<'a> {
    /// Binary glTF inside the tile.
    Embedded(&'a [u8]),
    /// URI of a binary glTF, relative to the tile.
    Uri(String),
}

/// Leaf payloads of a tile after composites are unwrapped.
#[derive(Default)]
pub(super) struct TilePayloads<'a> {
    pub batched: Vec<BatchedModel<'a>>,
    pub instanced: Vec<InstancedModel<'a>>,
    /// Inner tiles of other formats (vector, point cloud), which have no glTF equivalent here.
    pub skipped: usize,
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<usize> {
    let raw = bytes.get(offset..offset.checked_add(4)?)?;
    let arr: [u8; 4] = raw.try_into().ok()?;
    usize::try_from(u32::from_le_bytes(arr)).ok()
}

fn section<'a>(bytes: &'a [u8], cursor: &mut usize, len: usize) -> Option<&'a [u8]> {
    let end = cursor.checked_add(len)?;
    let out = bytes.get(*cursor..end)?;
    *cursor = end;
    Some(out)
}

/// Table JSON is padded with spaces; an absent table is `Null`.
fn table_json(raw: &[u8], url: &str, what: &str) -> Result<Value, CityModelError> {
    if raw.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(raw)
        .map_err(|err| CityModelError::content(url, format!("{what} JSON: {err}")))
}

/// Splits `bytes` into its batched and instanced models, descending through composites.
pub(super) fn unwrap_tile<'a>(
    bytes: &'a [u8],
    url: &str,
) -> Result<TilePayloads<'a>, CityModelError> {
    let mut out = TilePayloads::default();
    unwrap_into(bytes, url, 0, &mut out)?;
    Ok(out)
}

/// Composites may nest; real ones are one level deep, and the bound stops a crafted file.
const MAX_COMPOSITE_DEPTH: u8 = 8;

fn unwrap_into<'a>(
    bytes: &'a [u8],
    url: &str,
    depth: u8,
    out: &mut TilePayloads<'a>,
) -> Result<(), CityModelError> {
    let truncated = || CityModelError::content(url, "truncated tile header");
    match bytes.get(..4).ok_or_else(truncated)? {
        b"cmpt" => {
            if depth >= MAX_COMPOSITE_DEPTH {
                return Err(CityModelError::content(url, "composite nested too deeply"));
            }
            let count = u32_at(bytes, 12).ok_or_else(truncated)?;
            let mut cursor = 16_usize;
            for _ in 0..count {
                let len = cursor
                    .checked_add(8)
                    .and_then(|at| u32_at(bytes, at))
                    .ok_or_else(truncated)?;
                let inner = section(bytes, &mut cursor, len).ok_or_else(truncated)?;
                unwrap_into(inner, url, depth.wrapping_add(1), out)?;
            }
        }
        b"b3dm" => out.batched.push(parse_b3dm(bytes, url)?),
        b"i3dm" => out.instanced.push(parse_i3dm(bytes, url)?),
        _ => out.skipped = out.skipped.wrapping_add(1),
    }
    Ok(())
}

/// Reads the four table lengths that follow magic, version and byte length.
fn table_lengths(bytes: &[u8]) -> Option<[usize; 4]> {
    Some([
        u32_at(bytes, 12)?,
        u32_at(bytes, 16)?,
        u32_at(bytes, 20)?,
        u32_at(bytes, 24)?,
    ])
}

fn parse_b3dm<'a>(bytes: &'a [u8], url: &str) -> Result<BatchedModel<'a>, CityModelError> {
    let truncated = || CityModelError::content(url, "truncated b3dm");
    let [ft_json, ft_bin, bt_json, bt_bin] = table_lengths(bytes).ok_or_else(truncated)?;
    let mut cursor = 28_usize;
    let feature_json = section(bytes, &mut cursor, ft_json).ok_or_else(truncated)?;
    section(bytes, &mut cursor, ft_bin).ok_or_else(truncated)?;
    let batch_json = section(bytes, &mut cursor, bt_json).ok_or_else(truncated)?;
    section(bytes, &mut cursor, bt_bin).ok_or_else(truncated)?;
    let glb = bytes.get(cursor..).ok_or_else(truncated)?;
    if glb.get(..4) != Some(b"glTF") {
        // Tiles written before the feature table existed put the glTF elsewhere.
        return Err(CityModelError::unsupported(
            url,
            "b3dm without a feature-table header (pre-1.0 layout)",
        ));
    }
    Ok(BatchedModel {
        feature_table: table_json(feature_json, url, "b3dm feature table")?,
        batch_table: table_json(batch_json, url, "b3dm batch table")?,
        glb,
    })
}

fn parse_i3dm<'a>(bytes: &'a [u8], url: &str) -> Result<InstancedModel<'a>, CityModelError> {
    let truncated = || CityModelError::content(url, "truncated i3dm");
    let [ft_json, ft_bin, bt_json, bt_bin] = table_lengths(bytes).ok_or_else(truncated)?;
    let gltf_format = u32_at(bytes, 28).ok_or_else(truncated)?;
    let mut cursor = 32_usize;
    let feature_json = section(bytes, &mut cursor, ft_json).ok_or_else(truncated)?;
    let feature_binary = section(bytes, &mut cursor, ft_bin).ok_or_else(truncated)?;
    section(bytes, &mut cursor, bt_json).ok_or_else(truncated)?;
    section(bytes, &mut cursor, bt_bin).ok_or_else(truncated)?;
    let body = bytes.get(cursor..).ok_or_else(truncated)?;
    let model = if gltf_format == 0 {
        let uri = String::from_utf8_lossy(body);
        InstancedGltf::Uri(
            uri.trim_matches(|c: char| c.is_whitespace() || c == '\0')
                .into(),
        )
    } else {
        InstancedGltf::Embedded(body)
    };
    Ok(InstancedModel {
        feature_table: table_json(feature_json, url, "i3dm feature table")?,
        feature_binary,
        model,
    })
}
