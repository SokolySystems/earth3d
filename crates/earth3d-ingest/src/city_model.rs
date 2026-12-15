//! Mirrors a layer of a published 3D city model for a region: the layer's 3D Tiles 1.0 tree is
//! walked through nested tileset documents, the tiles intersecting the region are downloaded
//! once through [`HttpCache`], and each is rewritten as a glTF tile of a 3D Tiles 1.1 tileset
//! that keeps the published level-of-detail tree, bounding regions and geometric errors.

mod check;
mod container;
mod convert;
mod documents;
mod error;
mod estimate;
mod features;
mod footprint;
mod frame;
mod glb;
mod i3s;
mod instances;
mod landmark;
mod legacy_gltf;
mod merge;
mod modernize;
mod plan;
mod rehost;
mod survey;
#[cfg(test)]
mod tests;
mod untextured;
mod upstream;
mod vertices;
mod volume;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use earth3d_core::{
    BoundingVolume, BuildingRecord, CityModelFormat, CityModelLayer, CityModelRole,
    CityModelSource, GeoBbox, TileContent, TilesetAsset, TilesetJson, TilesetTile,
};
use rayon::prelude::*;

pub use self::check::{CHECK_ORIGIN, CheckLine, CheckStatus, LayerCheck, check_city_model_layer};
use self::convert::{ConvertContext, ConvertedTile, convert_tile};
use self::documents::{MAX_DOCUMENT_TILES, split_documents};
pub use self::error::CityModelError;
use self::error::{io_error, reset_dir};
pub use self::estimate::{SceneEstimate, estimate_scene_layer};
pub use self::footprint::{
    FootprintRaster, drop_replaced_bridges, drop_replaced_buildings, drop_replaced_trees,
};
use self::frame::translation_matrix;
use self::i3s::{I3sNodes, convert_node, plan_i3s, scene_ground};
pub use self::landmark::{LandmarkPlacement, LandmarkPrototype, instance_landmark};
use self::plan::{PlannedTile, TilesetPlan, plan_mirror};
pub use self::rehost::{RehostObject, RehostPlan, plan_rehost, point_index_at_copy, rehost_index};
pub use self::untextured::UntexturedFeatures;
use self::untextured::{FeatureChoice, choose_for_layer};
pub use self::upstream::{IndexedLayer, index_upstream_layer};
use crate::http_cache::HttpCache;

/// Simultaneous downloads from a publisher. City-model services are municipal file servers,
/// not content networks, so the mirror stays a light client.
const DOWNLOAD_THREADS: usize = 4;

/// What mirroring one layer produced.
#[derive(Clone, Debug)]
pub struct MirroredLayer {
    /// What the layer shows.
    pub role: CityModelRole,
    /// Content tiles written.
    pub tile_count: usize,
    /// Bytes written: tiles, shared textures and `tileset.json`.
    pub size_bytes: u64,
    /// Features (buildings, bridges, trees) in the finest tiles.
    pub feature_count: usize,
    /// Inner payloads without a glTF form that were left out.
    pub skipped_payloads: usize,
    /// Ground under the finest tiles' triangles (batched layers).
    pub footprint: FootprintRaster,
    /// Extent of each finest tile's content.
    pub tile_extents: Vec<GeoBbox>,
    /// Features without photo texture, and how many generated buildings stand in for.
    pub untextured: UntexturedFeatures,
    /// Height of the ground of a whole-scene layer, where the mirror measured it.
    pub ground_height_m: Option<f64>,
}

/// Per-tile result kept after its bytes are on disk.
struct WrittenTile {
    rel: String,
    origin: [f64; 3],
    bytes: u64,
    features: usize,
    skipped: usize,
    finest: bool,
    /// Extent of the content: the instances' own, or the published region.
    extent: GeoBbox,
}

