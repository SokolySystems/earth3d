//! Instanced tiles (`i3dm`) as glTF with `EXT_mesh_gpu_instancing`. Instancing is kept rather
//! than expanded: it is the 3D Tiles 1.1 form of the same content, a renderer draws each
//! prototype in one call, and a tile stays a few kilobytes because the prototype's texture is
//! written once per layer and referenced by every tile that uses it.

use serde_json::{Value, json};

use super::container::InstancedModel;
use super::error::CityModelError;
use super::frame::vec3;
use super::frame::{add3, ecef_to_geodetic, placed_meshes, sub3, z_up_to_y_up};
use super::glb::Gltf;

const GPU_INSTANCING: &str = "EXT_mesh_gpu_instancing";

/// Placement of every instance of one prototype, in the tile's Z-up earth-centred frame.
pub(super) struct Instances {
    /// Earth-centred positions.
    pub positions: Vec<[f64; 3]>,
    /// Unit right and up axes per instance; `None` when the tile leaves instances unrotated.
    pub axes: Option<Vec<([f64; 3], [f64; 3])>>,
    /// Scale along the instance's own right, up and forward axes.
    pub scales: Vec<[f64; 3]>,
}

fn f32s(binary: &[u8], table: &Value, key: &str, count: usize) -> Option<Vec<f32>> {
    let offset = usize::try_from(table.get(key)?.get("byteOffset")?.as_u64()?).ok()?;
    let raw = binary.get(offset..offset.checked_add(count.checked_mul(4)?)?)?;
    Some(
        raw.as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect(),
    )
}

fn u16s(binary: &[u8], table: &Value, key: &str, count: usize) -> Option<Vec<u16>> {
    let offset = usize::try_from(table.get(key)?.get("byteOffset")?.as_u64()?).ok()?;
    let raw = binary.get(offset..offset.checked_add(count.checked_mul(2)?)?)?;
    Some(
        raw.as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect(),
    )
}

fn rows3(values: &[f32]) -> Vec<[f64; 3]> {
    values
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| c.map(f64::from))
        .collect()
}

/// Decodes the feature table of an instanced tile.
pub(super) fn read_instances(
    model: &InstancedModel<'_>,
    url: &str,
) -> Result<Instances, CityModelError> {
    let (table, binary) = (&model.feature_table, model.feature_binary);
    let bad = |reason: &str| CityModelError::content(url, format!("i3dm feature table: {reason}"));
    let count = table
        .get("INSTANCES_LENGTH")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| bad("no INSTANCES_LENGTH"))?;
    for key in ["NORMAL_UP_OCT32P", "NORMAL_RIGHT_OCT32P"] {
        if table.get(key).is_some() {
            return Err(CityModelError::unsupported(url, format!("i3dm {key}")));
        }
    }
    if table.get("EAST_NORTH_UP").and_then(Value::as_bool) == Some(true) {
        return Err(CityModelError::unsupported(url, "i3dm EAST_NORTH_UP"));
    }
    let positions: Vec<[f64; 3]> = if table.get("POSITION").is_some() {
        let rtc = table.get("RTC_CENTER").and_then(vec3).unwrap_or([0.0; 3]);
        rows3(&f32s(binary, table, "POSITION", count * 3).ok_or_else(|| bad("POSITION"))?)
            .into_iter()
            .map(|p| add3(p, rtc))
            .collect()
    } else {
        let offset = table.get("QUANTIZED_VOLUME_OFFSET").and_then(vec3);
        let scale = table.get("QUANTIZED_VOLUME_SCALE").and_then(vec3);
        let (Some(offset), Some(scale)) = (offset, scale) else {
            return Err(bad("neither POSITION nor a quantized volume"));
        };
        u16s(binary, table, "POSITION_QUANTIZED", count * 3)
            .ok_or_else(|| bad("POSITION_QUANTIZED"))?
            .as_chunks::<3>()
            .0
            .iter()
            .map(|q| {
                let unit = q.map(|v| f64::from(v) / 65535.0);
                add3(
                    offset,
                    [unit[0] * scale[0], unit[1] * scale[1], unit[2] * scale[2]],
                )
            })
            .collect()
    };
    let axes = match (
        f32s(binary, table, "NORMAL_UP", count * 3),
        f32s(binary, table, "NORMAL_RIGHT", count * 3),
    ) {
        (Some(up), Some(right)) => Some(rows3(&right).into_iter().zip(rows3(&up)).collect()),
        _ => None,
    };
    let scales = if let Some(s) = f32s(binary, table, "SCALE_NON_UNIFORM", count * 3) {
        rows3(&s)
    } else if let Some(s) = f32s(binary, table, "SCALE", count) {
        s.iter().map(|v| [f64::from(*v); 3]).collect()
    } else {
        vec![[1.0; 3]; count]
    };
    if positions.len() != count || scales.len() != count {
        return Err(bad("attribute shorter than INSTANCES_LENGTH"));
    }
    Ok(Instances {
        positions,
        axes,
        scales,
    })
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalized(v: [f64; 3]) -> [f64; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len < 1e-12 {
        return v;
    }
    [v[0] / len, v[1] / len, v[2] / len]
}

