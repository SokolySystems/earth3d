//! Sample the live MapLibre allocations shared by both visual slots.
use super::SceneryPools;
use maplibre::{
    context::MapContext,
    mesh::MeshBufferPool,
    render::{
        RenderResources,
        eventually::Eventually::{self, Initialized},
    },
    sdf::SymbolBufferPool,
    terrain::{
        GpuDemPool,
        resources::{MIN_DRAPE_SIZE, TerrainResources},
    },
    vector::VectorBufferPool,
};

pub(super) fn measure(ctx: &MapContext, stereo: bool) -> SceneryPools {
    let resources = &ctx.world.resources;
    let mut pools = SceneryPools::default();
    if let Some(Initialized(pool)) = resources.get::<Eventually<VectorBufferPool>>() {
        pools.vectors = pool.device_buffer_bytes();
    }
    if let Some(Initialized(pool)) = resources.get::<Eventually<MeshBufferPool>>() {
        pools.meshes = pool.device_buffer_bytes();
    }
    if let Some(Initialized(pool)) = resources.get::<Eventually<SymbolBufferPool>>() {
        pools.symbols = pool.device_buffer_bytes();
    }
    if let Some(Initialized(terrain)) = resources.get::<Eventually<TerrainResources>>() {
        let (drapes, dem) = terrain.texture_bytes();
        pools.drape_edge = terrain.drape_size();
        pools.drapes = drapes as u64;
        pools.elevation = dem as u64;
        pools.scratch = scratch_bytes(terrain);
    }
    if let Some(pool) = resources.get::<GpuDemPool>() {
        // Terrain bindings can point into this pool. Match MapLibre's
        // residency accounting instead of billing both owners of a DEM.
        pools.elevation = pools.elevation.max(pool.texture_bytes() as u64);
    }
    let eyes = if stereo { 2 } else { 1 };
    pools.targets = targets(&ctx.renderer.resources).saturating_mul(eyes);
    pools.uniforms = super::super::windows::uniform_bytes(&ctx.world).saturating_add(
        super::super::air::uniform_bytes(&ctx.renderer.resources).saturating_mul(eyes),
    );
    pools
}

fn bytes(texture: &wgpu::Texture) -> u64 {
    texture
        .format()
        .theoretical_memory_footprint(texture.size())
        .saturating_mul(u64::from(texture.sample_count()))
}

fn targets(state: &RenderResources) -> u64 {
    let mut total = 0u64;
    if let Initialized(color) = &state.render_target {
        total = bytes(color.texture());
    }
    if let Initialized(Some(msaa)) = &state.multisampling_texture {
        total = total.saturating_add(bytes(msaa.texture()));
    }
    for target in [&state.depth_texture, &state.depth_readout_texture] {
        if let Initialized(texture) = target {
            total = total.saturating_add(bytes(texture.texture()));
        }
    }
    total
}

fn scratch_bytes(terrain: &TerrainResources) -> u64 {
    // The configured maximum need not be a power of two. Smaller drape
    // tiers share one scratch pair per distinct edge.
    let mut total = 0u64;
    let maximum = terrain.drape_size();
    for edge in [MIN_DRAPE_SIZE, 512, 1024]
        .into_iter()
        .filter(|e| *e < maximum)
        .chain([maximum])
    {
        if let Some(scratch) = terrain.scratch_for_size(edge) {
            total = total.saturating_add(bytes(scratch.depth_stencil.texture()));
            if let Some(color) = &scratch.color {
                total = total.saturating_add(bytes(color.texture()));
            }
        }
    }
    total
}