/// Output path of a tile inside the layer directory: the published path under the tileset's
/// own directory with a `.glb` extension, or a hash of the URL when the publisher's path is
/// elsewhere or is not a plain relative path.
fn tile_rel_path(tileset_url: &str, content_url: &str) -> String {
    let base = tileset_url.rsplit_once('/').map_or("", |(dir, _)| dir);
    let relative = content_url
        .strip_prefix(base)
        .map(|r| r.trim_start_matches('/'))
        .and_then(|r| r.split(['?', '#']).next())
        .filter(|r| {
            !r.is_empty()
                && r.split('/').all(|seg| {
                    !seg.is_empty()
                        && seg != ".."
                        && seg
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                })
        });
    match relative {
        Some(r) => {
            let stem = r.rsplit_once('.').map_or(r, |(stem, _)| stem);
            format!("tiles/{stem}.glb")
        }
        None => {
            use sha2::{Digest, Sha256};
            let hex: String = Sha256::digest(content_url.as_bytes())
                .iter()
                .take(12)
                .map(|b| format!("{b:02x}"))
                .collect();
            format!("tiles/{hex}.glb")
        }
    }
}

/// Mirrors `layer` of `source` over `bbox` into `layer_dir` (replacing what is there):
/// `tileset.json`, `tiles/**/*.glb` and, for instanced layers, `textures/*`.
///
/// `generated` are the buildings the region would draw itself. Where they cover a mirrored
/// feature that has no photo texture, that ground is left out of every tile and of the
/// returned footprint, so the generated building is the one drawn there; pass none to mirror
/// every feature whole.
///
/// Returns `None` when the published tileset has no tile over `bbox`.
///
/// # Errors
///
/// [`CityModelError`] when the tileset or a tile cannot be fetched, read, translated or
/// written. A construct the mirror does not translate is an error, never a silent omission,
/// except inner vector and point-cloud payloads, which are counted in the result.
pub fn mirror_city_model_layer(
    cache: &HttpCache,
    source: &CityModelSource,
    layer: &CityModelLayer,
    bbox: GeoBbox,
    layer_dir: &Path,
    generated: &[BuildingRecord],
) -> Result<Option<MirroredLayer>, CityModelError> {
    if !source.height_reference.fits_scene(layer.role) {
        return Err(CityModelError::unsupported(
            layer.tileset_url,
            format!(
                "{:?} heights for a {} layer beside sea-level terrain",
                source.height_reference,
                layer.role.as_tag()
            ),
        ));
    }
    let Some((plan, i3s)) = planned(cache, layer, bbox)? else {
        return Ok(None);
    };
    reset_dir(layer_dir)?;

    let contents = plan.root.contents();
    let ground = measured_ground(bbox, &contents);
    let pool = download_pool()?;
    let survey_ctx = ConvertContext {
        cache,
        layer_dir,
        copyright: source.attribution,
        choice: &FeatureChoice::default(),
        i3s: i3s.as_ref(),
    };
    // A scene layer's nodes are one surface with no features to choose among.
    let choice = match i3s {
        Some(_) => FeatureChoice::default(),
        None => pool.install(|| choose_for_layer(&survey_ctx, &contents, generated, ground))?,
    };
    let ctx = ConvertContext {
        choice: &choice,
        ..survey_ctx
    };
    let (by_url, footprint) =
        pool.install(|| convert_tiles(&ctx, layer.tileset_url, &contents, ground))?;

    let tileset_bytes = write_tileset(source, &plan, &by_url, layer_dir)?;
    let finest = || by_url.values().filter(|t| t.finest);
    let texture_bytes = shared_texture_bytes(layer_dir);
    Ok(Some(MirroredLayer {
        role: layer.role,
        tile_count: by_url.len(),
        size_bytes: by_url.values().map(|t| t.bytes).sum::<u64>() + texture_bytes + tileset_bytes,
        feature_count: finest().map(|t| t.features).sum(),
        skipped_payloads: by_url.values().map(|t| t.skipped).sum(),
        footprint,
        tile_extents: finest().map(|t| t.extent).collect(),
        untextured: choice.untextured,
        ground_height_m: match &i3s {
            Some(nodes) => scene_ground(cache, &plan, nodes)?,
            None => None,
        },
    }))
}

