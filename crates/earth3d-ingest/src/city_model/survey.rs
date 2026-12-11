//! Heights of an upstream layer, measured on the vertices of a handful of its tiles. A
//! publisher's bounding volumes say where a tile is but not reliably how high, and nothing
//! in a tileset says where the ground is.

use earth3d_core::GeoBbox;

use super::container::unwrap_tile;
use super::error::CityModelError;
use super::frame::{add3, ecef_to_geodetic, transform, vec3};
use super::legacy_gltf::LegacyGltf;
use super::plan::{PlannedTile, TilesetPlan, UpAxis, is_tileset_reference};
use super::vertices::model_vertices;
use crate::http_cache::HttpCache;

pub(super) fn is_model(tile: &PlannedTile) -> bool {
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

/// Geodetic `(lon°, lat°, height)` of every vertex of `tile`'s batched models, binary glTF
/// 1.0 or 2.0. A model whose positions are stored in a form that is not read contributes
/// none.
pub(super) fn tile_vertices(
    cache: &HttpCache,
    tile: &PlannedTile,
    up_axis: UpAxis,
) -> Result<Vec<(f64, f64, f64)>, CityModelError> {
    let Some(url) = tile.content_url.as_deref() else {
        return Ok(Vec::new());
    };
    let bytes = cache.get_bytes(url)?;
    let payloads = unwrap_tile(&bytes, url)?;
    let mut out = Vec::new();
    for model in &payloads.batched {
        let (positions, declared) = if LegacyGltf::is_legacy(model.glb) {
            let gltf = LegacyGltf::parse(model.glb, url)?;
            (gltf.positions(), gltf.rtc_center())
        } else {
            match model_vertices(model.glb, url) {
                Ok(model) => (model.positions, model.centre),
                // A renderer may draw a model this build cannot measure; the layer is still
                // indexed, with its heights reported as unknown.
                Err(CityModelError::Unsupported { .. }) => continue,
                Err(err) => return Err(err),
            }
        };
        // Vertices are stored relative to a centre so they fit 32-bit floats: the tile's
        // feature table names it, or the model itself does.
        let centre = model
            .feature_table
            .get("RTC_CENTER")
            .and_then(vec3)
            .or(declared)
            .unwrap_or([0.0; 3]);
        out.extend(
            positions.into_iter().map(|p| {
                ecef_to_geodetic(transform(&tile.world, add3(centre, up_axis.to_z_up(p))))
            }),
        );
    }
    Ok(out)
}

/// Ground height from the vertices of `tile`; `None` when none of its models has vertices
/// that can be read.
pub(super) fn ground_height(
    cache: &HttpCache,
    tile: &PlannedTile,
    up_axis: UpAxis,
) -> Result<Option<f64>, CityModelError> {
    Ok(ground_of(&tile_vertices(cache, tile, up_axis)?))
}

/// The height taken as ground among `vertices` `(lon°, lat°, height)`: a low percentile, so
/// roofs and canopy above it and stray points below it do not move it. `None` without
/// vertices.
pub(super) fn ground_of(vertices: &[(f64, f64, f64)]) -> Option<f64> {
    let mut heights: Vec<f64> = vertices.iter().map(|v| v.2).collect();
    heights.sort_by(f64::total_cmp);
    let rank = (heights.len() as f64 * GROUND_PERCENTILE) as usize;
    heights
        .get(rank.min(heights.len().saturating_sub(1)))
        .copied()
}

/// Ellipsoidal height of the ground at `(lon, lat)`, measured on the layer's finest planned
/// tile there; `None` when no tile there has a model with vertices.
pub(super) fn ground_height_at(
    cache: &HttpCache,
    plan: &TilesetPlan,
    (lon, lat): (f64, f64),
) -> Result<Option<f64>, CityModelError> {
    match finest_model_at(&plan.root, lon, lat) {
        Some(tile) => ground_height(cache, tile, plan.up_axis),
        None => Ok(None),
    }
}

/// Most models read to survey the layer's heights, so a build asks the publisher for a
/// handful of tiles whatever the region's size.
const MAX_SURVEY_TILES: usize = 4;

/// Model tiles of the deepest level that covers the region with at most
/// [`MAX_SURVEY_TILES`] models.
pub(super) fn survey_level(root: &PlannedTile) -> Vec<&PlannedTile> {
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
/// from it. Publishers' own volumes can carry heights kilometres off, and a renderer that
/// trusts those refines every tile under the camera to the finest level.
pub(super) fn height_range(
    cache: &HttpCache,
    plan: &TilesetPlan,
    bbox: GeoBbox,
) -> Result<Option<[f64; 2]>, CityModelError> {
    let mut range: Option<[f64; 2]> = None;
    for tile in survey_level(&plan.root) {
        for (lon, lat, h) in tile_vertices(cache, tile, plan.up_axis)? {
            if !bbox.contains_point(lon, lat) {
                continue;
            }
            let (low, high) = (h - tile.geometric_error, h + tile.geometric_error);
            range = Some(range.map_or([low, high], |[a, b]| [a.min(low), b.max(high)]));
        }
    }
    Ok(range)
}
