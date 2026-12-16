fn random_cell(cell: vec2<f32>, seed: f32) -> f32 {
    var p = fract(vec3<f32>(cell, seed) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yzx + 33.33);
    return fract((p.x + p.y) * p.z);
}

// Keep whole rooms distinguishable once panes collapse. Filter across
// adjoining rooms only where the pixel footprint crosses a boundary.
fn rooms(q: vec2<f32>, span: vec2<f32>, seed: f32, cool_fraction: f32,
         warm: vec3<f32>, cool: vec3<f32>) -> vec3<f32> {
    let cell = floor(q);
    let v = vec4<f32>(
        random_cell(cell,seed),
        random_cell(cell+vec2(1.0,0.0),seed),
        random_cell(cell+vec2(0.0,1.0),seed),
        random_cell(cell+vec2(1.0,1.0),seed)
    );
    // Using the conditional quantile keeps both palettes at unit mean
    // brightness without a second hash per room. Fractions are in (0,1).
    let cold = v < vec4<f32>(cool_fraction);
    let u = select((v - cool_fraction) / (1.0 - cool_fraction), v / cool_fraction, cold);
    let power = 0.04 + 2.88 * u * u;
    let w = clamp((fract(q) - 0.5) / span + 0.5, vec2(0.0), vec2(1.0));
    let weights = vec4(1.0 - w.x,w.x,1.0 - w.x,w.x) * vec4(1.0 - w.y,1.0 - w.y,w.y,w.y);
    let blue = dot(select(vec4(0.0),power,cold),weights);
    return warm * (dot(power,weights) - blue) + cool * blue;
}

fn windows(meters: vec3<f32>, normal: vec3<f32>, code: f32, gain: f32) -> vec3<f32> {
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
    let wall = 1.0 - smoothstep(0.12,0.4,abs(normal.z));
    // Derivatives must precede material-dependent exits.
    if !emissive || wall <= 0.0 || gain <= 0.0 {
        return vec3<f32>(0.0);
    }
    let warm = vec3<f32>(0.84,0.51,0.24);
    let cool = vec3<f32>(0.42,0.59,0.76);
    let edge = vec2<f32>(glazing,0.26);
    let duty = 2.0 * edge;
    // Lit cells have a uniform roll in [0, occupancy). Preserve their mean
    // energy as individual panes become smaller than a pixel.
    let scale = vec2(0.25,0.5);
    let span = pixel * scale;
    let footprint = max(span.x,span.y);
    var tint_mean = mix(warm,cool,cool_fraction);
    if max(pixel.x,pixel.y) > 0.38 && footprint < 1.0 {
        let local = rooms(uv * scale + seed, span, seed, cool_fraction, warm, cool);
        tint_mean = mix(local,tint_mean,smoothstep(0.5,1.0,footprint));
    }
    let filtered = tint_mean * occupancy * (0.56 + 0.75 * occupancy);
    if min(pixel.x,pixel.y) >= 1.0 {
        return filtered * duty.x * duty.y * wall * gain;
    }
    // At grazing angles columns can collapse while storeys are still
    // distinct. Integrate each axis independently to retain those gaps.
    let blend = smoothstep(vec2<f32>(0.38),vec2<f32>(1.0),pixel);
    let d = abs(fract(uv) - 0.5);
    let mask = 1.0 - smoothstep(edge - 0.5*pixel, edge + 0.5*pixel, d);
    let coverage = mix(mask,duty,blend);
    let cell = floor(uv);
    let roll = random_cell(cell,seed);
    let occupied = 1.0 - step(occupancy, roll);
    let tint = mix(warm,cool,step(1.0-cool_fraction,random_cell(cell,seed+1.75)));
    let lit = tint * occupied * (0.56 + 1.5 * roll);
    let light = mix(lit,filtered,max(blend.x,blend.y));
    return light * coverage.x * coverage.y * wall * gain;
}
