//! Layers shown from the publisher's own server: the region publishes an index of the tiles
//! over it, whose content URIs point upstream, and nothing of the content is copied.

use std::path::Path;

use earth3d_core::{
    BoundingVolume, CityModelLayer, CityModelRole, CityModelSource, GeoBbox, TileContent,
    TilesetAsset, TilesetJson, TilesetTile,
};

use super::container::unwrap_tile;
use super::error::{CityModelError, io_error, reset_dir};
use super::frame::{add3, ecef_to_geodetic, y_up_to_z_up};
use super::legacy_gltf::LegacyGltf;
use super::plan::{Nested, PlannedTile, is_tileset_reference, plan_tileset};
use crate::http_cache::HttpCache;

/// What indexing one upstream layer produced.
#[derive(Clone, Debug)]
pub struct IndexedLayer {
    /// What the layer shows.
    pub role: CityModelRole,
    /// Content tiles over the region.
    pub tile_count: usize,
    /// Bytes of the index written.
    pub size_bytes: u64,
    /// Ellipsoidal height of the ground at the region's centre, measured on the layer's
    /// finest tile there; `None` when that tile could not be read.
    pub ground_height_m: Option<f64>,
    /// Lowest and highest ellipsoidal height of the layer over the region, with the margin
    /// of the level it was measured on; `None` when no model could be read.
    pub height_range_m: Option<[f64; 2]>,
}

fn to_index_tile(tile: &PlannedTile) -> TilesetTile {
    TilesetTile {
        bounding_volume: BoundingVolume {
            region: tile.region,
        },
        geometric_error: tile.geometric_error,
        refine: tile.refine.clone(),
        transform: None,
        content: tile.content_url.clone().map(|uri| TileContent { uri }),
        children: tile.children.iter().map(to_index_tile).collect(),
    }
}

fn is_model(tile: &PlannedTile) -> bool {
    tile.content_url
        .as_deref()
        .is_some_and(|url| !is_tileset_reference(url))
}

/// The finest tile with a model whose region contains `(lon, lat)`.
fn finest_model_at(root: &PlannedTile, lon: f64, lat: f64) -> Option<&PlannedTile> {
    let mut found = None;
    let mut tile = root;
    loop {
        if is_model(tile) {
            found = Some(tile);
        }
        let Some(child) = tile
            .children
            .iter()
            .find(|c| c.extent().contains_point(lon, lat))
        else {
            return found;
        };
        tile = child;
    }
}

/// Share of a tile's vertices taken to lie at or below the ground: low enough to ignore
/// roofs and trees, high enough to ignore the odd vertex below a quay or in a light well.
const GROUND_PERCENTILE: f64 = 0.10;

/// Geodetic `(lon°, lat°, height)` of every vertex of the tile at `url` (binary glTF 1.0 in
/// a `b3dm`).
fn tile_vertices(cache: &HttpCache, url: &str) -> Result<Vec<(f64, f64, f64)>, CityModelError> {
    let bytes = cache.get_bytes(url)?;
    let payloads = unwrap_tile(&bytes, url)?;
    let mut out = Vec::new();
    for model in payloads
        .batched
        .iter()
        .filter(|m| LegacyGltf::is_legacy(m.glb))
    {
        let gltf = LegacyGltf::parse(model.glb, url)?;
        let Some(center) = gltf.rtc_center() else {
            continue;
        };
        out.extend(
            gltf.positions()
                .into_iter()
                .map(|p| ecef_to_geodetic(add3(center, y_up_to_z_up(p)))),
        );
    }
    Ok(out)
}

/// Ground height from the vertices of the tile at `url`.
fn ground_height(cache: &HttpCache, url: &str) -> Result<Option<f64>, CityModelError> {
    let mut heights: Vec<f64> = tile_vertices(cache, url)?.iter().map(|v| v.2).collect();
    if heights.is_empty() {
        return Ok(None);
    }
    heights.sort_by(f64::total_cmp);
    let rank = (heights.len() as f64 * GROUND_PERCENTILE) as usize;
    Ok(heights.get(rank.min(heights.len() - 1)).copied())
}

/// Most models read to survey the layer's heights, so a build asks the publisher for a
/// handful of tiles whatever the region's size.
const MAX_SURVEY_TILES: usize = 4;

