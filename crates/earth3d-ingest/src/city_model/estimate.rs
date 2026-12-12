//! Sizing a scene layer over a box before anyone registers it: how many tiles a mirror would
//! write and about how many bytes, from the layer's own node index and a sample of its nodes.

use earth3d_core::GeoBbox;

use super::error::CityModelError;
use super::i3s::{convert_node, plan_i3s, scene_extent};
use crate::http_cache::HttpCache;

/// What a mirror of a scene layer over a box would come to.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneEstimate {
    /// The extent the layer states for itself, in degrees.
    pub extent: Option<GeoBbox>,
    /// Tiles the mirror would write: the layer's nodes with a model over the box.
    pub tiles: usize,
    /// Nodes converted to measure their size.
    pub sampled: usize,
    /// Bytes of the converted sample.
    pub sampled_bytes: u64,
}

impl SceneEstimate {
    /// Bytes the whole mirror would come to, taking the sample's mean for every tile.
    #[must_use]
    pub fn estimated_bytes(&self) -> u64 {
        match u64::try_from(self.sampled) {
            Ok(sampled) if sampled > 0 => {
                let tiles = u64::try_from(self.tiles).unwrap_or(u64::MAX);
                self.sampled_bytes.saturating_mul(tiles) / sampled
            }
            _ => 0,
        }
    }
}

/// Counts the nodes of the scene layer at `layer_url` over `bbox` and converts up to
/// `samples` of them, spread evenly through the layer, to measure what a tile weighs.
///
/// # Errors
///
/// [`CityModelError::Unsupported`] naming what the mirror does not read in the layer, and
/// [`CityModelError`] when the layer, a node page or a sampled node cannot be fetched or read.
pub fn estimate_scene_layer(
    cache: &HttpCache,
    layer_url: &str,
    bbox: GeoBbox,
    samples: usize,
) -> Result<SceneEstimate, CityModelError> {
    let extent = scene_extent(cache, layer_url)?;
    let Some(planned) = plan_i3s(cache, layer_url, bbox)? else {
        return Ok(SceneEstimate {
            extent,
            tiles: 0,
            sampled: 0,
            sampled_bytes: 0,
        });
    };
    // Sorted so the same layer and box always measure the same nodes.
    let mut urls: Vec<&String> = planned.nodes.keys().collect();
    urls.sort();
    let step = urls.len().div_ceil(samples.max(1)).max(1);
    let (mut sampled, mut sampled_bytes) = (0_usize, 0_u64);
    for url in urls.iter().step_by(step) {
        let Some(node) = planned.nodes.get(*url) else {
            continue;
        };
        let tile = convert_node(cache, node, "", false)?;
        sampled = sampled.wrapping_add(1);
        sampled_bytes = sampled_bytes.saturating_add(tile.glb.len() as u64);
    }
    Ok(SceneEstimate {
        extent,
        tiles: urls.len(),
        sampled,
        sampled_bytes,
    })
}
