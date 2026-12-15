//! Reuse the slot's depth and lighting pass. Only upload a level once it is visible.
use super::{Frame, Landmark, LandmarkStats, Level, Params, Renderer, World};
use maplibre::render::tracked_pass::TrackedRenderPass;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct State {
    site: Option<Resident>,
    pipeline: Option<wgpu::RenderPipeline>,
    pub(super) stats: LandmarkStats,
}

struct Resident {
    asset: Landmark,
    coarse: Option<wgpu::Buffer>,
    fine: Option<wgpu::Buffer>,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    last: Option<Params>,
    detailed: bool,
}

impl State {
    pub(super) fn prepare(&mut self, renderer: &Renderer, frame: Option<&Frame>) {
        self.stats = LandmarkStats::default();
        let Some(frame) = frame else {
            self.site = None;
            return;
        };
        if self
            .site
            .as_ref()
            .is_some_and(|s| !Arc::ptr_eq(&s.asset.0, &frame.asset.0))
        {
            self.site = None;
        }
        let Some(params) = frame.params else {
            self.stats.resident_bytes = self.site.as_ref().map_or(0, Resident::bytes);
            return;
        };
        let pipeline = self.pipeline.get_or_insert_with(|| compile(renderer));
        let site = self
            .site
            .get_or_insert_with(|| Resident::new(&renderer.device, pipeline, frame.asset.clone()));
        let detail =
            site.asset.0.fine.is_some() && frame.error_px > if site.detailed { 2.5 } else { 3.0 };
        site.detailed = detail;
        let (level, buffer) = match &site.asset.0.fine {
            Some(fine) if detail => (fine, &mut site.fine),
            _ => (&site.asset.0.coarse, &mut site.coarse),
        };
        if buffer.is_none() {
            // The host's upload queue counts both geometry and uniform traffic.
            let storage = renderer.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("landmark instances"),
                size: level.data.len() as u64,
                usage: wgpu::BufferUsages::VERTEX
                    | wgpu::BufferUsages::INDEX
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            renderer.queue.write_buffer(&storage, 0, &level.data);
            *buffer = Some(storage);
            self.stats.upload_bytes = level.data.len() as u64;
        }
        if site.last != Some(params) {
            renderer.queue.write_buffer(
                &site.uniform,
                0,
                params.map(f32::to_le_bytes).as_flattened(),
            );
            site.last = Some(params);
            self.stats.upload_bytes = self.stats.upload_bytes.saturating_add(site.uniform.size());
        }
        self.stats.fine = detail;
        self.stats.draws = level.batches.len() as u32;
        self.stats.triangles = level.triangles;
        self.stats.resident_bytes = site.bytes();
    }
}

impl Resident {
    fn new(device: &wgpu::Device, pipeline: &wgpu::RenderPipeline, asset: Landmark) -> Self {
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("landmark placement and lighting"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("earth3d landmark"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        Self {
            asset,
            coarse: None,
            fine: None,
            uniform,
            group,
            last: None,
            detailed: false,
        }
    }

    fn bytes(&self) -> u64 {
        self.uniform.size()
            + self.coarse.as_ref().map_or(0, wgpu::Buffer::size)
            + self.fine.as_ref().map_or(0, wgpu::Buffer::size)
    }

    fn active(&self) -> Option<(&Level, &wgpu::Buffer)> {
        if self.detailed {
            Some((self.asset.0.fine.as_ref()?, self.fine.as_ref()?))
        } else {
            Some((&self.asset.0.coarse, self.coarse.as_ref()?))
        }
    }
}

pub(super) fn visible(world: &World) -> bool {
    world
        .resources
        .get::<State>()
        .is_some_and(|s| s.stats.draws > 0)
}

pub(super) fn draw<'a>(pass: &mut TrackedRenderPass<'a>, world: &'a World) {
    let Some(state) = world.resources.get::<State>() else {
        return;
    };
    let (Some(pipeline), Some(site)) = (&state.pipeline, &state.site) else {
        return;
    };
    let Some((level, buffer)) = site.active() else {
        return;
    };
    if state.stats.draws == 0 {
        return;
    }
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &site.group, &[]);
    for batch in &level.batches {
        for (slot, range) in batch.vertices.iter().enumerate() {
            pass.set_vertex_buffer(slot as u32, buffer.slice(range.clone()));
        }
        pass.set_index_buffer(
            buffer.slice(batch.indices.clone()),
            wgpu::IndexFormat::Uint32,
        );
        pass.draw_indexed(0..batch.count, 0, 0..batch.instances);
    }
}

fn layout() -> [Option<wgpu::VertexBufferLayout<'static>>; 6] {
    use wgpu::VertexStepMode::{Instance, Vertex};
    [
        wgpu::VertexBufferLayout {
            array_stride: 12,
            step_mode: Vertex,
            attributes: &const { wgpu::vertex_attr_array![0=>Float32x3] },
        },
        wgpu::VertexBufferLayout {
            array_stride: 12,
            step_mode: Vertex,
            attributes: &const { wgpu::vertex_attr_array![1=>Float32x3] },
        },
        wgpu::VertexBufferLayout {
            array_stride: 12,
            step_mode: Instance,
            attributes: &const { wgpu::vertex_attr_array![2=>Float32x3] },
        },
        wgpu::VertexBufferLayout {
            array_stride: 16,
            step_mode: Instance,
            attributes: &const { wgpu::vertex_attr_array![3=>Float32x4] },
        },
        wgpu::VertexBufferLayout {
            array_stride: 12,
            step_mode: Instance,
            attributes: &const { wgpu::vertex_attr_array![4=>Float32x3] },
        },
        wgpu::VertexBufferLayout {
            array_stride: 8,
            step_mode: Instance,
            attributes: &const { wgpu::vertex_attr_array![5=>Unorm8x4,6=>Unorm8x4] },
        },
    ]
    .map(Some)
}

fn compile(renderer: &Renderer) -> wgpu::RenderPipeline {
    let module = renderer
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("earth3d landmark"),
            source: wgpu::ShaderSource::Wgsl(include_str!("site.wgsl").into()),
        });
    let surface = &renderer.resources.surface;
    let msaa = renderer.settings.msaa;
    let count = if surface.is_multisampling_supported(msaa) {
        msaa.samples
    } else {
        1
    };
    renderer
        .device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("earth3d landmark"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex"),
                buffers: &layout(),
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragment"),
                targets: &[Some(surface.surface_format().into())],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            multisample: wgpu::MultisampleState {
                count,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: renderer.settings.depth_texture_format,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        })
}