/// Unit quaternion `[x, y, z, w]` of the rotation whose columns are `x`, `y`, `z`.
fn quaternion(x: [f64; 3], y: [f64; 3], z: [f64; 3]) -> [f64; 4] {
    let (m00, m11, m22) = (x[0], y[1], z[2]);
    let trace = m00 + m11 + m22;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [
            (y[2] - z[1]) / s,
            (z[0] - x[2]) / s,
            (x[1] - y[0]) / s,
            s / 4.0,
        ]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [
            s / 4.0,
            (y[0] + x[1]) / s,
            (z[0] + x[2]) / s,
            (y[2] - z[1]) / s,
        ]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [
            (y[0] + x[1]) / s,
            s / 4.0,
            (z[1] + y[2]) / s,
            (z[0] - x[2]) / s,
        ]
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [
            (z[0] + x[2]) / s,
            (z[1] + y[2]) / s,
            s / 4.0,
            (x[1] - y[0]) / s,
        ]
    };
    let len = q.iter().map(|c| c * c).sum::<f64>().sqrt();
    q.map(|c| c / len)
}

/// Per-instance translation, rotation and scale in the glTF's Y-up frame, relative to
/// `origin`.
///
/// A 1.0 instance transform acts on the model after its Y-up to Z-up turn, so in the tile
/// frame the model's height axis is the instance's *forward* axis (right × up). Moving that
/// transform inside the glTF conjugates it with the axis turn: the columns become right,
/// forward and -up, and the up and forward scales trade places.
pub(super) struct InstanceTransforms {
    pub translations: Vec<f32>,
    pub rotations: Vec<f32>,
    pub scales: Vec<f32>,
}

pub(super) fn instance_transforms(instances: &Instances, origin: [f64; 3]) -> InstanceTransforms {
    let mut out = InstanceTransforms {
        translations: Vec::new(),
        rotations: Vec::new(),
        scales: Vec::new(),
    };
    for (i, (position, scale)) in instances
        .positions
        .iter()
        .zip(&instances.scales)
        .enumerate()
    {
        let relative = sub3(*position, origin);
        out.translations
            .extend(z_up_to_y_up(relative).map(|v| v as f32));
        let (right, up) = instances
            .axes
            .as_ref()
            .and_then(|a| a.get(i).copied())
            .unwrap_or(([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        let right = normalized(right);
        let forward = normalized(cross(right, up));
        let up = cross(forward, right);
        let minus_up = up.map(|v| -v);
        let q = quaternion(
            z_up_to_y_up(right),
            z_up_to_y_up(forward),
            z_up_to_y_up(minus_up),
        );
        out.rotations.extend(q.map(|v| v as f32));
        out.scales
            .extend([scale[0], scale[2], scale[1]].map(|v| v as f32));
    }
    out
}

/// Centre of the instances' bounding box, used as the tile origin so that the single-precision
/// translations stay small.
pub(super) fn instances_origin(sets: &[Instances]) -> Option<[f64; 3]> {
    let mut min = [f64::MAX; 3];
    let mut max = [f64::MIN; 3];
    let mut any = false;
    for p in sets.iter().flat_map(|s| &s.positions) {
        any = true;
        min = [min[0].min(p[0]), min[1].min(p[1]), min[2].min(p[2])];
        max = [max[0].max(p[0]), max[1].max(p[1]), max[2].max(p[2])];
    }
    any.then(|| add3(min, max).map(|v| v * 0.5))
}

/// Geographic extent `(min_lon, min_lat, max_lon, max_lat)` of the instances.
pub(super) fn instances_extent(sets: &[Instances]) -> Option<[f64; 4]> {
    let mut extent: Option<[f64; 4]> = None;
    for p in sets.iter().flat_map(|s| &s.positions) {
        let (lon, lat, _) = ecef_to_geodetic(*p);
        let e = extent.get_or_insert([lon, lat, lon, lat]);
        *e = [e[0].min(lon), e[1].min(lat), e[2].max(lon), e[3].max(lat)];
    }
    extent
}

/// Attaches `transforms` to every mesh node that `prototype` contributed to `tile`
/// (`first_node` onward).
///
/// The extension places instances in the node's own frame, so a prototype whose mesh nodes
/// carry a transform of their own would need each instance conjugated by it; published
/// prototypes are unit models at the origin, and anything else is refused, not misplaced.
pub(super) fn attach_instances(
    tile: &mut Gltf,
    first_node: usize,
    transforms: &InstanceTransforms,
    url: &str,
) -> Result<(), CityModelError> {
    let refuse = || CityModelError::unsupported(url, "instanced prototype with node transforms");
    let placed = placed_meshes(tile).ok_or_else(refuse)?;
    let identity = |m: &[f64; 16]| {
        m.iter()
            .enumerate()
            .all(|(i, v)| (v - if i % 5 == 0 { 1.0 } else { 0.0 }).abs() < 1e-9)
    };
    let nodes: Vec<usize> = placed
        .iter()
        .filter(|p| p.node >= first_node)
        .map(|p| identity(&p.matrix).then_some(p.node).ok_or_else(refuse))
        .collect::<Result<_, _>>()?;
    for node in nodes {
        attach_node(tile, node, transforms);
    }
    Ok(())
}

pub(super) fn attach_node(tile: &mut Gltf, node: usize, transforms: &InstanceTransforms) {
    let attributes = json!({
        "TRANSLATION": tile.push_f32_accessor(&transforms.translations, "VEC3", 3),
        "ROTATION": tile.push_f32_accessor(&transforms.rotations, "VEC4", 4),
        "SCALE": tile.push_f32_accessor(&transforms.scales, "VEC3", 3),
    });
    if let Some(node) = tile
        .array_mut("nodes")
        .and_then(|n| n.get_mut(node))
        .and_then(Value::as_object_mut)
    {
        node.insert(
            "extensions".into(),
            json!({ GPU_INSTANCING: { "attributes": attributes } }),
        );
    }
    tile.use_extension(GPU_INSTANCING);
    if let Some(required) = tile.array_mut("extensionsRequired")
        && !required.iter().any(|v| v == GPU_INSTANCING)
    {
        required.push(Value::String(GPU_INSTANCING.into()));
    }
}
