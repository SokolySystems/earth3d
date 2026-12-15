@fragment
fn facade_fragment(
    @location(0) color: vec4<f32>, @location(1) ao: vec3<f32>,
    @location(2) @interpolate(flat) normal_code: vec4<f32>,
    @location(4) horizon: f32, @location(5) meters: vec3<f32>,
) -> Output {
    let base = apply_extrusion_ao(color, ao);
    var emission = vec3<f32>(0.0);
    if city.w > 0.0 {
        emission = windows(meters, normal_code.xyz, round(normal_code.w * 255.0), city.w);
    }
    if horizon < 0.0 { discard; }
    let peak = max(emission.r, max(emission.g, emission.b));
    let alpha = select(base.a, 1.0 - clamp(peak, 0.0, 1.0), city_mask);
    return Output(vec4<f32>(base.rgb + emission, alpha));
}
