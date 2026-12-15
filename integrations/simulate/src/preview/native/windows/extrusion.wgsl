// Use the same quantization and projection as MapLibre's extrusion depth pass.
// v_ao.x is height above base, including the renderer's zoom interpolation.
@group(1) @binding(3) var<uniform> city: vec4<f32>;

struct Facade {
    @location(0) color: vec4<f32>,
    @location(1) ao: vec3<f32>,
    @location(2) @interpolate(flat) normal_code: vec4<f32>,
    @location(4) horizon: f32,
    @location(5) meters: vec3<f32>,
    @builtin(position) @invariant position: vec4<f32>,
};

fn wall(v: ColorVertexOutput, xy: vec2<i32>, mercator: vec4<f32>, edge: u32,
        code: f32, angle: f32, base: f32) -> Facade {
    let position = vec2<f32>(xy) * 0.25 + vec2<f32>(2048.0);
    let local = ((mercator.xy - city.xy) + position * mercator.zw) * city.z;
    let normal = vec3<f32>(cos(angle), sin(angle), select(1.0, 0.0, (edge & 3u) >= 2u));
    return Facade(v.v_color, v.v_ao, vec4<f32>(normal, code), v.horizon_distance,
                  vec3<f32>(local, base + v.v_ao.x), v.position);
}

@vertex
fn facade_vertex(
    @location(0) xy: vec2<i32>, @location(1) edge: u32,
    @location(2) mercator: vec4<f32>,
    @location(4) a: vec4<f32>, @location(5) b: vec4<f32>,
    @location(6) c: vec4<f32>, @location(7) d: vec4<f32>,
    @location(8) tint: vec4<f32>, @location(9) zoom: f32,
    @location(10) heights: vec2<u32>, @location(11) ao: vec2<f32>,
    @location(12) light: vec4<f32>, @location(13) paint: vec4<f32>,
    @location(14) sun: vec4<f32>, @location(15) translate: vec2<f32>,
) -> Facade {
    let v = shade_extrusion(xy, edge, mercator, a, b, c, d, vec4<f32>(tint.rgb, 1.0),
                            zoom, heights, light, paint, sun, translate, ao, 0.0);
    let angle = f32((edge >> 2u) & 0x3fffu) * (PROJECTION_TWO_PI / 16384.0);
    return wall(v, xy, mercator, edge, tint.a, angle, f32(bitcast<i32>(heights.x << 8u) >> 8u) / 16.0);
}

@vertex
fn compact_facade_vertex(
    @location(0) xy: vec2<i32>, @location(1) edge: u32,
    @location(2) mercator: vec4<f32>,
    @location(4) a: vec4<f32>, @location(5) b: vec4<f32>,
    @location(6) c: vec4<f32>, @location(7) d: vec4<f32>,
    @location(8) tint: vec4<f32>, @location(9) zoom: f32,
    @location(11) ao: vec2<f32>, @location(12) light: vec4<f32>,
    @location(13) paint: vec4<f32>, @location(14) sun: vec4<f32>,
    @location(15) translate: vec2<f32>,
) -> Facade {
    let v = shade_compact_extrusion(xy, edge, mercator, a, b, c, d, vec4<f32>(tint.rgb, 1.0),
                                    zoom, light, paint, sun, translate, ao, 0.0);
    let angle = f32((edge >> 2u) & 0x1ffu) * (PROJECTION_TWO_PI / 512.0);
    return wall(v, xy, mercator, edge, tint.a, angle, f32((edge >> 11u) & 0x3ffu) * 0.5);
}