/// Model tiles of the deepest level that covers the region with at most
/// [`MAX_SURVEY_TILES`] models.
fn survey_level(root: &PlannedTile) -> Vec<&PlannedTile> {
    let mut best = Vec::new();
    let mut level = vec![root];
    while !level.is_empty() {
        let models: Vec<&PlannedTile> = level.iter().copied().filter(|t| is_model(t)).collect();
        if models.len() > MAX_SURVEY_TILES {
            break;
        }
        if !models.is_empty() {
            best = models;
        }
        level = level.iter().flat_map(|t| &t.children).collect();
    }
    best
}

/// Lowest and highest ellipsoidal height of the layer over `bbox`, measured on a coarse level
/// and widened by that level's geometric error, which bounds how far finer levels depart
/// from it. Publishers' own region volumes can carry heights kilometres off, and a renderer
/// that trusts those refines every tile under the camera to the finest level.
fn height_range(
    cache: &HttpCache,
    root: &PlannedTile,
    bbox: GeoBbox,
) -> Result<Option<[f64; 2]>, CityModelError> {
    let mut range: Option<[f64; 2]> = None;
    for tile in survey_level(root) {
        let Some(url) = tile.content_url.as_deref() else {
            continue;
        };
        for (lon, lat, h) in tile_vertices(cache, url)? {
            if !bbox.contains_point(lon, lat) {
                continue;
            }
            let (low, high) = (h - tile.geometric_error, h + tile.geometric_error);
            range = Some(range.map_or([low, high], |[a, b]| [a.min(low), b.max(high)]));
        }
    }
    Ok(range)
}

fn clamp_heights(tile: &mut TilesetTile, [low, high]: [f64; 2]) {
    let region = &mut tile.bounding_volume.region;
    region[4] = region[4].clamp(low, high);
    region[5] = region[5].clamp(low, high);
    for child in &mut tile.children {
        clamp_heights(child, [low, high]);
    }
}

/// Writes `layer_dir/tileset.json`, the part of the publisher's tile tree over `bbox` with
/// content URIs pointing at the publisher (replacing what is in `layer_dir`).
///
/// Returns `None` when the published tileset has no tile over `bbox`.
///
/// # Errors
///
/// [`CityModelError`] when the tileset cannot be fetched or read, uses a bounding volume
/// other than a region, or the index cannot be written.
pub fn index_upstream_layer(
    cache: &HttpCache,
    source: &CityModelSource,
    layer: &CityModelLayer,
    bbox: GeoBbox,
    layer_dir: &Path,
) -> Result<Option<IndexedLayer>, CityModelError> {
    // The publisher's nested documents stay references: a renderer fetches the ones it comes
    // near, and the build asks the publisher for the top document alone.
    let Some(plan) = plan_tileset(cache, layer.tileset_url, bbox, Nested::ReferenceBelowModels)?
    else {
        return Ok(None);
    };
    reset_dir(layer_dir)?;
    let height_range_m = height_range(cache, &plan.root, bbox)?;
    let mut root = to_index_tile(&plan.root);
    root.refine.get_or_insert_with(|| "REPLACE".to_string());
    if let Some(range) = height_range_m {
        clamp_heights(&mut root, range);
    }
    let tileset = TilesetJson {
        asset: TilesetAsset {
            // The indexed content is the publisher's 1.0 payloads, unchanged.
            version: "1.0".to_string(),
            tileset_version: Some(source.id.to_string()),
        },
        geometric_error: plan.geometric_error.max(plan.root.geometric_error),
        root,
    };
    let bytes = serde_json::to_vec(&tileset).map_err(|err| CityModelError::Tileset {
        url: layer.tileset_url.to_string(),
        reason: err.to_string(),
    })?;
    let path = layer_dir.join("tileset.json");
    std::fs::write(&path, &bytes).map_err(io_error(&path))?;

    let centre = bbox.center();
    let ground_height_m = match finest_model_at(&plan.root, centre.lon, centre.lat)
        .and_then(|tile| tile.content_url.as_deref())
    {
        Some(url) => ground_height(cache, url)?,
        None => None,
    };
    Ok(Some(IndexedLayer {
        role: layer.role,
        tile_count: plan
            .root
            .contents()
            .iter()
            .filter(|(url, ..)| !is_tileset_reference(url))
            .count(),
        size_bytes: bytes.len() as u64,
        ground_height_m,
        height_range_m,
    }))
}
