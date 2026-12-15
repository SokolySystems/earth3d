struct Air {
    fog: vec4<f32>,
    slopes: vec4<f32>,
    clip: vec4<f32>,
    up: vec4<f32>,
    rain: vec4<f32>,
};
@group(0) @binding(0) var<uniform> air: Air;

@group(0) @binding(1) var scene: texture_depth_2d;

@vertex
fn vertex(@builtin(vertex_index) id: u32) -> @builtin(position) vec4<f32> {
    let corners = array<vec2<f32>,3>(vec2(-1.,-1.),vec2(3.,-1.),vec2(-1.,3.));
    return vec4(corners[id],0.,1.);
}

fn noise(cell: vec2<f32>) -> vec2<f32> {
    var p = fract(cell.xyx * vec3(0.1031,0.1030,0.0973));
    p += dot(p, p.yzx + 33.33);
    return fract((p.xx + p.yz) * p.zy);
}

// Advect tilted streaks using the host simulation clock, including when paused.
fn rain(p:vec2<f32>,distance:f32) -> f32 {
    if air.rain.y <= 0. {return 0.;}
    let tilt = clamp(air.rain.z/12.,-1.5,1.5);
    let speed = clamp(280. - air.rain.w*12.,60.,900.);
    let x = (p.x - tilt*p.y)/14.;
    let column = noise(vec2(floor(x),7.));
    let pos = vec2(x,(p.y-speed*(0.8+0.4*column.x)*air.rain.x)/36.+column.y);
    let seed = noise(floor(pos));
    let drop = (fract(pos)-mix(vec2(0.2),vec2(0.8),seed))*vec2(14.,36.);
    let alpha = (1.-smoothstep(0.1,0.9,abs(drop.x)))*(1.-smoothstep(1.,6.,abs(drop.y)));
    return select(0.,alpha*0.26,noise(floor(pos)+17.).x < min(0.85,0.018*air.rain.y) && distance>2.+seed.x*12.);
}

@fragment
fn fragment(@builtin(position) pixel:vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pixel.xy/vec2<f32>(textureDimensions(scene));
    let ray = vec3(mix(-air.slopes.x,air.slopes.y,uv.x),mix(air.slopes.z,-air.slopes.w,uv.y),1.);
    // Finite reverse-Z projection. Off-axis pixels have a longer optical path.
    let z = textureLoad(scene,vec2<i32>(pixel.xy),0);
    let forward = 1./mix(1./air.clip.y,1./air.clip.x,z);
    let distance = min(forward*length(ray),28000.);
    let altitude = max(0.,air.up.w + 0.5 * distance * dot(air.up.xyz,normalize(ray)));
    let density = 0.25+0.75*exp(-altitude/1400.);
    let optical = distance*air.fog.w*density + min(distance,1800.)*0.0065*air.clip.z;
    let fog = min(0.96,1.-exp(-optical));
    let drops = rain(pixel.xy,distance);
    let alpha = mix(fog,1.,drops);
    let tint = mix(air.fog.rgb*fog,vec3(0.2+0.55*air.clip.w),drops);
    return vec4(tint/max(alpha,0.00001),alpha);
}