/// The kept tree of `layer` over `bbox`, and the models of its nodes when the publisher
/// streams I3S.
fn planned(
    cache: &HttpCache,
    layer: &CityModelLayer,
    bbox: GeoBbox,
) -> Result<Option<(TilesetPlan, Option<I3sNodes>)>, CityModelError> {
    Ok(match layer.format {
        CityModelFormat::Tiles3d => {
            plan_mirror(cache, layer.tileset_url, bbox)?.map(|plan| (plan, None))
        }
        CityModelFormat::I3s => {
            plan_i3s(cache, layer.tileset_url, bbox)?.map(|p| (p.plan, Some(p.nodes)))
        }
    })
}

/// Converts and writes every tile in `contents`, returning what was written by content URL
/// and the ground under the finest tiles' triangles, measured over `ground`.
fn convert_tiles<'a>(
    ctx: &ConvertContext<'_>,
    tileset_url: &str,
    contents: &[(&'a str, bool, GeoBbox)],
    ground: GeoBbox,
) -> Result<(HashMap<&'a str, WrittenTile>, FootprintRaster), CityModelError> {
    let footprint = Mutex::new(FootprintRaster::new(ground));
    let written: Vec<(&str, Option<WrittenTile>)> = contents
        .par_iter()
        .map(|&(url, finest, extent)| {
            let rel = tile_rel_path(tileset_url, url);
            let converted = match ctx.i3s.and_then(|nodes| nodes.get(url)) {
                Some(node) => Some(convert_node(ctx.cache, node, ctx.copyright, finest)?),
                None => convert_tile(ctx, url, &rel, finest)?,
            };
            let Some(tile) = converted else {
                return Ok((url, None));
            };
            if let Ok(mut raster) = footprint.lock() {
                for triangle in &tile.triangles {
                    raster.mark_triangle(*triangle);
                }
            }
            let extent = tile.instance_extent.map_or(extent, |[w, s, e, n]| GeoBbox {
                min_lon: w,
                min_lat: s,
                max_lon: e,
                max_lat: n,
            });
            let written = write_tile(ctx.layer_dir, rel, (finest, extent), tile)?;
            Ok((url, Some(written)))
        })
        .collect::<Result<_, CityModelError>>()?;
    let by_url = written
        .into_iter()
        .filter_map(|(url, tile)| Some((url, tile?)))
        .collect();
    let footprint = footprint
        .into_inner()
        .unwrap_or_else(|_| FootprintRaster::new(ground));
    Ok((by_url, footprint))
}

/// How far past the region the layer's ground is measured, in degrees (some 400 m).
const GROUND_MARGIN_DEG: f64 = 0.005;

/// The ground the layer's footprint is measured over: the region and the finest tiles
/// reaching past its edge. A generated building on the edge is drawn whole, so the mirrored
/// geometry beside the region has to count when it is compared with the model. The margin
/// bounds the raster against a publisher whose leaf tiles are very large.
fn measured_ground(bbox: GeoBbox, contents: &[(&str, bool, GeoBbox)]) -> GeoBbox {
    let mut ground = bbox;
    for (_, _, extent) in contents.iter().filter(|(_, finest, _)| *finest) {
        ground.min_lon = ground.min_lon.min(extent.min_lon);
        ground.min_lat = ground.min_lat.min(extent.min_lat);
        ground.max_lon = ground.max_lon.max(extent.max_lon);
        ground.max_lat = ground.max_lat.max(extent.max_lat);
    }
    GeoBbox {
        min_lon: ground.min_lon.max(bbox.min_lon - GROUND_MARGIN_DEG),
        min_lat: ground.min_lat.max(bbox.min_lat - GROUND_MARGIN_DEG),
        max_lon: ground.max_lon.min(bbox.max_lon + GROUND_MARGIN_DEG),
        max_lat: ground.max_lat.min(bbox.max_lat + GROUND_MARGIN_DEG),
    }
}

/// Bytes of the textures tiles share. Measured on disk because several tiles write the same
/// texture, and which of them wrote it is not a fact about the layer.
fn shared_texture_bytes(layer_dir: &Path) -> u64 {
    std::fs::read_dir(layer_dir.join("textures"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.metadata().ok())
        .map(|meta| meta.len())
        .sum()
}

fn download_pool() -> Result<rayon::ThreadPool, CityModelError> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(DOWNLOAD_THREADS)
        .build()
        .map_err(|err| CityModelError::Pool {
            threads: DOWNLOAD_THREADS,
            reason: err.to_string(),
        })
}

fn write_tile(
    layer_dir: &Path,
    rel: String,
    (finest, extent): (bool, GeoBbox),
    tile: ConvertedTile,
) -> Result<WrittenTile, CityModelError> {
    let path = layer_dir.join(&rel);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io_error(dir))?;
    }
    std::fs::write(&path, &tile.glb).map_err(io_error(&path))?;
    Ok(WrittenTile {
        rel,
        origin: tile.origin,
        bytes: tile.glb.len() as u64,
        features: tile.features,
        skipped: tile.skipped,
        finest,
        extent,
    })
}

