struct Camera {
    clip: mat4x4<f32>,
    air: vec4<f32>,
    eye: vec4<f32>,
}
@group(0) @binding(0) var<uniform> camera: Camera;

struct Lamp {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec3<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) i:u32, @location(0) point:vec4<f32>) -> Lamp {
    let corners = array(vec2(-1.,-1.),vec2(1.,-1.),vec2(1.,1.),
                        vec2(-1.,-1.),vec2(1.,1.),vec2(-1.,1.));
    let uv = corners[i];
    let p = camera.clip * vec4(point.xyz,1.);
    let range_m = max(length(point.xyz-camera.eye.xyz),1.);
    let pitch = 3.*length(vec3(camera.clip[0].y,camera.clip[1].y,camera.clip[2].y))/camera.air.y/range_m;
    let size = clamp(1.+pitch*0.45,1.25,3.5);
    let warmth = mix(vec3(1.,0.45,0.16),vec3(1.,0.78,0.46),point.w);
    // Unresolved lamps have a minimum footprint. Reduce their energy with
    // distance so a dense horizon cannot overwhelm closer runway fixtures.
    let power = 1.0/(1.0+range_m*range_m/4000000.);
    let gain = camera.air.z*exp(-camera.air.w*range_m)*smoothstep(0.04,0.8,pitch)*power;
    return Lamp(vec4(p.xy + uv*size*camera.air.xy*p.w,p.zw),uv,warmth*gain);
}

@fragment
fn fragment(v:Lamp) -> @location(0) vec4<f32> {
    let d = dot(v.uv,v.uv);
    return vec4(v.color*(0.29*exp(-3.8*d)+0.71*exp(-14.*d)),0.);
}
