// Preserve the projected ground depth, including in the globe transition.
// A screen-space map marker resets it and would shine through buildings.
struct Lamp {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) radial: vec2<f32>,
    @location(2) visibility: f32,
};
struct LightParams { origin: vec4<f32>, street: f32 };
@group(1) @binding(3) var<uniform> lighting: LightParams;

@vertex
fn facade_vertex(
    @builtin(vertex_index) id: u32,
    @location(0) xy: vec2<i32>, @location(2) mercator: vec4<f32>,
    @location(4) a: vec4<f32>, @location(5) b: vec4<f32>,
    @location(6) c: vec4<f32>, @location(7) d: vec4<f32>,
    @location(8) tint: vec4<f32>, @location(10) extra: vec2<u32>,
    @location(11) width: f32, @location(12) height: f32,
) -> Lamp {
    let center = vec2<f32>(xy) * 0.25 + vec2<f32>(2048.0);
    let elevation = unpack2x16float(extra.y & 0xffffu).x;
    let fallback = select(0.0, elevation, elevation > -30000.0);
    // Only catalog-backed lamps replace the blur and radius pair.
    let pinned = unpack2x16float(extra.x);
    let ground = select(fallback, pinned.x, pinned.y == -1.0);
    let transform = mat4x4<f32>(a,b,c,d);
    let p = project_tile_position_3d(vec3<f32>(center, ground + 7.0), transform, mercator);
    let clip = p.clip_position;
    let corner = id % 4u;
    var uv = vec2<f32>(select(-1.0, 1.0, corner == 1u || corner == 2u),
                       select(-1.0, 1.0, corner >= 2u));
    let cell = (extra.y >> 16u) & 0x7fu;
    if cell > 0u {
        uv = vec2<f32>(f32((cell-1u)/8u),f32((cell-1u)%8u)) * (2.0/7.0) - 1.0;
    }
    let viewport = vec2<f32>(width, height);
    let delta = 3.0 / (lighting.origin.z * mercator.z);
    let east = project_tile_position_3d(vec3<f32>(center + vec2<f32>(delta,0.0), ground + 7.0), transform, mercator);
    let north = project_tile_position_3d(vec3<f32>(center + vec2<f32>(0.0,delta), ground + 7.0), transform, mercator);
    let screen = clip.xy / clip.w;
    let dx = viewport * (east.clip_position.xy / east.clip_position.w - screen);
    let dy = viewport * (north.clip_position.xy / north.clip_position.w - screen);
    let pixels = max(length(dx),length(dy)) * 0.5;
    let size = clamp(0.9 + 0.45*pixels, 1.05, 3.5);
    let gain = smoothstep(0.04,0.8,pixels) * lighting.street;
    let offset = uv * (2.0*size) / viewport;
    return Lamp(vec4<f32>(clip.xy + offset * clip.w, clip.zw),tint.rgb,uv,
                select(0.0,gain,p.horizon_distance >= 0.0));
}
