//! Strict reader for the static instanced profile emitted by pack-landmark.
//! Keep accessors in their native layout so no triangle expansion is needed.

use super::{BufferId, LandmarkError, Level, Stream};
use serde_json::Value;
use std::ops::Range;

type Result<T> = std::result::Result<T, LandmarkError>;
const INSTANCE: &str = "EXT_mesh_gpu_instancing";
const BAD: LandmarkError = LandmarkError::Profile;

#[derive(Clone)]
pub(super) struct Batch {
    pub vertices: [Range<u64>; 6],
    pub indices: Range<u64>,
    pub count: u32,
    pub instances: u32,
}

struct View<'a> {
    doc: &'a Value,
    bin: &'a [u8],
}

struct Column {
    range: Range<u64>,
    count: u32,
}

fn at<'a>(doc: &'a Value, key: &str, id: &Value) -> Result<&'a Value> {
    doc.get(key)
        .and_then(|a| a.get(usize::try_from(id.as_u64()?).ok()?))
        .ok_or(BAD)
}

fn field(a: &Value, key: &str) -> Result<u64> {
    a.get(key).map_or(Ok(0), |v| v.as_u64().ok_or(BAD))
}

impl View<'_> {
    fn column(&self, id: &Value, ty: &str) -> Result<Column> {
        let a = at(self.doc, "accessors", id)?;
        let v = at(self.doc, "bufferViews", a.get("bufferView").ok_or(BAD)?)?;
        let (component, stride) = match ty {
            "SCALAR" => (5125, 4u64),
            "VEC3" => (5126, 12),
            "VEC4" => (5126, 16),
            _ => return Err(BAD),
        };
        let count = u32::try_from(field(a, "count")?).map_err(|_| BAD)?;
        let start = field(v, "byteOffset")?;
        let end = start.checked_add(u64::from(count) * stride).ok_or(BAD)?;
        if count == 0
            || field(a, "componentType")? != component
            || a.get("type").and_then(Value::as_str) != Some(ty)
            || a.get("normalized").is_some_and(|v| v != false)
            || a.get("sparse").is_some()
            || field(a, "byteOffset")? != 0
            || field(v, "buffer")? != 0
            || field(v, "byteStride")? != 0
            || field(v, "byteLength")? != end - start
            || !start.is_multiple_of(4)
            || end > self.bin.len() as u64
        {
            return Err(BAD);
        }
        Ok(Column {
            range: start..end,
            count,
        })
    }

    fn words(&self, col: &Column) -> Result<impl Iterator<Item = [u8; 4]> + '_> {
        let r = &col.range;
        Ok(self
            .bin
            .get(r.start as usize..r.end as usize)
            .ok_or(BAD)?
            .as_chunks::<4>()
            .0
            .iter()
            .copied())
    }

    fn batch(&self, node: &Value, offset: u64, work: &mut u64) -> Result<Batch> {
        if ["matrix", "translation", "rotation", "scale", "children"]
            .iter()
            .any(|k| node.get(k).is_some())
        {
            return Err(BAD);
        }
        let mesh = at(self.doc, "meshes", node.get("mesh").ok_or(BAD)?)?;
        let [part] = mesh
            .get("primitives")
            .and_then(Value::as_array)
            .ok_or(BAD)?
            .as_slice()
        else {
            return Err(BAD);
        };
        let attrs = part.get("attributes").ok_or(BAD)?;
        let trs = node
            .get("extensions")
            .and_then(|v| v.get(INSTANCE))
            .and_then(|v| v.get("attributes"))
            .ok_or(BAD)?;
        let pos = self.column(attrs.get("POSITION").ok_or(BAD)?, "VEC3")?;
        let n = self.column(attrs.get("NORMAL").ok_or(BAD)?, "VEC3")?;
        let idx = self.column(part.get("indices").ok_or(BAD)?, "SCALAR")?;
        let t = self.column(trs.get("TRANSLATION").ok_or(BAD)?, "VEC3")?;
        let q = self.column(trs.get("ROTATION").ok_or(BAD)?, "VEC4")?;
        let s = self.column(trs.get("SCALE").ok_or(BAD)?, "VEC3")?;
        *work = work.saturating_add(u64::from(idx.count) * u64::from(t.count));
        if *work > 6_000_000
            || !idx.count.is_multiple_of(3)
            || n.count != pos.count
            || t.count != q.count
            || s.count != t.count
            || self
                .words(&idx)?
                .any(|x| u32::from_le_bytes(x) >= pos.count)
        {
            return Err(BAD);
        }
        for c in [&pos, &n, &t, &s, &q] {
            if self
                .words(c)?
                .map(f32::from_le_bytes)
                .any(|v| !v.is_finite() || v.abs() > 100_000.0)
            {
                return Err(BAD);
            }
        }
        if self.words(&s)?.map(f32::from_le_bytes).any(|v| v <= 0.) {
            return Err(BAD);
        }
        let mut rot = self.words(&q)?.map(f32::from_le_bytes);
        for _ in 0..q.count {
            let norm = rot.by_ref().take(4).map(|x| x * x).sum::<f32>();
            if (norm - 1.0).abs() > 0.001 {
                return Err(BAD);
            }
        }
        Ok(Batch {
            vertices: [
                pos.range,
                n.range,
                t.range,
                q.range,
                s.range,
                offset..offset + u64::from(t.count) * 8,
            ],
            indices: idx.range,
            count: idx.count,
            instances: t.count,
        })
    }
}

