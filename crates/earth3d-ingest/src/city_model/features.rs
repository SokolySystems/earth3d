//! The features of a batched tile, read from its per-vertex batch ids: how much of each
//! feature's surface carries a photo texture and what ground it stands on, and the removal of
//! chosen triangles from a tile's primitives.

use std::collections::HashMap;

use serde_json::Value;

use super::footprint::FootprintRaster;
use super::frame::{placed_primitives, primitive_triangles, sub3};
use super::glb::{Gltf, usize_field};

const BATCH_ID: &str = "_BATCHID";

/// What one tile shows of one feature.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct FeatureSurvey {
    /// The owner's object id, the same in every tile and level of detail showing the feature.
    pub id: String,
    /// Surface drawn with a photo texture, in square metres.
    pub textured_m2: f64,
    /// Surface drawn with a plain colour, in square metres.
    pub untextured_m2: f64,
    /// Raster cells under the feature's triangles, sorted and unique; empty unless asked for.
    pub cells: Vec<usize>,
}

/// Object ids of a batch table, indexed by batch id. `None` when the table has no `id`
/// column: a batch id alone is a tile-local number, so nothing ties the feature to itself in
/// another level of detail.
pub(super) fn feature_ids(batch_table: &Value) -> Option<Vec<String>> {
    batch_table
        .get("id")?
        .as_array()?
        .iter()
        .map(|id| match id {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
        .collect()
}

fn primitive(gltf: &Gltf, mesh: usize, primitive: usize) -> Option<&Value> {
    gltf.array("meshes")
        .get(mesh)?
        .get("primitives")?
        .get(primitive)
}

/// Batch id of every vertex of a primitive.
fn batch_ids(gltf: &Gltf, prim: &Value) -> Option<Vec<usize>> {
    let accessor = usize_field(prim.get("attributes")?, BATCH_ID)?;
    let rows = gltf.read_accessor(accessor)?;
    Some(
        rows.iter()
            .map(|row| row.first().map_or(usize::MAX, |v| *v as usize))
            .collect(),
    )
}

/// Whether a primitive is drawn with a base colour texture. Read after
/// [`modernize`](super::modernize::modernize), so it is the material a renderer sees.
fn is_textured(gltf: &Gltf, prim: &Value) -> bool {
    usize_field(prim, "material")
        .and_then(|index| gltf.array("materials").get(index))
        .and_then(|material| {
            material
                .get("pbrMetallicRoughness")?
                .get("baseColorTexture")
        })
        .is_some()
}

fn triangle_area_m2([a, b, c]: [[f64; 3]; 3]) -> f64 {
    let (u, v) = (sub3(b, a), sub3(c, a));
    let cross = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    0.5 * (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt()
}

/// Surveys the features of a tile whose batch ids name `ids`. With a `raster`, the cells
/// under each feature are recorded for a tile whose origin is the earth-centred `origin`.
pub(super) fn survey_features(
    gltf: &Gltf,
    ids: &[String],
    origin: [f64; 3],
    raster: Option<&FootprintRaster>,
) -> Vec<FeatureSurvey> {
    let mut surveys: Vec<Option<FeatureSurvey>> = vec![None; ids.len()];
    for placed in placed_primitives(gltf) {
        let Some(prim) = primitive(gltf, placed.mesh, placed.primitive) else {
            continue;
        };
        let Some(batches) = batch_ids(gltf, prim) else {
            continue;
        };
        let textured = is_textured(gltf, prim);
        let corners = raster.map(|_| placed.lon_lat(origin));
        for tri in &placed.triangles {
            let [Some(a), Some(b), Some(c)] = tri.map(|v| placed.vertices.get(v).copied()) else {
                continue;
            };
            let batch = batches.get(tri[0]).copied().unwrap_or(usize::MAX);
            let (Some(id), Some(slot)) = (ids.get(batch), surveys.get_mut(batch)) else {
                continue;
            };
            let survey = slot.get_or_insert_with(|| FeatureSurvey {
                id: id.clone(),
                ..FeatureSurvey::default()
            });
            let area = triangle_area_m2([a, b, c]);
            if textured {
                survey.textured_m2 += area;
            } else {
                survey.untextured_m2 += area;
            }
            if let (Some(raster), Some(corners)) = (raster, &corners)
                && let [Some(a), Some(b), Some(c)] = tri.map(|v| corners.get(v).copied())
            {
                raster.triangle_cells([a, b, c], &mut survey.cells);
            }
        }
    }
    let mut out: Vec<FeatureSurvey> = surveys.into_iter().flatten().collect();
    for survey in &mut out {
        survey.cells.sort_unstable();
        survey.cells.dedup();
    }
    out
}

/// Triangles to take out, per `(mesh, primitive)`: one flag per triangle of the primitive.
pub(super) type TriangleSelection = HashMap<(usize, usize), Vec<bool>>;

/// Flags the triangles `selected` picks, given a triangle's batch id and its plan corners
/// `(lon°, lat°)` in a tile whose origin is the earth-centred `origin`.
pub(super) fn select_triangles(
    gltf: &Gltf,
    origin: [f64; 3],
    selected: impl Fn(usize, [(f64, f64); 3]) -> bool,
) -> TriangleSelection {
    let mut out = TriangleSelection::new();
    for placed in placed_primitives(gltf) {
        let Some(batches) =
            primitive(gltf, placed.mesh, placed.primitive).and_then(|prim| batch_ids(gltf, prim))
        else {
            continue;
        };
        let corners = placed.lon_lat(origin);
        let flags = placed
            .triangles
            .iter()
            .map(|tri| {
                let batch = batches.get(tri[0]).copied().unwrap_or(usize::MAX);
                match tri.map(|v| corners.get(v).copied()) {
                    [Some(a), Some(b), Some(c)] => selected(batch, [a, b, c]),
                    _ => false,
                }
            })
            .collect();
        out.entry((placed.mesh, placed.primitive)).or_insert(flags);
    }
    out
}

/// Takes the flagged triangles out of their primitives. Vertex data stays as published; a
/// primitive left without triangles is taken out, and so is a mesh left without primitives.
/// Returns whether anything is left to draw.
pub(super) fn remove_triangles(gltf: &mut Gltf, selection: &TriangleSelection) -> bool {
    let mesh_count = gltf.array("meshes").len();
    let mut emptied = vec![false; mesh_count];
    for (mesh, emptied) in emptied.iter_mut().enumerate() {
        let prim_count = gltf
            .array("meshes")
            .get(mesh)
            .and_then(|m| m.get("primitives")?.as_array())
            .map_or(0, Vec::len);
        let mut kept_primitives = Vec::with_capacity(prim_count);
        for index in 0..prim_count {
            let Some(mut prim) = primitive(gltf, mesh, index).cloned() else {
                continue;
            };
            let flags = selection.get(&(mesh, index)).map_or(&[][..], Vec::as_slice);
            match kept_indices(gltf, &prim, flags) {
                Kept::All => kept_primitives.push(prim),
                Kept::None => {}
                Kept::Some(indices) => {
                    let accessor = gltf.push_index_accessor(&indices);
                    if let Some(fields) = prim.as_object_mut() {
                        fields.insert("indices".into(), Value::from(accessor));
                    }
                    kept_primitives.push(prim);
                }
            }
        }
        *emptied = kept_primitives.is_empty();
        if let Some(primitives) = gltf
            .array_mut("meshes")
            .and_then(|meshes| meshes.get_mut(mesh)?.get_mut("primitives"))
        {
            *primitives = Value::Array(kept_primitives);
        }
    }
    drop_meshes(gltf, &emptied);
    emptied.iter().any(|gone| !gone)
}

enum Kept {
    All,
    None,
    Some(Vec<u32>),
}

fn kept_indices(gltf: &Gltf, prim: &Value, flags: &[bool]) -> Kept {
    if !flags.contains(&true) {
        return Kept::All;
    }
    let vertices = prim
        .get("attributes")
        .and_then(|a| usize_field(a, "POSITION"))
        .and_then(|i| usize_field(gltf.array("accessors").get(i)?, "count"))
        .unwrap_or(0);
    let kept: Vec<u32> = primitive_triangles(gltf, prim, vertices)
        .iter()
        .zip(flags.iter().chain(std::iter::repeat(&false)))
        .filter(|(_, flagged)| !**flagged)
        .flat_map(|(tri, _)| tri)
        .filter_map(|vertex| u32::try_from(*vertex).ok())
        .collect();
    if kept.is_empty() {
        Kept::None
    } else {
        Kept::Some(kept)
    }
}

/// Removes the meshes flagged in `gone`, renumbering the node references to the rest. A mesh
/// without primitives is invalid glTF, so it cannot simply be left empty.
fn drop_meshes(gltf: &mut Gltf, gone: &[bool]) {
    if !gone.contains(&true) {
        return;
    }
    let mut next = 0_u64;
    let renumbered: Vec<Option<u64>> = gone
        .iter()
        .map(|gone| {
            (!gone).then(|| {
                let index = next;
                next = next.wrapping_add(1);
                index
            })
        })
        .collect();
    if let Some(meshes) = gltf.array_mut("meshes") {
        let mut flags = gone.iter();
        meshes.retain(|_| !flags.next().copied().unwrap_or(false));
    }
    if let Some(nodes) = gltf.array_mut("nodes") {
        for node in nodes.iter_mut().filter_map(Value::as_object_mut) {
            let old = node
                .get("mesh")
                .and_then(Value::as_u64)
                .and_then(|m| usize::try_from(m).ok());
            let Some(old) = old else { continue };
            match renumbered.get(old).copied().flatten() {
                Some(new) => node.insert("mesh".into(), Value::from(new)),
                None => node.remove("mesh"),
            };
        }
    }
}
