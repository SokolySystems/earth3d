// Compiled alongside MapLibre's projection and mesh vertex functions.
@group(1) @binding(0) var<uniform> city: vec4<f32>;

struct Wall {
    @location(0) @interpolate(flat) color: vec4<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) @interpolate(flat) sun: vec4<f32>,
    @location(3) @interpolate(flat) light: vec3<f32>,
    @location(4) horizon: f32,
    @location(5) meters: vec3<f32>,
    @builtin(position) @invariant position: vec4<f32>,
};

@vertex
fn facade_vertex(
    @location(0) xy: vec2<f32>, @location(1) height: f32,
    @location(2) mercator: vec4<f32>, @location(3) oct: vec2<f32>,
    @location(4) a: vec4<f32>, @location(5) b: vec4<f32>,
    @location(6) c: vec4<f32>, @location(7) d: vec4<f32>,
    @location(8) tint: vec4<f32>, @location(12) light: vec4<f32>,
    @location(13) paint: vec4<f32>, @location(14) sun: vec4<f32>,
    @location(15) translate: vec2<f32>,
) -> Wall {
    let p = project_tile_position_3d(vec3<f32>(xy + translate, height), mat4x4<f32>(a,b,c,d), mercator);
    let local = ((mercator.xy - city.xy) + xy * mercator.zw) * city.z;
    return Wall(tint, decode_octahedral_normal(oct), vec4<f32>(sun.xyz,paint.z),
                light.rgb, p.horizon_distance, vec3<f32>(local,height), p.clip_position);
}
