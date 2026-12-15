//! Bind building payloads to an immutable offline DEM before MapLibre uploads them.

mod footprints;
use super::BuildingFormat;
use sim_scenery::{CatalogScenery, TileId, decode_terrarium, encode_terrarium};
use std::{rc::Rc, sync::Arc};

use maplibre::{
    context::MapContext,
    coords::{EXTENT, WorldTileCoords},
    headless::environment::HeadlessEnvironment,
    kernel::Kernel,
    mesh::{AvailableMeshLayerBucket, MeshHeightMode, MeshLayerBucketComponent},
    plugin::{Plugin, PluginError},
    render::Renderer,
    schedule::{RenderStageLabel, Schedule},
    tcs::{tiles::Tiles, world::World},
    terrain::source::{DemSource, dem_source},
};

pub(super) struct PinnedGround(pub(super) Arc<CatalogScenery>, pub(super) BuildingFormat);

impl Plugin<HeadlessEnvironment> for PinnedGround {
    fn build(
        &self,
        schedule: &mut Schedule,
        _: Rc<Kernel<HeadlessEnvironment>>,
        _: &mut World,
        _: &mut Renderer,
    ) -> Result<(), PluginError> {
        // The worker messages are ingested in Request. Geometry is still on
        // the CPU here, before the Queue systems see it.
        let catalog = self.0.clone();
        let format = self.1;
        schedule.add_system_to_stage(RenderStageLabel::Prepare, move |ctx: &mut MapContext| {
            if format == BuildingFormat::Mvt {
                footprints::prepare(ctx, &catalog);
                return Ok(());
            }
            let tiles = &mut ctx.world.tiles;
            let incoming: Vec<_> = tiles
                .pyramid_of::<MeshLayerBucketComponent>()
                .coords_coarse_to_fine()
                .filter(|&id| {
                    tiles
                        .query::<&MeshLayerBucketComponent>(id)
                        .is_some_and(|c| c.uploaded_stamp.is_none())
                })
                .collect();
            if !incoming.is_empty()
                && let Some(source) = dem_source(&ctx.style)
            {
                for id in incoming {
                    anchor(tiles, id, &source, &catalog);
                }
            }
            Ok(())
        })?;
        Ok(())
    }
}

fn anchor(tiles: &mut Tiles, id: WorldTileCoords, source: &DemSource, catalog: &CatalogScenery) {
    let Some(data) = tiles.query_mut::<&mut MeshLayerBucketComponent>(id) else {
        return;
    };
    // A replacement invalidates the stamp of the entire component. Its
    // committed layers may already be on the GPU and must stay untouched.
    let group = if data.pending_replacements.is_empty() {
        &mut data.layers
    } else {
        &mut data.pending_replacements
    };
    for bucket in group {
        if let Some(values) = offsets(catalog, bucket, source) {
            let mut vertices = bucket.buffer.vertices.iter_mut();
            for (feature, meters) in bucket.features.iter().zip(values) {
                for v in vertices.by_ref().take(feature.vertex_range.len()) {
                    *v = v.with_elevation_offset(meters);
                }
            }
            bucket.height_mode = MeshHeightMode::Absolute;
        }
    }
}

// Validate the complete bucket first. A missing sample keeps every part
// relative, so a later DEM arrival can still correct the geometry.
fn offsets(
    catalog: &CatalogScenery,
    bucket: &AvailableMeshLayerBucket,
    source: &DemSource,
) -> Option<Vec<f32>> {
    if bucket.height_mode != MeshHeightMode::Ground
        || bucket.cpu_released
        || bucket.features.is_empty()
        || bucket.style_layer_id != "buildings-meshes"
    {
        return None;
    }
    let mut end = 0;
    let mut values = Vec::with_capacity(bucket.features.len());
    for feature in &bucket.features {
        let span = &feature.vertex_range;
        if span.start != end || span.end <= span.start {
            return None;
        }
        end = span.end;
        values.push(sample(catalog, source, bucket.coords, feature.bbox_center)?);
    }
    (end as usize == bucket.buffer.vertices.len()).then_some(values)
}

fn sample(
    catalog: &CatalogScenery,
    source: &DemSource,
    id: WorldTileCoords,
    center: [f32; 2],
) -> Option<f32> {
    let world = 2_f64.powi(i32::from(u8::from(id.z)));
    let mx = (f64::from(id.x) + f64::from(center[0]) / EXTENT) / world;
    let my = (f64::from(id.y) + f64::from(center[1]) / EXTENT) / world;
    if source.maxzoom > 22 || !mx.is_finite() || !(0.0..1.0).contains(&my) {
        return None;
    }
    // A route can keep different DEM levels at the two airports. Resolve
    // the centroid at the best resident level, including across tile edges.
    let (tile, dem, x, y) = (0..=source.maxzoom).rev().find_map(|zoom| {
        let scale = 2_f64.powi(i32::from(zoom));
        let x = (mx - mx.floor()) * scale;
        let y = my * scale;
        let tile = TileId {
            x: x.floor() as u32,
            y: y.floor() as u32,
            zoom,
        };
        Some((tile, catalog.elevation_tile(tile)?, x, y))
    })?;
    let (w, h) = (dem.width(), dem.height());
    if w == 0 || h == 0 {
        return None;
    }
    let (u, v) = (x.fract() * f64::from(w), y.fract() * f64::from(h));
    let (i, j) = (u.floor() as u32, v.floor() as u32);
    // MapLibre puts its sample at the integer texel, whereas Simulate's
    // height sampler uses half-pixel centres. Match the mesh upload path.
    let raw = |a: u32, b: u32| {
        if a < w && b < h {
            return dem.texel(a, b);
        }
        let next = TileId {
            x: (tile.x + a / w) % (1 << tile.zoom),
            y: tile.y + b / h,
            ..tile
        };
        catalog
            .elevation_tile(next)
            .filter(|t| t.width() == w && t.height() == h)
            .and_then(|t| t.texel(a % w, b % h))
            .or_else(|| dem.texel(a.min(w - 1), b.min(h - 1)))
    };
    // Host-supplied heights can be fractional. The renderer quantizes
    // individual texels when it builds the Terrarium image.
    let texel = |a, b| {
        let height = raw(a, b)?;
        height
            .is_finite()
            .then(|| decode_terrarium(encode_terrarium(height)))
    };
    let row = |b| Some(texel(i, b)? * (1.0 - u.fract()) + texel(i + 1, b)? * u.fract());
    let height = ((row(j)? * (1.0 - v.fract()) + row(j + 1)? * v.fract())
        * f64::from(source.exaggeration)) as f32;
    height.is_finite().then_some(height)
}

#[cfg(test)]
mod tests;
