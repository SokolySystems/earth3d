//! Compare the production window function at fixed orthographic footprints.
//! Linear UNORM keeps tone mapping, weather and geometry out of this measurement.
use super::{HostGpu, host};

const SIDE: u32 = 512;
const WIDTH: u32 = SIDE * 9;
const HEIGHT: u32 = SIDE * 4;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const PROBE: &str = r#"
@vertex fn vertex(@builtin(vertex_index) i:u32)->@builtin(position) vec4<f32> {
    let xy = array(vec2(-1.,-1.),vec2(3.,-1.),vec2(-1.,3.))[i];
    return vec4(xy,0.,1.);
}

@fragment fn fragment(@builtin(position) p:vec4<f32>)->@location(0) vec4<f32> {
    let family = u32(p.y / 512.);
    let band = u32(p.x / 512.);
    let xy = p.xy % 512.;
    let width = array(3.1,2.4,3.6,3.)[family];
    let step_uv = array(vec2(.125), vec2(8.), vec2(2.,.125),
        vec2(.125,2.), vec2(.125), vec2(.125), vec2(.125), vec2(8.), vec2(1.2))[band];
    let cell = xy * step_uv;
    let meters = vec3(cell.x * width,0.,cell.y * 3.3);
    let normal = select(vec3(0.,1.,0.),vec3(0.,0.,1.),band==4u);
    let missing = select(0.,255.,xy.x >= 256.);
    let code = select(f32(25u+family*60u),missing,band==5u);
    let gain = select(1.,0.,band==6u);
    let radiance = windows(meters,normal,code+select(0.,11.,band==7u),gain);
    return vec4(radiance,1.);
}
"#;

fn pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("facade footprint"),
        source: wgpu::ShaderSource::Wgsl([earth3d_maplibre::EMISSION_WGSL, PROBE].concat().into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("facade footprint"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(FORMAT.into())],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn probe_blocking(gpu: &HostGpu) -> Vec<u8> {
    let pipe = pipeline(&gpu.device);
    let image = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("facade radiance"),
        size: wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("linear radiance"),
        size: u64::from(WIDTH * HEIGHT * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let view = image.create_view(&Default::default());
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipe);
        pass.draw(0..3, 0..1);
    }
    encoder.copy_texture_to_buffer(
        image.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(WIDTH * 4),
                rows_per_image: None,
            },
        },
        image.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    staging
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |status| tx.send(status).unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    rx.recv().unwrap().unwrap();
    staging.slice(..).get_mapped_range().unwrap().to_vec()
}

#[test]
#[ignore = "requires a GPU"]
fn window_energy_is_stable_for_distant_and_grazing_walls() {
    let pixels = probe_blocking(&host());
    let mut maximum = [0u64; 4];
    let mut sums = [[0u64; 9]; 4];
    let mut dark = [[0u32; 9]; 4];
    for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let row = i / WIDTH as usize / SIDE as usize;
        let col = (i % WIDTH as usize) / SIDE as usize;
        let rgb = pixel[..3].iter().map(|&v| u64::from(v)).sum::<u64>();
        sums[row][col] = sums[row][col].saturating_add(rgb);
        if col == 8 {
            maximum[row] = maximum[row].max(rgb);
        }
        if rgb == 0 {
            dark[row][col] = dark[row][col].wrapping_add(1);
        }
    }
    if let Some(out) = std::env::var_os("SIMULATE_VISUAL_OUT_DIR") {
        let report = serde_json::json!({"sums":sums,"dark":dark,"room_peak":maximum});
        std::fs::write(
            std::path::PathBuf::from(out).join("facade.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
    }
    for (family, band) in sums.iter().enumerate() {
        let near = band[0];
        assert!(near > 0);
        assert_eq!(
            band[4..7],
            [0, 0, 0],
            "roof, missing annotation and daylight"
        );
        for sample in [1, 2, 3, 7, 8] {
            // Thousands of resolved cells approximate the occupancy distribution.
            assert!(
                near.abs_diff(band[sample]) * 100 < near * 16,
                "family {family} band {sample}: {sums:?}"
            );
        }
        assert_eq!(
            band[1], band[7],
            "unresolved occupancy must not depend on seed"
        );
        assert!(
            maximum[family] * u64::from(SIDE * SIDE) > band[8] * 2,
            "room contrast"
        );
        for axis in [2, 3] {
            assert!(
                dark[family][axis] > 0,
                "keep the resolved gaps on axis {axis}"
            );
        }
    }
}
