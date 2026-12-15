//! Shade walls and curb lights in their original MapLibre draws. Keep
//! tile selection, vertex buffers, clipping, depth and upload accounting.

mod pipeline;
#[cfg(test)]
mod tests;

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
    style::StyleLayerId,
    tcs::world::World,
    vector::{IndexEntry, VectorBufferPool},
};
use std::rc::Rc;

/// Shared WGSL window pattern for hosts that draw their own facade geometry.
pub const EMISSION_WGSL: &str = include_str!("windows/emission.wgsl");

/// A single region's material plugin. Only explicitly bound style layers can
/// replace MapLibre draw functions. Leave unrelated building and POI layers alone.
#[derive(Clone, Copy)]
pub struct Facades {
    bounds: [f64; 4],
    vector: Option<StyleLayerId>,
    mesh: Option<StyleLayerId>,
    curbs: Option<StyleLayerId>,
    emission_mask: bool,
}

impl Facades {
    /// Anchor the procedural grid to geographic [west, south, east, north]
    /// bounds in degrees. No layers are bound initially.
    #[must_use]
    pub fn new(bounds: [f64; 4]) -> Self {
        Self {
            bounds,
            vector: None,
            mesh: None,
            curbs: None,
            emission_mask: false,
        }
    }

    /// Bind a fill-extrusion layer whose color uses [`paint`].
    #[must_use]
    pub fn with_vector(mut self, id: &str) -> Self {
        self.vector = Some(StyleLayerId::intern(id));
        self
    }

    /// Bind the opaque pass of a mesh layer carrying earth3d facade metadata.
    #[must_use]
    pub fn with_mesh(mut self, id: &str) -> Self {
        self.mesh = Some(StyleLayerId::intern(id));
        self
    }

    /// Bind a circle layer containing earth3d street light points.
    #[must_use]
    pub fn with_curbs(mut self, id: &str) -> Self {
        self.curbs = Some(StyleLayerId::intern(id));
        self
    }

    /// Reserve destination alpha for a host that relights an opaque scene.
    /// The host must start with alpha one and recover the light weight as
    /// `1 - alpha` before compositing. RGB remains the normal shaded result.
    /// Leave this disabled on surfaces that need transparency.
    #[must_use]
    pub fn with_emission_mask(mut self) -> Self {
        self.emission_mask = true;
        self
    }

    fn accepts(self, kind: LayerDrawKind, id: StyleLayerId) -> bool {
        match kind {
            LayerDrawKind::MeshOpaque => self.mesh == Some(id),
            LayerDrawKind::ExtrusionColor => self.vector == Some(id),
            LayerDrawKind::VectorCircle => self.curbs == Some(id),
            _ => false,
        }
    }
}

struct Material {
    layout: wgpu::BindGroupLayout,
    pipelines: [Option<wgpu::RenderPipeline>; 6],
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    parameters: [f32; 4],
    streets: f32,
}

/// Resident GPU bytes for the shared lamp uniform, zero before first draw.
#[must_use]
pub fn uniform_bytes(world: &World) -> u64 {
    world
        .resources
        .get::<Material>()
        .map_or(0, |m| m.uniform.size())
}

impl Material {
    fn pipeline(&self, kind: Surface) -> Option<&wgpu::RenderPipeline> {
        self.pipelines.get(kind as usize)?.as_ref()
    }
}

