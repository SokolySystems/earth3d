//! Seed MapLibre's shared DEM pool from decoded offline tiles, at most one
//! texture per submission after both visible geometry and the host reserve.
use super::{LandmarkStats, NativeScenery, SceneryStats};
use maplibre::{
    context::MapContext,
    coords::WorldTileCoords,
    io::tile_sources::RasterSourceId,
    render::memory_budget::MemoryBudget,
    terrain::{
        DemTileComponent, GpuDemPool, dem_store::canonical_dem_source,
        gpu_dem_pool::MAX_GPU_DEM_TEXTURES, source::dem_source,
    },
};
use sim_geo::Geodetic;
use sim_maplibre::tile_id_to_world_coords;
use sim_scenery::{TileId, project_to_tile};

impl NativeScenery {
    /// Request up to four DEM tiles around a departure or waypoint at the
    /// catalog's finest zoom. Only decoded CPU-resident tiles are eligible.
    /// Each budgeted submission may upload one whole tile from spare capacity.
    /// Set a shared scenery budget before scheduling. Call with None to cancel.
    /// A new waypoint replaces outstanding work. Disabling the budget cancels it.
    /// This makes no network requests and does not pin GPU allocations.
    pub fn set_terrain_warmup(&mut self, position: Option<&Geodetic>) {
        let mut tracker = self.landmark.allocation.0.borrow_mut();
        tracker.warmup = tracker.budget.and(position).and_then(|point| {
            let ctx = self.map.context();
            let source = dem_source(&ctx.style)?;
            let source_id = RasterSourceId::from(source.name.as_str());
            Some(Warmup {
                source: canonical_dem_source(&ctx.style, &source_id),
                tiles: nearby(point, source.maxzoom),
            })
        });
        self.still = None;
    }
}

pub(super) struct Warmup {
    source: RasterSourceId,
    tiles: Vec<WorldTileCoords>,
}

// Cover the nearest tile corner. This includes the waypoint tile and the
// neighbours a turn across either nearby edge can bring into view.
fn nearby(position: &Geodetic, zoom: u8) -> Vec<WorldTileCoords> {
    let Some(p) = project_to_tile(position, zoom) else {
        return Vec::new();
    };
    let n = 1_i64 << zoom;
    let dx = if p.u < 0.5 { -1 } else { 1 };
    let dy = if p.v < 0.5 { -1 } else { 1 };
    let mut offsets = [(dx, dy), (dx, 0), (0, dy), (0, 0)];
    // Pop from the back, nearest edge first.
    if (p.u - 0.5).abs() > (p.v - 0.5).abs() {
        offsets.swap(1, 2);
    }
    let mut tiles = Vec::with_capacity(4);
    for (x, y) in offsets {
        let y = i64::from(p.tile.y) + y;
        if !(0..n).contains(&y) {
            continue;
        }
        let x = (i64::from(p.tile.x) + x).rem_euclid(n);
        let id = TileId {
            zoom,
            x: x as u32,
            y: y as u32,
        };
        if let Some(coords) = tile_id_to_world_coords(id)
            && !tiles.contains(&coords)
        {
            tiles.push(coords);
        }
    }
    tiles
}

impl Warmup {
    pub(super) fn done(&self) -> bool {
        self.tiles.is_empty()
    }

    pub(super) fn step(
        &mut self,
        ctx: &mut MapContext,
        s: &mut SceneryStats,
        sites: LandmarkStats,
    ) {
        let resources = &mut ctx.world.resources;
        if resources
            .get::<MemoryBudget>()
            .is_some_and(MemoryBudget::is_tight)
        {
            return;
        }
        let Some(pool) = resources.get_mut::<GpuDemPool>() else {
            return;
        };
        // Never evict a demanded tile to make room for speculative content.
        if pool.texture_count() >= MAX_GPU_DEM_TEXTURES {
            return;
        }
        while let Some(coords) = self.tiles.pop() {
            let Some(DemTileComponent::Loaded(dem)) =
                ctx.world.tiles.query::<&DemTileComponent>(coords)
            else {
                continue;
            };
            if !pool.needs_upload(&self.source, coords, dem) {
                continue;
            }
            let bytes = dem.pixels().len() as u64;
            if !fits(s, sites, bytes) {
                self.tiles.push(coords);
                return;
            }
            pool.upload(
                &ctx.renderer.device,
                &ctx.renderer.queue,
                &self.source,
                coords,
                dem,
            );
            let prior = s.pools.elevation;
            s.pools.elevation = prior.max(pool.texture_bytes() as u64);
            s.resident_bytes = s.resident_bytes.saturating_add(s.pools.elevation - prior);
            s.terrain_warmup_bytes = bytes;
            return;
        }
    }
}

fn fits(s: &SceneryStats, sites: LandmarkStats, bytes: u64) -> bool {
    bytes
        <= s.budget
            .resident_bytes
            .saturating_sub(s.resident_bytes)
            .saturating_sub(sites.resident_bytes)
        && bytes
            <= s.budget
                .upload_bytes
                .saturating_sub(s.early_upload_bytes)
                .saturating_sub(s.late_allowance)
                .saturating_sub(sites.upload_bytes)
}

#[cfg(test)]
mod tests;
