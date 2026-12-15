//! Let the vector covering use resident skyline children when a terrain
//! drape has completed an empty vector bucket below the mesh source floor.
use super::*;
use earth3d_core::vector_layer::{DETAIL_ZOOM, SKYLINE_ZOOM};
use maplibre::{
    coords::WorldTileCoords,
    io::tile_sources::TileKind,
    plugin::PluginError,
    render::{
        Renderer,
        tile_view_pattern::{HasTile, ViewTileSources},
    },
    schedule::Schedule,
    tcs::world::World,
};

pub(super) fn accepts(style: &Style) -> bool {
    let Some(maplibre::style::source::Source::Vector(source)) = style.sources.get("earth3d") else {
        return false;
    };
    source.minzoom == Some(SKYLINE_ZOOM) && source.maxzoom == Some(DETAIL_ZOOM)
}

#[derive(Default)]
pub(super) struct Reach;

impl Plugin<HeadlessEnvironment> for Reach {
    fn build(
        &self,
        _: &mut Schedule,
        _: std::rc::Rc<maplibre::kernel::Kernel<HeadlessEnvironment>>,
        world: &mut World,
        _: &mut Renderer,
    ) -> Result<(), PluginError> {
        world
            .resources
            .get_or_init_mut::<ViewTileSources>()
            .add::<Self>(TileKind::Vector);
        Ok(())
    }
}

impl HasTile for Reach {
    // The vector upload pass prefers any available ancestor over a partial
    // set of children. An empty fallback can therefore prevent street geometry
    // from uploading and leave the mesh ineligible for the draw pass.
    fn nearest_ancestor_candidate(
        &self,
        coords: WorldTileCoords,
        world: &World,
    ) -> Option<WorldTileCoords> {
        if !self.has_tile(coords, world) {
            return None;
        }
        coords.get_parent()
    }

    fn has_tile(&self, coords: WorldTileCoords, world: &World) -> bool {
        use maplibre::vector::{VectorLayerBucket, VectorLayerBucketComponent};
        // The vector covering is shared with the host's polar fill and
        // optional curb layer. Keep populated parents and every unrelated
        // level. MapLibre still decides which descendants are ready to draw.
        let z = u8::from(coords.z);
        if z != SKYLINE_ZOOM - 1
            || !world
                .tiles
                .pyramid_of::<maplibre::mesh::MeshLayerBucketComponent>()
                .has_descendants(coords, usize::from(DETAIL_ZOOM - z))
        {
            return true;
        }
        world
            .tiles
            .query::<&VectorLayerBucketComponent>(coords)
            .is_some_and(|tile| {
                tile.layers.iter().any(|layer| match layer {
                    VectorLayerBucket::AvailableLayer(bucket) => bucket.buffer.usable_indices > 0,
                    VectorLayerBucket::Missing(_) => false,
                })
            })
    }
}