impl Plugin<HeadlessEnvironment> for Facades {
    fn build(
        &self,
        schedule: &mut Schedule,
        _: Rc<Kernel<HeadlessEnvironment>>,
        _world: &mut World,
        _: &mut Renderer,
    ) -> Result<(), PluginError> {
        #[cfg(feature = "draw-audit")]
        if self.mesh.is_some() {
            _world.resources.insert(crate::audit::Recorder::default());
        }
        let origin = anchor(self.bounds);
        let layers = *self;
        let mut items = Vec::new();
        schedule.add_system_to_stage(RenderStageLabel::Queue, move |ctx: &mut MapContext| {
            queue(ctx, origin, layers, &mut items)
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

/// MapLibre color expression packing the signed window code into facade alpha.
#[must_use]
pub fn paint() -> serde_json::Value {
    serde_json::json!([
        "to-color",
        [
            "concat",
            ["get", "facade_rgb"],
            ["coalesce", ["get", "window_v1"], "ff"]
        ],
        "#9aa4b2"
    ])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Mesh,
    Vector,
    Uniform,
    Compact,
    Lamp,
    UniformLamp,
}

impl Surface {
    fn lamp(self) -> bool {
        matches!(self, Self::Lamp | Self::UniformLamp)
    }
}

fn surface(world: &World, item: &LayerItem, layers: Facades) -> Option<&'static Surface> {
    if !layers.accepts(item.draw_kind, item.style_layer) {
        return None;
    }
    match item.draw_kind {
        LayerDrawKind::MeshOpaque => Some(&Surface::Mesh),
        LayerDrawKind::ExtrusionColor | LayerDrawKind::VectorCircle => {
            let Initialized(pool) = world.resources.get::<Eventually<VectorBufferPool>>()? else {
                return None;
            };
            let entry =
                pool.as_ref()
                    .resolve_entry(item.tile.coords, item.style_layer, item.entry_slot)?;
            if item.draw_kind == LayerDrawKind::VectorCircle {
                return Some(if entry.is_uniform_feature_metadata() {
                    &Surface::UniformLamp
                } else {
                    &Surface::Lamp
                });
            }
            Some(if entry.is_compact_extrusion() {
                &Surface::Compact
            } else if entry.is_uniform_feature_metadata() {
                &Surface::Uniform
            } else {
                &Surface::Vector
            })
        }
        _ => None,
    }
}

fn queue(
    ctx: &mut MapContext,
    origin: [f32; 3],
    layers: Facades,
    items: &mut Vec<LayerItem>,
) -> SystemResult {
    #[cfg(feature = "draw-audit")]
    crate::audit::covering(&ctx.world);
    let resources = &ctx.world.resources;
    let Some(phase) = resources.get::<RenderPhase<LayerItem>>() else {
        return Ok(());
    };
    // The extrusion color pass must stay between the depth pass and stencil clear.
    items.clear();
    let mut needed = [None; 6];
    for (index, item) in phase.as_ref().iter().enumerate() {
        let Some(kind) = surface(&ctx.world, item, layers) else {
            continue;
        };
        if let Some(slot) = needed.get_mut(*kind as usize) {
            *slot = Some(*kind);
        }
        if items.is_empty() {
            items.extend_from_slice(phase.as_ref());
        }
        if let Some(replacement) = items.get_mut(index) {
            replacement.draw_function = kind;
            replacement.draw_kind = LayerDrawKind::Other;
        }
    }
    if items.is_empty() {
        return Ok(());
    }
    let resources = &mut ctx.world.resources;
    if resources.get::<Material>().is_none() {
        resources.insert(pipeline::create(&ctx.renderer, origin));
    }
    for kind in needed.into_iter().flatten() {
        if resources
            .get::<Material>()
            .is_some_and(|m| m.pipeline(kind).is_some())
        {
            continue;
        }
        let (Some(Initialized(projection)), Some(material)) = (
            resources.get::<Eventually<ProjectionGpuResources>>(),
            resources.get::<Material>(),
        ) else {
            return Ok(());
        };
        let compiled = pipeline::compile(
            &ctx.renderer,
            projection,
            &material.layout,
            kind,
            layers.emission_mask,
        );
        if let Some(slot) = resources
            .get_mut::<Material>()
            .and_then(|m| m.pipelines.get_mut(kind as usize))
        {
            *slot = Some(compiled);
        }
    }
    refresh(ctx);
    if let Some(phase) = ctx.world.resources.get_mut::<RenderPhase<LayerItem>>() {
        phase.clear();
        phase.extend_from_slice(items);
    }
    Ok(())
}

fn refresh(ctx: &mut MapContext) {
    let resources = &mut ctx.world.resources;
    let strength = ctx
        .style
        .global_state_value(crate::EMISSION)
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
    if let Some(material) = resources.get_mut::<Material>() {
        let value = ctx
            .style
            .global_state_value(crate::STREETS)
            .as_f64()
            .unwrap_or(0.0) as f32;
        if material.streets != value
            && (material.pipeline(Surface::Lamp).is_some()
                || material.pipeline(Surface::UniformLamp).is_some())
        {
            material.streets = value;
            ctx.renderer
                .queue
                .write_buffer(&material.uniform, 16, &value.to_le_bytes());
        }
    }
}

enum Geometry<'a> {
    Mesh(&'a MeshBufferPool),
    Vector(&'a VectorBufferPool),
}

impl<'a> Geometry<'a> {
    fn entry(&self, item: &LayerItem) -> Option<&'a IndexEntry> {
        let index = match self {
            Self::Mesh(pool) => (*pool).as_ref(),
            Self::Vector(pool) => (*pool).as_ref(),
        };
        index.resolve_entry(item.tile.coords, item.style_layer, item.entry_slot)
    }
    fn bind(
        &self,
        pass: &mut TrackedRenderPass<'a>,
        entry: &'a IndexEntry,
        kind: Surface,
    ) -> (u32, i32) {
        let feature = matches!(kind, Surface::Vector | Surface::Mesh | Surface::Lamp).then_some(3);
        let (indices, metadata) = match self {
            Self::Mesh(pool) => (
                pool.bind_layer(pass, entry, (feature, false)),
                pool.metadata_for(entry),
            ),
            Self::Vector(pool) => (
                pool.bind_layer(pass, entry, (feature, false)),
                pool.metadata_for(entry),
            ),
        };
        pass.set_vertex_buffer(2, metadata.slice(entry.layer_metadata_buffer_range()));
        indices
    }
}

impl Draw<LayerItem> for Surface {
    fn draw<'w>(&self, pass: &mut TrackedRenderPass<'w>, world: &'w World, item: &LayerItem) {
        let r = &world.resources;
        let geometry = if *self == Self::Mesh {
            let Some(Initialized(pool)) = r.get::<Eventually<MeshBufferPool>>() else {
                return;
            };
            Geometry::Mesh(pool)
        } else {
            let Some(Initialized(pool)) = r.get::<Eventually<VectorBufferPool>>() else {
                return;
            };
            Geometry::Vector(pool)
        };
        let (Some(material), Some(Initialized(pattern)), Some(Initialized(projection))) = (
            r.get::<Material>(),
            r.get::<Eventually<WgpuTileViewPattern>>(),
            r.get::<Eventually<ProjectionGpuResources>>(),
        ) else {
            return;
        };
        let (Some(entry), Some(pipeline)) = (geometry.entry(item), material.pipeline(*self)) else {
            return;
        };
        if self.lamp() && material.streets <= 0.0 {
            return;
        }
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
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, projection.bind_group_for(item.projection), &[]);
        pass.set_bind_group(1, &material.group, &[]);
        if *self != Self::Mesh {
            pass.set_stencil_reference(u32::from(item.source_shape.stencil_reference()));
        }
        let (first, base) = geometry.bind(pass, entry, *self);
        pass.set_vertex_buffer(1, pattern.buffer().slice(instance));
        pass.draw_indexed(first + range.start..first + range.end, base, 0..1);
        #[cfg(feature = "draw-audit")]
        if *self == Self::Mesh {
            crate::audit::record(world, item.tile.coords, range);
        }
    }
}
