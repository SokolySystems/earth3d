//! Layers shown from the publisher's own server: the region publishes an index of the tiles
//! over it, whose content URIs point upstream, and nothing of the content is copied.

use std::path::Path;

use earth3d_core::{
    BoundingVolume, CityModelLayer, CityModelRole, CityModelSource, GeoBbox, TileContent,
    TilesetAsset, TilesetJson, TilesetTile,
};

use super::error::{CityModelError, io_error, reset_dir};
use super::plan::{Nested, PlannedTile, plan_tileset};
use super::survey::{ground_height_at, height_range, is_model};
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
    /// finest tile there; `None` when no tile there has a model whose vertices can be read.
    pub ground_height_m: Option<f64>,
    /// Lowest and highest ellipsoidal height of the layer over the region, with the margin
    /// of the level it was measured on; `None` when no model's vertices can be read over the
    /// region.
    pub height_range_m: Option<[f64; 2]>,
}

/// The index tile of a planned tile. Its volume is a region whatever the publisher wrote,
/// which a tile transform does not move; the transform is kept because it still places the
/// tile's content and everything in the publisher's documents below it.
fn to_index_tile(tile: &PlannedTile) -> TilesetTile {
    TilesetTile {
        bounding_volume: BoundingVolume {
            region: tile.region,
        },
        geometric_error: tile.geometric_error,
        refine: tile.refine.clone(),
        transform: tile.transform,
        content: tile.content_url.clone().map(|uri| TileContent { uri }),
        children: tile.children.iter().map(to_index_tile).collect(),
    }
}

fn count_models(tile: &PlannedTile) -> usize {
    usize::from(is_model(tile)) + tile.children.iter().map(count_models).sum::<usize>()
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
/// other than a region, sphere or box, a surveyed tile is malformed, or the index cannot be
/// written.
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
    let height_range_m = height_range(cache, &plan, bbox)?;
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
            gltf_up_axis: plan.up_axis.declared().map(str::to_string),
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
    Ok(Some(IndexedLayer {
        role: layer.role,
        tile_count: count_models(&plan.root),
        size_bytes: bytes.len() as u64,
        ground_height_m: ground_height_at(cache, &plan, (centre.lon, centre.lat))?,
        height_range_m,
    }))
}