/// Rebuilds the planned tree as 3D Tiles 1.1 tiles.
///
/// A glTF tile is positioned by its tile transform, and transforms accumulate down the tree,
/// so each tile carries the translation from the nearest positioned ancestor's origin to its
/// own. All of them are pure translations, which keeps the chain exact in double precision.
fn to_tile(
    tile: &PlannedTile,
    by_url: &HashMap<&str, WrittenTile>,
    parent_origin: [f64; 3],
) -> TilesetTile {
    let written = tile.content_url.as_deref().and_then(|url| by_url.get(url));
    let (transform, origin, content) = match written {
        Some(w) => {
            let step = [
                w.origin[0] - parent_origin[0],
                w.origin[1] - parent_origin[1],
                w.origin[2] - parent_origin[2],
            ];
            (
                Some(translation_matrix(step)),
                w.origin,
                Some(TileContent { uri: w.rel.clone() }),
            )
        }
        None => (None, parent_origin, None),
    };
    TilesetTile {
        bounding_volume: BoundingVolume {
            region: tile.region,
        },
        geometric_error: tile.geometric_error,
        refine: tile.refine.clone(),
        transform,
        content,
        children: tile
            .children
            .iter()
            .map(|child| to_tile(child, by_url, origin))
            .collect(),
    }
}

fn write_tileset(
    source: &CityModelSource,
    plan: &TilesetPlan,
    by_url: &HashMap<&str, WrittenTile>,
    layer_dir: &Path,
) -> Result<u64, CityModelError> {
    let mut root = to_tile(&plan.root, by_url, [0.0; 3]);
    // The root's refinement must be stated; published roots that leave it out mean the
    // specification's default.
    root.refine.get_or_insert_with(|| "REPLACE".to_string());
    let parts = split_documents(&mut root, MAX_DOCUMENT_TILES);
    let mut bytes = write_document(
        source,
        layer_dir,
        "tileset.json",
        plan.geometric_error,
        root,
    )?;
    for part in parts {
        let part_bytes = write_document(
            source,
            layer_dir,
            &part.name,
            part.geometric_error,
            part.root,
        )?;
        bytes = bytes.saturating_add(part_bytes);
    }
    Ok(bytes)
}

fn write_document(
    source: &CityModelSource,
    layer_dir: &Path,
    name: &str,
    geometric_error: f64,
    root: TilesetTile,
) -> Result<u64, CityModelError> {
    let tileset = TilesetJson {
        asset: TilesetAsset {
            version: "1.1".to_string(),
            tileset_version: Some(source.id.to_string()),
            gltf_up_axis: None,
        },
        geometric_error,
        root,
    };
    let bytes = serde_json::to_vec(&tileset).map_err(|err| CityModelError::Tileset {
        url: source.id.to_string(),
        reason: err.to_string(),
    })?;
    let path = layer_dir.join(name);
    std::fs::write(&path, &bytes).map_err(io_error(&path))?;
    Ok(bytes.len() as u64)
}
