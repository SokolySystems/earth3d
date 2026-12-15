use super::{Params, Renderer, World};
use maplibre::render::{
    RenderResources,
    eventually::Eventually::Initialized,
    graph::{Node, RenderContext},
};

#[derive(Default)]
pub(super) struct State {
    gpu: [Option<Gpu>; 2],
    pipeline: Option<wgpu::RenderPipeline>,
}

struct Gpu {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    last: Option<Params>,
    depth: wgpu::Texture,
    group: wgpu::BindGroup,
}

impl State {
    pub(super) fn prepare(&mut self, renderer: &Renderer, pair: [Option<Params>; 2], index: usize) {
        if pair[1].is_none() {
            self.gpu[1] = None;
        }
        let Some(gpu) = self.gpu.get_mut(index) else {
            return;
        };
        let params = pair.get(index).copied().flatten();
        let (Some(values), Initialized(depth)) =
            (params, &renderer.resources.depth_readout_texture)
        else {
            // Release the previous depth attachment, but keep the compiled shader.
            *gpu = None;
            return;
        };
        let texture = depth.texture();
        if !texture
            .usage()
            .contains(wgpu::TextureUsages::TEXTURE_BINDING)
        {
            *gpu = None;
            return;
        }
        if gpu.as_ref().is_none_or(|g| g.depth != *texture) {
            let pipeline = self.pipeline.get_or_insert_with(|| {
                compile(
                    &renderer.device,
                    renderer.resources.surface.surface_format(),
                )
            });
            *gpu = Some(Gpu::new(&renderer.device, texture, pipeline.clone()));
        }
        if let Some(g) = gpu
            && g.last != Some(values)
        {
            renderer
                .queue
                .write_buffer(&g.uniform, 0, values.map(f32::to_le_bytes).as_flattened());
            g.last = Some(values);
        }
    }
}

impl Gpu {
    fn new(device: &wgpu::Device, depth: &wgpu::Texture, pipeline: wgpu::RenderPipeline) -> Self {
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("earth3d air inputs"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let view = depth.create_view(&wgpu::TextureViewDescriptor {
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("earth3d weather"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        Self {
            pipeline,
            uniform,
            last: None,
            depth: depth.clone(),
            group,
        }
    }
}

fn compile(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let code = include_str!("air.wgsl");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("earth3d air"),
        source: wgpu::ShaderSource::Wgsl(code.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("earth3d visibility and rain"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vertex"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::COLOR,
            })],
        }),
        primitive: Default::default(),
        multisample: Default::default(),
        depth_stencil: None,
        multiview_mask: None,
        cache: None,
    })
}

pub(super) struct Pass;

pub(super) fn draws(world: &World) -> u32 {
    world
        .resources
        .get::<State>()
        .map_or(0, |s| s.gpu.iter().flatten().count() as u32 * 2)
}

fn active(world: &World) -> bool {
    prepared(world).is_some()
}

fn prepared(world: &World) -> Option<&Gpu> {
    let state = world.resources.get::<State>()?;
    state
        .gpu
        .get(super::super::stereo::eye_index(world))?
        .as_ref()
}

impl Node for Pass {
    fn writes_custom_scene_depth(&self) -> bool {
        false
    }
    fn has_active_work(&self, _: &RenderResources, world: &World) -> bool {
        active(world)
    }
    fn run(&self, ctx: &mut RenderContext, state: &RenderResources, world: &World) {
        let (Some(g), Initialized(target), Initialized(depth)) = (
            prepared(world),
            &state.render_target,
            &state.depth_readout_texture,
        ) else {
            return;
        };
        if depth.texture() != &g.depth {
            return;
        }
        let mut pass = ctx
            .command_encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("earth3d weather"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        pass.set_pipeline(&g.pipeline);
        pass.set_bind_group(0, &g.group, &[]);
        pass.draw(0..3, 0..1);
    }
}
