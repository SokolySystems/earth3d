@fragment
fn facade_fragment(
    @location(0) color: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) gain: f32,
) -> Output {
    let r2 = dot(uv,uv);
    let halo = 0.29 * exp(-3.8*r2);
    let core = 0.71 * exp(-14.0*r2);
    return Output(vec4<f32>(color, (core + halo) * gain));
}
