//! Share immutable geometry across placements in the slot's depth and lighting pass.
use super::{
    BufferId, Frame, LandmarkSet, LandmarkStats, Params, Renderer, Stream, World, schedule::Plan,
};
use maplibre::render::tracked_pass::TrackedRenderPass;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Default)]
pub(super) struct State {
    sites: LandmarkSet,
    placements: BTreeMap<usize, Resident>,
    buffers: BTreeMap<BufferId, wgpu::Buffer>,
    pipeline: Option<wgpu::RenderPipeline>,
    pub(super) stats: LandmarkStats,
}

struct Uniform {
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    last: Option<Params>,
}

#[derive(Default)]
struct Resident {
    eyes: [Option<Uniform>; 2],
    detailed: bool,
    active: bool,
}

impl State {
    pub(super) fn prepare(&mut self, renderer: &Renderer, frame: &Frame) {
        self.stats = LandmarkStats::default();
        if !Arc::ptr_eq(&self.sites.0, &frame.sites.0) {
            self.placements.clear();
            self.buffers.clear();
            self.sites = frame.sites.clone();
        }
        if self.sites.0.is_empty() {
            return;
        }
        let plan = Plan::build(
            frame,
            |index| {
                let resident = self.placements.get(&index)?;
                Some((
                    resident
                        .eyes
                        .each_ref()
                        .map(|e| e.as_ref().and_then(|u| u.last)),
                    resident.detailed,
                ))
            },
            |id| self.buffers.contains_key(&id),
        );
        self.trim(&plan, frame.budget.resident_bytes);
        self.stats.deferred_sites = frame.visible.len() - plan.active.len();
        self.stats.drawn_sites = plan.active.len();
        self.stats.triangles = plan.cost.triangles;
        self.stats.draws = plan.cost.draws;
        for (index, pick) in plan.active {
            let pipeline = self.pipeline.get_or_insert_with(|| compile(renderer));
            let site = self.placements.entry(index).or_default();
            site.detailed = pick.fine;
            site.active = true;
            self.stats.fine_sites = self.stats.fine_sites.saturating_add(usize::from(pick.fine));
            for stream in pick.level.streams() {
                self.buffers.entry(stream.id).or_insert_with(|| {
                    self.stats.upload_bytes = self
                        .stats
                        .upload_bytes
                        .saturating_add(stream.data.len() as u64);
                    upload(renderer, stream)
                });
            }
            for (entry, params) in site.eyes.iter_mut().zip(pick.candidate.params) {
                let Some(params) = params else { continue };
                let eye = entry.get_or_insert_with(|| Uniform::new(&renderer.device, pipeline));
                if eye.last != Some(params) {
                    renderer.queue.write_buffer(
                        &eye.uniform,
                        0,
                        params.map(f32::to_le_bytes).as_flattened(),
                    );
                    eye.last = Some(params);
                    self.stats.upload_bytes =
                        self.stats.upload_bytes.saturating_add(eye.uniform.size());
                }
            }
        }
        for (id, stream) in plan.staged {
            self.buffers.entry(id).or_insert_with(|| {
                self.stats.staged_bytes = self
                    .stats
                    .staged_bytes
                    .saturating_add(stream.data.len() as u64);
                upload(renderer, stream)
            });
        }
        self.measure();
        debug_assert_eq!(self.stats.upload_bytes, plan.cost.upload_bytes);
        debug_assert!(self.stats.resident_bytes <= frame.budget.resident_bytes);
    }

    fn measure(&mut self) {
        self.stats.upload_bytes = self
            .stats
            .upload_bytes
            .saturating_add(self.stats.staged_bytes);
        self.stats.fine = self.stats.fine_sites > 0;
        self.stats.geometry_buffers = self
            .buffers
            .keys()
            .filter(|id| matches!(id, BufferId::Geometry(_)))
            .count();
        self.stats.palette_buffers = self.buffers.len() - self.stats.geometry_buffers;
        self.stats.resident_bytes = self.buffers.values().map(wgpu::Buffer::size).sum::<u64>()
            + self.placements.values().map(Resident::bytes).sum::<u64>();
    }

    fn trim(&mut self, plan: &Plan<'_>, limit: u64) {
        // Reserve the full incoming frame before retaining inactive levels, so
        // a budget reduction never needs a temporary overshoot to refine.
        let mut spare = limit - plan.cost.resident_bytes;
        let mut retain = |size| {
            if size > spare {
                return false;
            }
            spare -= size;
            true
        };
        self.buffers.retain(|id, buffer| {
            plan.references.contains_key(id)
                || plan.staged.contains_key(id)
                || retain(buffer.size())
        });
        self.placements.retain(|id, site| {
            site.active = false;
            if let Some(pick) = plan.active.get(id) {
                for (entry, params) in site.eyes.iter_mut().zip(&pick.candidate.params) {
                    if params.is_none() {
                        *entry = None;
                    }
                }
                true
            } else {
                retain(site.bytes())
            }
        });
    }
}

fn upload(renderer: &Renderer, level: &Stream) -> wgpu::Buffer {
    let storage = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("landmark instances"),
        size: level.data.len() as u64,
        usage: wgpu::BufferUsages::VERTEX
            | wgpu::BufferUsages::INDEX
            | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    renderer.queue.write_buffer(&storage, 0, &level.data);
    storage
}

impl Resident {
    fn bytes(&self) -> u64 {
        self.eyes.iter().flatten().map(|u| u.uniform.size()).sum()
    }
}

impl Uniform {
    fn new(device: &wgpu::Device, pipeline: &wgpu::RenderPipeline) -> Self {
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
            uniform,
            group,
            last: None,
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
    let Some(pipeline) = &state.pipeline else {
        return;
    };
    if state.stats.draws == 0 {
        return;
    }
    pass.set_pipeline(pipeline);
    let eye = super::super::stereo::eye_index(world);
    for (&index, site) in &state.placements {
        if !site.active {
            continue;
        }
        let Some(Some(view)) = site.eyes.get(eye) else {
            continue;
        };
        let Some(asset) = state.sites.0.get(index) else {
            continue;
        };
        let level = if site.detailed {
            asset.0.fine.as_ref().unwrap_or(&asset.0.coarse)
        } else {
            &asset.0.coarse
        };
        let (Some(buffer), Some(palette)) = (
            state.buffers.get(&level.geometry.id),
            state.buffers.get(&level.palette.id),
        ) else {
            continue;
        };
        pass.set_bind_group(0, &view.group, &[]);
        for batch in &level.batches {
            for (slot, range) in batch.vertices.iter().enumerate() {
                let source = if slot == 5 { palette } else { buffer };
                pass.set_vertex_buffer(slot as u32, source.slice(range.clone()));
            }
            pass.set_index_buffer(
                buffer.slice(batch.indices.clone()),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..batch.count, 0, 0..batch.instances);
        }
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
