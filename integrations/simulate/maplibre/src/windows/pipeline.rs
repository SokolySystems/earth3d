//! Use the renderer's own geometry layouts, projection and surface shading functions.
use super::*;
use maplibre::render::{
    resource::{RenderPipeline, TilePipeline, TilePipelineOptions},
    shaders::{
        CircleShader, ExtrusionPass, FillExtrusionCompactShader, FillExtrusionShader, MeshPass,
        MeshShader, Shader, ShaderLayerMetadata,
    },
};

pub(super) fn create(renderer: &Renderer, [x, y, scale]: [f32; 3]) -> Material {
    let device = &renderer.device;
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("earth3d facade origin and daylight"),
        size: 32,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let parameters = [x, y, scale, 0.0];
    renderer
        .queue
        .write_buffer(&uniform, 0, parameters.map(f32::to_le_bytes).as_flattened());
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("earth3d facade layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(32),
            },
            count: None,
        }],
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("earth3d facade uniforms"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 3,
            resource: uniform.as_entire_binding(),
        }],
    });

    Material {
        layout,
        pipelines: Default::default(),
        uniform,
        group,
        parameters,
        streets: 0.0,
    }
}

pub(super) fn compile(
    renderer: &Renderer,
    projection: &ProjectionGpuResources,
    layout: &wgpu::BindGroupLayout,
    kind: Surface,
    mask: bool,
) -> wgpu::RenderPipeline {
    let device = &renderer.device;
    let state = descriptor(renderer, kind, mask);
    let (vertex_code, fragment_code) = if kind == Surface::Mesh {
        (include_str!("wall.wgsl"), include_str!("mesh.wgsl"))
    } else if kind.lamp() {
        (include_str!("lamp.wgsl"), include_str!("halo.wgsl"))
    } else {
        (include_str!("extrusion.wgsl"), include_str!("vector.wgsl"))
    };
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("earth3d window bindings"),
        bind_group_layouts: &[Some(projection.as_ref()), Some(layout)],
        immediate_size: 0,
    });
    let module = |base: &str, extension: &str| {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("earth3d windows"),
            source: wgpu::ShaderSource::Wgsl(format!("{base}\n{extension}").into()),
        })
    };
    let vertex = module(state.vertex.source, vertex_code);
    let fragment = if kind.lamp() {
        module(state.fragment.source, fragment_code)
    } else {
        module(
            state.fragment.source,
            &format!(
                "const city_mask: bool = {mask};\n@group(1) @binding(3) var<uniform> city: vec4<f32>;\n{}\n{}",
                EMISSION_WGSL, fragment_code
            ),
        )
    };
    let buffers: Vec<_> = state
        .vertex
        .buffers
        .iter()
        .map(|b| {
            Some(wgpu::VertexBufferLayout {
                array_stride: b.array_stride,
                step_mode: b.step_mode,
                attributes: &b.attributes,
            })
        })
        .collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("earth3d windows"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &vertex,
            entry_point: Some(if kind == Surface::Compact {
                "compact_facade_vertex"
            } else {
                "facade_vertex"
            }),
            buffers: &buffers,
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &fragment,
            entry_point: Some("facade_fragment"),
            targets: &state.fragment.targets,
            compilation_options: Default::default(),
        }),
        primitive: state.primitive,
        depth_stencil: state.depth_stencil,
        multisample: state.multisample,
        multiview_mask: None,
        cache: None,
    })
}

// Lamp opacity modulates the fraction not already emitting, leaving the
// renderer's color blend intact. Opaque walls replace both channels.
pub(super) fn mask_blend(target: &mut wgpu::ColorTargetState, kind: Surface) {
    if kind.lamp() {
        target
            .blend
            .get_or_insert(wgpu::BlendState::ALPHA_BLENDING)
            .alpha = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
    } else {
        target.blend = None;
    }
}

fn configure_mask(targets: &mut [Option<wgpu::ColorTargetState>], kind: Surface) {
    for target in targets.iter_mut().flatten() {
        mask_blend(target, kind);
    }
}

fn descriptor(
    renderer: &Renderer,
    kind: Surface,
    mask: bool,
) -> maplibre::render::resource::RenderPipelineDescriptor {
    let surface = &renderer.resources.surface;
    let format = surface.surface_format();
    let (mut vertex, fragment) = match kind {
        Surface::Lamp | Surface::UniformLamp => {
            let shader = CircleShader { format };
            (shader.describe_vertex(), shader.describe_fragment())
        }
        Surface::Mesh => {
            let shader = MeshShader {
                format,
                pass: MeshPass::Opaque,
            };
            (
                shader.describe_vertex_for_globe(true),
                shader.describe_fragment_for_globe(true),
            )
        }
        Surface::Compact => {
            let shader = FillExtrusionCompactShader {
                format,
                pass: ExtrusionPass::Color,
            };
            (
                shader.describe_vertex_for_globe(true),
                shader.describe_fragment_for_globe(true),
            )
        }
        Surface::Uniform | Surface::Vector => {
            let shader = FillExtrusionShader {
                format,
                pass: ExtrusionPass::Color,
            };
            (
                shader.describe_vertex_for_globe(true),
                shader.describe_fragment_for_globe(true),
            )
        }
    };
    if matches!(kind, Surface::Uniform | Surface::UniformLamp)
        && let [_, _, layer, ..] = vertex.buffers.as_mut_slice()
    {
        layer.attributes.push(wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            shader_location: 8,
            offset: std::mem::offset_of!(ShaderLayerMetadata, uniform_color) as u64,
        });
        vertex.buffers.truncate(3);
    }
    let options = TilePipelineOptions {
        depth_stencil_enabled: true,
        update_stencil: false,
        debug_stencil: true,
        wireframe: false,
        multisampling: surface.is_multisampling_supported(renderer.settings.msaa),
        textured: false,
    };
    let mut state = TilePipeline::new(
        "earth3d windows".into(),
        renderer.settings,
        vertex,
        fragment,
        options,
    )
    .with_depth_write()
    .describe_render_pipeline();
    if mask {
        configure_mask(&mut state.fragment.targets, kind);
    }
    state.primitive.cull_mode = None;
    if let Some(depth) = &mut state.depth_stencil {
        configure_depth(depth, kind);
    }
    state
}

fn configure_depth(depth: &mut wgpu::DepthStencilState, kind: Surface) {
    depth.depth_compare = Some(wgpu::CompareFunction::GreaterEqual);
    depth.stencil = wgpu::StencilState::default();
    if kind.lamp() {
        depth.depth_write_enabled = Some(false);
    } else if kind != Surface::Mesh {
        // Keep MapLibre's depth prepass. The high stencil bit covers
        // overlapping extrusions once, leaving the tile mask untouched.
        depth.depth_write_enabled = Some(false);
        let mark = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::Equal,
            pass_op: wgpu::StencilOperation::Invert,
            ..Default::default()
        };
        depth.stencil = wgpu::StencilState {
            front: mark,
            back: mark,
            read_mask: 0x80,
            write_mask: 0x80,
        };
    }
}
