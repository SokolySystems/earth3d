//! Converts one published tile payload into a 3D Tiles 1.1 glTF tile.

use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::container::{BatchedModel, InstancedGltf, InstancedModel, unwrap_tile};
use super::error::CityModelError;
use super::features::{FeatureSurvey, feature_ids, remove_triangles, survey_features};
use super::footprint::FootprintRaster;
use super::frame::triangles_lon_lat;
use super::frame::vec3;
use super::glb::Gltf;
use super::i3s::I3sNodes;
use super::instances::{
    attach_instances, instance_transforms, instances_extent, instances_origin, read_instances,
};
use super::merge::append_gltf;
use super::modernize::{batch_ids_to_features, modernize, take_gltf_rtc_center};
use super::plan::resolve_url;
use super::untextured::FeatureChoice;
use crate::http_cache::HttpCache;

/// What converting needs to know about the layer.
pub(super) struct ConvertContext<'a> {
    pub cache: &'a HttpCache,
    /// Layer output directory; shared textures go to `textures/` inside it.
    pub layer_dir: &'a Path,
    /// Credit recorded in every tile.
    pub copyright: &'a str,
    /// The features left out of every tile, whole or in part.
    pub choice: &'a FeatureChoice,
    /// The models of a scene layer's nodes, when the layer is published as I3S.
    pub i3s: Option<&'a I3sNodes>,
}

/// A tile ready to write.
pub(super) struct ConvertedTile {
    pub glb: Vec<u8>,
    /// Earth-centred point the glTF's coordinates are relative to.
    pub origin: [f64; 3],
    /// Features (buildings, bridges, trees) in the tile.
    pub features: usize,
    /// Plan-view triangles `(lon°, lat°)`; filled only when asked for.
    pub triangles: Vec<[(f64, f64); 3]>,
    /// Extent of instanced content `[west, south, east, north]` in degrees.
    pub instance_extent: Option<[f64; 4]>,
    /// Inner payloads that have no glTF form (vector or point-cloud tiles).
    pub skipped: usize,
}

/// Converts the payload at `url`. `tile_rel` is the tile's output path inside the layer
/// directory; `want_triangles` asks for the plan-view triangles of batched content.
///
/// Returns `None` when the payload holds nothing with a glTF form, or nothing but features
/// that are left out.
pub(super) fn convert_tile(
    ctx: &ConvertContext<'_>,
    url: &str,
    tile_rel: &str,
    want_triangles: bool,
) -> Result<Option<ConvertedTile>, CityModelError> {
    let bytes = ctx.cache.get_bytes(url)?;
    let payloads = unwrap_tile(&bytes, url)?;
    let skipped = payloads.skipped;
    let mut tile = match (payloads.batched.as_slice(), payloads.instanced.as_slice()) {
        ([], []) => return Ok(None),
        ([model], []) => match convert_batched(ctx, model, url, want_triangles)? {
            Some(tile) => tile,
            None => return Ok(None),
        },
        ([], models) => convert_instanced(ctx, models, url, tile_rel)?,
        ([_, _, ..], _) => {
            return Err(CityModelError::unsupported(
                url,
                "a composite of several batched models",
            ));
        }
        _ => {
            return Err(CityModelError::unsupported(
                url,
                "a composite mixing batched and instanced models",
            ));
        }
    };
    tile.skipped = skipped;
    Ok(Some(tile))
}

/// Opens a batched model as plain glTF 2.0, with the earth-centred point its coordinates are
/// relative to. Batch ids are still the published vertex attribute.
fn open_batched(
    model: &BatchedModel<'_>,
    url: &str,
    copyright: &str,
) -> Result<(Gltf, [f64; 3]), CityModelError> {
    let mut gltf = Gltf::parse(model.glb, url)?;
    // The extension is always taken out; the feature table's centre wins when both exist.
    let gltf_center = take_gltf_rtc_center(&mut gltf);
    let origin = model
        .feature_table
        .get("RTC_CENTER")
        .and_then(vec3)
        .or(gltf_center)
        .unwrap_or([0.0; 3]);
    modernize(&mut gltf, copyright);
    Ok((gltf, origin))
}

/// Surveys the features of the batched payload at `url`; with a `raster`, the ground under
/// each is recorded too. Empty for a payload that is not one batched model, or whose batch
/// table does not name its features: those are mirrored whole.
pub(super) fn survey_tile(
    ctx: &ConvertContext<'_>,
    url: &str,
    raster: Option<&FootprintRaster>,
) -> Result<Vec<FeatureSurvey>, CityModelError> {
    let bytes = ctx.cache.get_bytes(url)?;
    let payloads = unwrap_tile(&bytes, url)?;
    let ([model], []) = (payloads.batched.as_slice(), payloads.instanced.as_slice()) else {
        return Ok(Vec::new());
    };
    let Some(ids) = feature_ids(&model.batch_table) else {
        return Ok(Vec::new());
    };
    let (gltf, origin) = open_batched(model, url, ctx.copyright)?;
    Ok(survey_features(&gltf, &ids, origin, raster))
}

