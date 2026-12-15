@fragment
fn facade_fragment(
    @builtin(front_facing) front: bool,
    @location(0) @interpolate(flat) color: vec4<f32>, @location(1) normal: vec3<f32>,
    @location(2) @interpolate(flat) sun: vec4<f32>,
    @location(3) @interpolate(flat) light: vec3<f32>,
    @location(4) horizon: f32, @location(5) meters: vec3<f32>,
) -> Output {
    let base = shade_mesh_fragment(vec4<f32>(color.rgb, 1.0),normal,sun,light,front);
    var emission = vec3<f32>(0.0);
    if city.w > 0.0 {
        emission = windows(meters,normal,round(color.a*255.0),city.w);
    }
    if horizon < 0.0 { discard; }
    let peak = max(emission.r, max(emission.g, emission.b));
    let alpha = select(base.a, 1.0 - clamp(peak, 0.0, 1.0), city_mask);
    return Output(vec4<f32>(base.rgb + emission, alpha));
}