fn color(doc: &Value, node: &Value) -> Result<([u8; 3], bool)> {
    let mesh = at(doc, "meshes", node.get("mesh").ok_or(BAD)?)?;
    let p = mesh.pointer("/primitives/0").ok_or(BAD)?;
    let mat = at(doc, "materials", p.get("material").ok_or(BAD)?)?;
    let rgba = mat
        .pointer("/pbrMetallicRoughness/baseColorFactor")
        .ok_or(BAD)?;
    let [r, g, b, a]: [f32; 4] = serde_json::from_value(rgba.clone())?;
    if a != 1.0 || [r, g, b].iter().any(|v| !(0.0..=1.0).contains(v)) {
        return Err(BAD);
    }
    if p.get("mode").is_some_and(|m| m != 4) || mat.get("alphaMode").is_some_and(|m| m != "OPAQUE")
    {
        return Err(BAD);
    }
    Ok((
        [r, g, b].map(|c| (255. * c).round() as u8),
        mat.get("doubleSided")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    ))
}

pub(super) fn level(
    bytes: &[u8],
    reserved: u64,
    available: u64,
    emission: &impl Fn([u8; 3], [f32; 3]) -> [u8; 3],
) -> Result<Level> {
    if bytes.len() > 32 << 20 {
        return Err(BAD);
    }
    if bytes.len() < 20 || bytes.get(8..12) != Some((bytes.len() as u32).to_le_bytes().as_slice()) {
        return Err(BAD);
    }
    let glb = gltf::binary::Glb::from_slice(bytes)?;
    let doc: Value = serde_json::from_slice(&glb.json)?;
    let bin = glb.bin.ok_or(BAD)?;
    let nodes = doc.get("nodes").and_then(Value::as_array).ok_or(BAD)?;
    if doc.pointer("/asset/version").and_then(Value::as_str) != Some("2.0")
        || doc.get("scene").and_then(Value::as_u64) != Some(0)
        || ["animations", "textures", "images", "skins"]
            .iter()
            .any(|k| doc.get(k).is_some())
        || nodes.is_empty()
        || nodes.len() > 64
        || !bin.len().is_multiple_of(4)
        || doc.get("extensionsRequired") != Some(&serde_json::json!([INSTANCE]))
        || doc.pointer("/scenes/0/nodes")
            != Some(&serde_json::json!((0..nodes.len()).collect::<Vec<_>>()))
        || doc.get("buffers") != Some(&serde_json::json!([{"byteLength":bin.len()}]))
    {
        return Err(BAD);
    }
    let view = View {
        doc: &doc,
        bin: &bin,
    };
    // Reject over-budget levels before copying any payload or evaluating
    // the application's emission palette for potentially thousands of parts.
    let mut size = 0;
    let mut work = 0;
    let mut batches = Vec::new();
    for node in nodes {
        let batch = view.batch(node, size, &mut work)?;
        size = batch.vertices[5].end;
        batches.push(batch);
    }
    let needed = reserved
        .saturating_add(bin.len() as u64)
        .saturating_add(size);
    if needed > available {
        return Err(LandmarkError::Budget { needed, available });
    }
    let data = palette(&view, nodes, &batches, size as usize, emission)?;
    Ok(Level {
        geometry: Stream {
            data: bin.as_ref().into(),
            id: BufferId::Geometry(0),
        },
        palette: Stream {
            data: data.into(),
            id: BufferId::Palette(0),
        },
        batches,
        triangles: work / 3,
    })
}

fn palette(
    view: &View<'_>,
    nodes: &[Value],
    batches: &[Batch],
    size: usize,
    emission: &impl Fn([u8; 3], [f32; 3]) -> [u8; 3],
) -> Result<Vec<u8>> {
    let mut data = Vec::with_capacity(size);
    for (node, batch) in nodes.iter().zip(batches) {
        let (rgb, both) = color(view.doc, node)?;
        let range = &batch.vertices[2];
        let translations = view
            .bin
            .get(range.start as usize..range.end as usize)
            .ok_or(BAD)?;
        for v in translations.as_chunks::<12>().0 {
            let mut offset = [0.; 3];
            for (out, word) in offset.iter_mut().zip(v.as_chunks::<4>().0) {
                *out = f32::from_le_bytes(*word);
            }
            data.extend_from_slice(&rgb);
            data.push(if both { 255 } else { 0 });
            data.extend_from_slice(&emission(rgb, offset));
            data.push(255);
        }
    }
    Ok(data)
}
