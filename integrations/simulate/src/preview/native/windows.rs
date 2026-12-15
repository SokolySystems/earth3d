//! Shade opaque building meshes in their original MapLibre draw. Keep its
//! tile selection, vertex buffers, clipping, depth and upload accounting.

mod pipeline;

use maplibre::{
    context::MapContext,
    headless::environment::HeadlessEnvironment,
    kernel::Kernel,
    mesh::MeshBufferPool,
    plugin::{Plugin, PluginError},
    render::{
        Renderer,
        eventually::Eventually::{self, Initialized},
        projection::ProjectionGpuResources,
        render_phase::{Draw, LayerDrawKind, LayerItem, RenderPhase},
        tile_view_pattern::WgpuTileViewPattern,
        tracked_pass::TrackedRenderPass,
    },
    schedule::{RenderStageLabel, Schedule, system::SystemResult},
    tcs::world::World,
};
use std::rc::Rc;

pub(super) struct Facades(pub(super) [f64; 4]);

struct Material {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    parameters: [f32; 4],
}

impl Plugin<HeadlessEnvironment> for Facades {
    fn build(
        &self,
        schedule: &mut Schedule,
        _: Rc<Kernel<HeadlessEnvironment>>,
        _: &mut World,
        _: &mut Renderer,
    ) -> Result<(), PluginError> {
        let origin = anchor(self.0);
        let mut items = Vec::new();
        schedule.add_system_to_stage(RenderStageLabel::Queue, move |ctx: &mut MapContext| {
            queue(ctx, origin, &mut items)
        })?;
        Ok(())
    }
}

// Subtract a fixed Mercator origin before adding tile-local coordinates.
// Camera motion and a tile zoom change must not move the window grid.
fn anchor([w, s, e, n]: [f64; 4]) -> [f32; 3] {
    let lat = ((s + n) * 0.5).to_radians();
    [
        ((w + e) / 720.0 + 0.5) as f32,
        (0.5 - lat.tan().asinh() / std::f64::consts::TAU) as f32,
        (40_075_016.686 * lat.cos()) as f32,
    ]
}

fn queue(ctx: &mut MapContext, origin: [f32; 3], items: &mut Vec<LayerItem>) -> SystemResult {
    let resources = &mut ctx.world.resources;
    let Some(phase) = resources.get::<RenderPhase<LayerItem>>() else {
        return Ok(());
    };
    if !phase
        .as_ref()
        .iter()
        .any(|it| it.draw_kind == LayerDrawKind::MeshOpaque)
    {
        return Ok(());
    }
    if resources.get::<Material>().is_none() {
        let Some(Initialized(projection)) = resources.get::<Eventually<ProjectionGpuResources>>()
        else {
            return Ok(());
        };
        let material = pipeline::create(&ctx.renderer, projection, origin);
        resources.insert(material);
    }
    let strength = ctx
        .style
        .global_state_value(super::lighting::EMISSION)
        .as_f64()
        .unwrap_or(0.0) as f32;
    if let Some(material) = resources.get_mut::<Material>()
        && material.parameters[3] != strength
    {
        material.parameters[3] = strength;
        ctx.renderer.queue.write_buffer(
            &material.uniform,
            0,
            material.parameters.map(f32::to_le_bytes).as_flattened(),
        );
    }
    if let Some(phase) = resources.get_mut::<RenderPhase<LayerItem>>() {
        items.clear();
        phase.retain(|item| {
            if item.draw_kind != LayerDrawKind::MeshOpaque {
                return true;
            }
            items.push(LayerItem {
                draw_function: &Building,
                draw_kind: LayerDrawKind::Other,
                ..*item
            });
            false
        });
        phase.extend_from_slice(items);
    }
    Ok(())
}

struct Building;
impl Draw<LayerItem> for Building {
    fn draw<'w>(&self, pass: &mut TrackedRenderPass<'w>, world: &'w World, item: &LayerItem) {
        let r = &world.resources;
        let (
            Some(material),
            Some(Initialized(pool)),
            Some(Initialized(pattern)),
            Some(Initialized(projection)),
        ) = (
            r.get::<Material>(),
            r.get::<Eventually<MeshBufferPool>>(),
            r.get::<Eventually<WgpuTileViewPattern>>(),
            r.get::<Eventually<ProjectionGpuResources>>(),
        )
        else {
            return;
        };
        let Some(entry) =
            pool.as_ref()
                .resolve_entry(item.tile.coords, item.style_layer, item.entry_slot)
        else {
            return;
        };
        let Some(instance) = item.source_shape.buffer_range() else {
            return;
        };
        let len = entry.indices_range().len() as u32;
        let range = item
            .run
            .filter(|r| r.end != u32::MAX)
            .map_or(0..len, |r| r.start.min(len)..r.end.min(len));
        if range.is_empty() {
            return;
        }
        pass.set_pipeline(&material.pipeline);
        pass.set_bind_group(0, projection.bind_group_for(item.projection), &[]);
        pass.set_bind_group(1, &material.group, &[]);
        let (first, base) = pool.bind_layer(pass, entry, (Some(3), false));
        pass.set_vertex_buffer(1, pattern.buffer().slice(instance));
        pass.set_vertex_buffer(
            2,
            pool.metadata_for(entry)
                .slice(entry.layer_metadata_buffer_range()),
        );
        pass.draw_indexed(first + range.start..first + range.end, base, 0..1);
    }
}
