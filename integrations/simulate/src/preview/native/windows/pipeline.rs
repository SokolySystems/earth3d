//! Use the renderer's own mesh layout, projection and surface shading functions.
use super::*;
use maplibre::render::{
    resource::{RenderPipeline, TilePipeline, TilePipelineOptions},
    shaders::{MeshPass, MeshShader},
};

pub(super) fn create(
    renderer: &Renderer,
    projection: &ProjectionGpuResources,
    [x, y, scale]: [f32; 3],
) -> Material {
    let device = &renderer.device;
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("earth3d facade origin and daylight"),
        size: 16,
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
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(16),
            },
            count: None,
        }],
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("earth3d facade uniforms"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform.as_entire_binding(),
        }],
    });
    let pipeline = compile(renderer, projection, &layout);
    Material {
        pipeline,
        uniform,
        group,
        parameters,
    }
}

fn compile(
    renderer: &Renderer,
    projection: &ProjectionGpuResources,
    layout: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let device = &renderer.device;
    let surface = &renderer.resources.surface;
    let shader = MeshShader {
        format: surface.surface_format(),
        pass: MeshPass::Opaque,
    };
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
        shader.describe_vertex_for_globe(true),
        shader.describe_fragment_for_globe(true),
        options,
    )
    .with_depth_write()
    .describe_render_pipeline();
    state.primitive.cull_mode = None;
    if let Some(depth) = &mut state.depth_stencil {
        depth.depth_compare = Some(wgpu::CompareFunction::GreaterEqual);
        depth.stencil = wgpu::StencilState::default();
    }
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
    let vertex = module(state.vertex.source, include_str!("wall.wgsl"));
    let fragment = module(state.fragment.source, include_str!("emission.wgsl"));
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
            entry_point: Some("facade_vertex"),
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
