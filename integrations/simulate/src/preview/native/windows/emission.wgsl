// Compiled alongside MapLibre's mesh lighting function.
@group(1) @binding(0) var<uniform> city: vec4<f32>;

fn random_cell(cell: vec2<f32>, seed: f32) -> f32 {
    var p = fract(vec3<f32>(cell, seed) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yzx + 33.33);
    return fract((p.x + p.y) * p.z);
}

fn windows(meters: vec3<f32>, normal: vec3<f32>, code: f32) -> vec3<f32> {
    // window_v1 reserves opaque alpha for unannotated walls and roofs.
    let emissive = code >= 1.0 && code <= 240.0;
    let material = clamp(code - 1.0, 0.0, 239.0);
    let family = u32(material / 60.0);
    let profile = u32(material) / 12u % 5u;
    let seed = f32(u32(material) % 12u);
    let floor_m = array(2.7, 3.0, 3.3, 3.6, 4.2)[profile];
    let width_m = array(3.1, 2.4, 3.6, 3.0)[family];
    let occupancy = array(0.36, 0.26, 0.15, 0.23)[family];
    let glazing = array(0.25, 0.37, 0.20, 0.28)[family];
    let cool_fraction = array(0.08, 0.68, 0.19, 0.4)[family];
    let along = select(meters.x, meters.y, abs(normal.x) > abs(normal.y));
    let uv = vec2<f32>(along / width_m + seed * 0.23, meters.z / floor_m);
    let pixel = max(fwidth(uv), vec2<f32>(0.001));
    let d = abs(fract(uv) - 0.5);
    let edge = vec2<f32>(glazing,0.26);
    let mask = 1.0 - smoothstep(edge - 0.5*pixel, edge + 0.5*pixel, d);
    let cell = floor(uv);
    let roll = random_cell(cell,seed);
    let occupied = 1.0 - step(occupancy, roll);
    let warm = vec3<f32>(0.84,0.51,0.24);
    let cool = vec3<f32>(0.42,0.59,0.76);
    let tint = mix(warm,cool,step(1.0-cool_fraction,random_cell(cell,seed+1.75)));
    let lit = tint * mask.x * mask.y * occupied * (0.56 + 1.5 * roll);
    // Fade to integrated radiance once a pixel spans multiple windows.
    let footprint = max(pixel.x,pixel.y);
    let average = mix(warm,cool,cool_fraction) * glazing * occupancy * (0.23 + seed * 0.034);
    let wall = 1.0 - smoothstep(0.12,0.4,abs(normal.z));
    let light = mix(lit,average,smoothstep(0.38,1.1,footprint));
    return select(vec3<f32>(0.0), light * wall * city.w, emissive);
}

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
        emission = windows(meters,normal,round(color.a*255.0));
    }
    if horizon < 0.0 { discard; }
    return Output(vec4<f32>(base.rgb + emission,base.a));
}
