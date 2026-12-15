use super::{HostGpu, INSTANCE_BYTES, Key, Tiles, UNIFORM_BYTES};
use std::collections::BTreeMap;

pub(super) struct Pass {
    pipeline: wgpu::RenderPipeline,
    positions: wgpu::Buffer,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    uploaded: BTreeMap<Key, usize>,
    count: u32,
    last: Option<[[f32; 4]; 6]>,
}

impl Pass {
    pub(super) fn new(device: &wgpu::Device, format: wgpu::TextureFormat, capacity: usize) -> Self {
        let pipeline = compile(device, format);
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::COPY_DST | usage,
                mapped_at_creation: false,
            })
        };
        let positions = buffer(
            "OTW lamp positions",
            capacity as u64 * INSTANCE_BYTES,
            wgpu::BufferUsages::VERTEX,
        );
        let uniform = buffer(
            "OTW lamp camera",
            UNIFORM_BYTES,
            wgpu::BufferUsages::UNIFORM,
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("OTW lamp camera"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        Self {
            pipeline,
            positions,
            uniform,
            group,
            uploaded: BTreeMap::new(),
            count: 0,
            last: None,
        }
    }

    pub(super) fn upload(&mut self, queue: &wgpu::Queue, tiles: &Tiles) {
        if self.count as usize == tiles.capacity {
            return;
        }
        // Drain at most 64 KiB of new points per frame, including at sunset.
        let mut room = 4096;
        for (key, slot) in &tiles.cells {
            let Some(rows) = slot.get() else { continue };
            let start = self.uploaded.entry(*key).or_default();
            let Some(batch) = rows.get(*start..rows.len().min(*start + room)) else {
                continue;
            };
            if batch.is_empty() {
                continue;
            }
            queue.write_buffer(
                &self.positions,
                u64::from(self.count) * INSTANCE_BYTES,
                batch.as_flattened(),
            );
            self.count = self.count.saturating_add(batch.len() as u32);
            *start = start.saturating_add(batch.len());
            room -= batch.len();
            if room == 0 {
                break;
            }
        }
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
                label: Some("OTW street lights"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: None,
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.set_vertex_buffer(0, self.positions.slice(..));
            pass.draw(0..6, 0..self.count);
        }
        host.queue.submit([encoder.finish()]);
        self.count
    }
}

fn compile(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("OTW lamps"),
        source: wgpu::ShaderSource::Wgsl(include_str!("lights.wgsl").into()),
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
        label: Some("OTW street lights"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 16,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0=>Float32x4],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::COLOR,
            })],
        }),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        primitive: Default::default(),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}
