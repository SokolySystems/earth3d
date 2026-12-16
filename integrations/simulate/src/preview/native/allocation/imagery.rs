//! Source textures survive terrain drape replacement. Charge each live binding
//! once, even when several terrain tiles or both eyes sample it.
use maplibre::{
    raster::{RasterLayersDataComponent, RasterSourceId, resource::RasterResources},
    render::{eventually::Eventually, resource::mip_level_count},
    tcs::world::World,
};
use sim_scenery::{CatalogScenery, TileId};
use std::sync::Arc;

pub(in crate::preview::native) const ORTHO: &str = "ortho";

pub(super) struct Imagery {
    catalog: Arc<CatalogScenery>,
    source: RasterSourceId,
}

impl Imagery {
    pub(super) fn new(catalog: Arc<CatalogScenery>) -> Self {
        Self {
            catalog,
            source: RasterSourceId::from(ORTHO),
        }
    }

    pub(super) fn bytes(&self, world: &World) -> u64 {
        let Some(Eventually::Initialized(raster)) =
            world.resources.get::<Eventually<RasterResources>>()
        else {
            return 0;
        };
        // MapLibre releases decoded pixels on upload. The mounted catalog
        // keeps the original dimensions. Walk live raster coordinates only,
        // since binding removal need not increment the insertion revision.
        world
            .tiles
            .pyramid_of::<RasterLayersDataComponent>()
            .coords_coarse_to_fine()
            .filter_map(|coords| {
                raster.get_bound_texture(&self.source, &coords)?;
                let tile = TileId {
                    zoom: u8::from(coords.z),
                    x: coords.x.try_into().ok()?,
                    y: coords.y.try_into().ok()?,
                };
                let image = self.catalog.imagery_tile(tile)?;
                Some(texture_bytes(image.width, image.height))
            })
            .fold(0, u64::saturating_add)
    }
}

// Match RasterResources::create_imagery_texture's RGBA8 chain. Each axis
// stops at one texel independently on narrow or odd-sized source images.
fn texture_bytes(width: u32, height: u32) -> u64 {
    let cap = if width.max(height) <= 256 { 4 } else { 5 };
    (0..mip_level_count(width, height).min(cap))
        .map(|level| {
            let w = u64::from((width >> level).max(1));
            let h = u64::from((height >> level).max(1));
            w.saturating_mul(h).saturating_mul(4)
        })
        .fold(0, u64::saturating_add)
}

#[cfg(test)]
mod tests;
