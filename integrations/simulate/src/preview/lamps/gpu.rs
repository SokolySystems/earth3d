use super::{HostGpu, INSTANCE_BYTES, Key, Kind, StreetUploadBudget, Tiles, UNIFORM_BYTES};
use std::collections::BTreeMap;

pub(super) struct Pass {
    kind: Kind,
    pipeline: wgpu::RenderPipeline,
    positions: wgpu::Buffer,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    shade: Option<(wgpu::RenderPipeline, wgpu::BindGroup)>,
    uploaded: BTreeMap<Key, usize>,
    count: u32,
    last: Option<[[f32; 4]; 6]>,
}

impl Pass {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        tiles: &Tiles,
        depth: &wgpu::TextureView,
        prepared: Option<wgpu::RenderPipeline>,
    ) -> Self {
        let capacity = tiles.capacity;
        let pipeline = prepared.unwrap_or_else(|| compile(device, format, tiles.kind, false));
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::COPY_DST | usage,
                mapped_at_creation: false,
            })
        };
        let positions = buffer(
            "OTW instance positions",
            capacity as u64 * INSTANCE_BYTES,
            wgpu::BufferUsages::VERTEX,
        );
        let uniform = buffer(
            "OTW instance camera",
            UNIFORM_BYTES,
            wgpu::BufferUsages::UNIFORM,
        );
        let bind = |pipeline: &wgpu::RenderPipeline| {
            let mut entries = vec![wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }];
            if tiles.kind == Kind::Windows {
                entries.push(wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth),
                });
            }
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("OTW instance camera"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            })
        };
        let group = bind(&pipeline);
        let shade = (tiles.kind == Kind::Trees).then(|| {
            let shade = compile(device, format, tiles.kind, true);
            let bindings = bind(&shade);
            (shade, bindings)
        });
        Self {
            shade,
            kind: tiles.kind,
            pipeline,
            positions,
            uniform,
            group,
            uploaded: BTreeMap::new(),
            count: 0,
            last: None,
        }
    }

    pub(super) fn upload(
        &mut self,
        queue: &wgpu::Queue,
        tiles: &Tiles,
        budget: &mut StreetUploadBudget,
    ) -> u32 {
        if self.count as usize == tiles.capacity || budget.exhausted() {
            return 0;
        }
        let before = self.count;
        'tiles: for (key, slot) in &tiles.cells {
            let Some(rows) = slot.get() else { continue };
            let start = self.uploaded.entry(*key).or_default();
            while *start < rows.len() {
                let Some(batch) = rows.get(*start..).and_then(|pending| budget.admit(pending))
                else {
                    break 'tiles;
                };
                queue.write_buffer(
                    &self.positions,
                    u64::from(self.count) * INSTANCE_BYTES,
                    batch.as_flattened(),
                );
                self.count = self.count.saturating_add(batch.len() as u32);
                *start = start.saturating_add(batch.len());
            }
        }
        self.count - before
    }

    pub(super) fn render(
        &mut self,
        host: &HostGpu,
        target: &wgpu::Texture,
        depth: &wgpu::TextureView,
        [a, b, c, d]: [[f32; 4]; 4],
        params: [f32; 4],
        camera: [f32; 4],
    ) -> u32 {
        if self.count == 0 {
            return 0;
        }
        let values = [a, b, c, d, params, camera];
        if self.last != Some(values) {
            let data = values.map(|row| row.map(f32::to_le_bytes));
            host.queue
                .write_buffer(&self.uniform, 0, data.as_flattened().as_flattened());
            self.last = Some(values);
        }
        let view = target.create_view(&Default::default());
        let mut encoder = host.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(self.kind.name()),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: (self.kind != Kind::Windows).then_some(
                    wgpu::RenderPassDepthStencilAttachment {
                        view: depth,
                        depth_ops: (self.kind == Kind::Trees).then_some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    },
                ),
                ..Default::default()
            });
            pass.set_vertex_buffer(0, self.positions.slice(..));
            if let Some((shade, group)) = &self.shade
                && params[2] > 0.
            {
                pass.set_pipeline(shade);
                pass.set_bind_group(0, group, &[]);
                pass.draw(0..6, 0..self.count);
            }
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            let vertices = if self.kind == Kind::Trees { 96 } else { 6 };
            pass.draw(0..vertices, 0..self.count);
        }
        host.queue.submit([encoder.finish()]);
        self.count
    }
}

pub(super) fn compile(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    kind: Kind,
    shade: bool,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(kind.name()),
        source: wgpu::ShaderSource::Wgsl(
            match kind {
                Kind::Lamps => include_str!("lights.wgsl"),
                Kind::Trees => include_str!("trees.wgsl"),
                Kind::Windows => concat!(
                    include_str!("../native/windows/emission.wgsl"),
                    "\n",
                    include_str!("walls.wgsl")
                ),
            }
            .into(),
        ),
    });
    let blend = wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::OneMinusDst,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent::REPLACE,
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(kind.name()),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some(if shade { "shadow_vertex" } else { "vertex" }),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 16,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: if kind == Kind::Windows {
                    &wgpu::vertex_attr_array![0=>Uint32x4]
                } else {
                    &wgpu::vertex_attr_array![0=>Float32x4]
                },
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(if shade { "shadow_fragment" } else { "fragment" }),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: if shade {
                    Some(wgpu::BlendState::ALPHA_BLENDING)
                } else {
                    (kind != Kind::Trees).then_some(blend)
                },
                write_mask: wgpu::ColorWrites::COLOR,
            })],
        }),
        depth_stencil: (kind != Kind::Windows).then_some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(kind == Kind::Trees && !shade),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: (kind == Kind::Windows).then_some(wgpu::Face::Back),
            ..Default::default()
        },
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}
