struct Camera {
    clip: mat4x4<f32>,
    air: vec4<f32>,
    eye: vec4<f32>,
}
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var visible: texture_depth_2d;

struct Wall {
    @builtin(position) p: vec4<f32>,
    @location(0) meters: vec3<f32>,
    @location(1) @interpolate(flat) normal: vec3<f32>,
    @location(2) @interpolate(flat) material: vec2<f32>,
}

fn endpoint(xy:u32) -> vec2<f32> {
    return vec2<f32>(f32(bitcast<i32>(xy<<16u)>>16u),f32(bitcast<i32>(xy)>>16u))*0.25;
}

@vertex
fn vertex(@builtin(vertex_index) i:u32,@location(0) edge:vec4<u32>) -> Wall {
    let a = endpoint(edge.x);
    let b = endpoint(edge.y);
    let base = bitcast<f32>(edge.z);
    let height = f32(edge.w & 65535u)*0.0625;
    let normal = normalize(vec3(a.y-b.y,b.x-a.x,0.));
    let uv = array(vec2(0.,0.),vec2(0.,1.),vec2(1.,1.),vec2(0.,0.),vec2(1.,1.),vec2(1.,0.))[i];
    let xy = mix(a,b,uv.x);
    let z = uv.y*height;
    var p = camera.clip * vec4(xy,base+z,1.);
    let nearest = max(abs((a+b)*0.5-camera.eye.xy)-abs(a-b)*0.5,vec2(0.));
    if dot(nearest,nearest)>camera.air.y*camera.air.y {p=vec4(0.,0.,-1.,1.);}
    return Wall(p,vec3(xy,z),normal,vec2(f32(edge.w>>16u),base));
}

@fragment
fn fragment(w:Wall) -> @location(0) vec4<f32> {
    let local = w.meters + vec3(0.,0.,w.material.y);
    let ray = local-camera.eye.xyz;
    let dist = max(length(ray),0.01);
    let z = textureLoad(visible,vec2<i32>(w.p.xy),0);
    // Reversed depth is A + B / clip.w. Convert the residual to metres
    // perpendicular to the facade, including on grazing and offset views.
    let dz = abs(z-w.p.z);
    let incidence = max(abs(dot(ray,w.normal))/dist,0.20);
    let error = dz*incidence/(camera.air.x*w.p.w*w.p.w);
    let gain = camera.air.z*exp(-camera.air.w*dist)*(1.-smoothstep(2000.,camera.air.y,dist));
    let light = windows(w.meters,w.normal,w.material.x,gain);
    if z<=0. || z>=1. || error>0.85 {discard;}
    return vec4(light*(1.-smoothstep(0.35,0.85,error)),0.);
}