/// Takes what [`ConvertContext::choice`] leaves out of `gltf`. Returns how many of the tile's
/// features are left out whole, or `None` when nothing is left to draw.
fn remove_chosen(
    ctx: &ConvertContext<'_>,
    gltf: &mut Gltf,
    batch_table: &Value,
    origin: [f64; 3],
) -> Option<usize> {
    let Some(ids) = feature_ids(batch_table) else {
        return Some(0);
    };
    let selection = ctx.choice.selection(gltf, &ids, origin);
    if selection.is_empty() {
        return Some(0);
    }
    remove_triangles(gltf, &selection).then(|| ctx.choice.removed_among(&ids))
}

fn convert_batched(
    ctx: &ConvertContext<'_>,
    model: &BatchedModel<'_>,
    url: &str,
    want_triangles: bool,
) -> Result<Option<ConvertedTile>, CityModelError> {
    let (mut gltf, origin) = open_batched(model, url, ctx.copyright)?;
    let Some(removed) = remove_chosen(ctx, &mut gltf, &model.batch_table, origin) else {
        return Ok(None);
    };
    // Measured after the removal, so the layer's footprint is the ground of what is drawn.
    let triangles = if want_triangles {
        triangles_lon_lat(&gltf, origin)
    } else {
        Vec::new()
    };
    batch_ids_to_features(&mut gltf, &model.feature_table, &model.batch_table);
    let features = model
        .feature_table
        .get("BATCH_LENGTH")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Ok(Some(ConvertedTile {
        glb: gltf.to_glb()?,
        origin,
        features: usize::try_from(features)
            .unwrap_or(0)
            .saturating_sub(removed),
        triangles,
        instance_extent: None,
        skipped: 0,
    }))
}

fn extension_for(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/ktx2" => "ktx2",
        _ => "png",
    }
}

/// Writes `bytes` once under `textures/`, named by content hash so identical prototypes of
/// any tile share one file. Returns the file name.
fn store_shared_texture(
    layer_dir: &Path,
    bytes: &[u8],
    mime: &str,
) -> Result<String, CityModelError> {
    let digest = Sha256::digest(bytes);
    let hex: String = digest.iter().take(12).map(|b| format!("{b:02x}")).collect();
    let name = format!("{hex}.{}", extension_for(mime));
    let dir = layer_dir.join("textures");
    let path = dir.join(&name);
    if path.exists() {
        return Ok(name);
    }
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| CityModelError::Io { path, source }
    };
    std::fs::create_dir_all(&dir).map_err(io(&dir))?;
    // Written under a per-thread name and renamed, so two tiles storing the same texture at
    // once never expose a half-written file.
    let part = dir.join(format!("{name}.{:?}.part", std::thread::current().id()));
    std::fs::write(&part, bytes).map_err(io(&part))?;
    std::fs::rename(&part, &path).map_err(io(&path))?;
    Ok(name)
}

fn convert_instanced(
    ctx: &ConvertContext<'_>,
    models: &[InstancedModel<'_>],
    url: &str,
    tile_rel: &str,
) -> Result<ConvertedTile, CityModelError> {
    let sets = models
        .iter()
        .map(|m| read_instances(m, url))
        .collect::<Result<Vec<_>, _>>()?;
    let center = instances_origin(&sets)
        .ok_or_else(|| CityModelError::content(url, "instanced tile without instances"))?;
    let up_dirs = "../".repeat(tile_rel.matches('/').count());
    let mut tile = Gltf::empty();
    for (model, set) in models.iter().zip(&sets) {
        let mut prototype = match &model.model {
            InstancedGltf::Embedded(glb) => Gltf::parse(glb, url)?,
            InstancedGltf::Uri(uri) => {
                let proto_url = resolve_url(url, uri);
                Gltf::parse(&ctx.cache.get_bytes(&proto_url)?, &proto_url)?
            }
        };
        modernize(&mut prototype, ctx.copyright);
        let first_node = append_gltf(&mut tile, &prototype, |bytes, mime| {
            let name = store_shared_texture(ctx.layer_dir, bytes, mime)?;
            Ok::<_, CityModelError>(format!("{up_dirs}textures/{name}"))
        })?;
        attach_instances(
            &mut tile,
            first_node,
            &instance_transforms(set, center),
            url,
        )?;
    }
    modernize(&mut tile, ctx.copyright);
    Ok(ConvertedTile {
        glb: tile.to_glb()?,
        origin: center,
        features: sets.iter().map(|s| s.positions.len()).sum(),
        triangles: Vec::new(),
        instance_extent: instances_extent(&sets),
        skipped: 0,
    })
}
