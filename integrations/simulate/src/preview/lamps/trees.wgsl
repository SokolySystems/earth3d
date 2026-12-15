// The same physical ENU frame and reversed Z as the resolved terrain.
struct Camera {
    clip: mat4x4<f32>,
    sun_extinction: vec4<f32>,
    eye_half_height: vec4<f32>,
}
@group(0) @binding(0) var<uniform> camera: Camera;

struct Tree {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) local: vec4<f32>,
}

fn ring(side: u32, sides: f32, turn: f32) -> vec2<f32> {
    let a = f32(side) * (6.2831853 / sides) + turn;
    return vec2(cos(a),sin(a));
}

// Six crown sectors with four triangles each, then four trunk quads.
// Every instance needs just east, north, up and the measured or inferred radius.
@vertex
fn vertex(@builtin(vertex_index) i:u32, @location(0) point:vec4<f32>) -> Tree {
    let m = camera.clip;
    let p = m * vec4(point.xyz,1.);
    let r = point.w;
    let distance = max(length(point.xyz - camera.eye_half_height.xyz),1.);
    let focal = length(vec3(m[0].y,m[1].y,m[2].y))*camera.eye_half_height.w;
    let pixels = r*focal / distance;
    let transmittance = exp(-camera.sun_extinction.w*distance);
    if pixels < 0.45 || transmittance < 0.025 || p.w < -6.*r ||
        any(abs(p.xy) > vec2(abs(p.w)+6.*r*max(length(m[0].xyz),length(m[2].xyz)))) {
        return Tree(vec4(0.,0.,-1.,1.),vec3(0.),vec4(0.));
    }
    let seed = fract(dot(point.xy,vec2(0.1897,0.1321)));
    let turn = 6.2831853*seed;
    let scale = 0.89+0.22*fract(seed*23.);
    var pos:vec3<f32>;
    var normal:vec3<f32>;
    var albedo:vec3<f32>;
    if i<72u {
        let sector = i/12u;
        let k = i%12u;
        let h = array(0u,1u,1u, 1u,1u,2u, 1u,2u,2u, 2u,2u,3u)[k];
        let b = array(0u,1u,0u, 0u,1u,0u, 1u,1u,0u, 0u,1u,0u)[k];
        let radial = ring(sector+b,6.,turn);
        let z = array(0.86,1.5,2.39,3.07)[h];
        let width = array(0.,0.99,0.8,0.)[h];
        let slope = array(-1.,-0.29,0.48,1.)[h];
        let variation = 0.82+0.18*fract(17.*seed+f32((sector+b)%6u)*0.381+0.54*f32(h));
        pos = vec3(radial*width*variation, z*scale);
        normal = normalize(vec3(radial*width,slope));
        let tint = mix(vec3(0.038,0.115,0.047),vec3(0.157,0.205,0.054),seed);
        albedo = tint*(0.55+0.21*f32(h));
    } else {
        let k = (i-72u)%6u;
        let b = array(0u,1u,0u,1u,1u,0u)[k];
        let radial = ring((i-72u)/6u+b,4.,turn);
        let z = array(-0.22,-0.22,1.48,-0.22,1.48,1.48)[k];
        pos = vec3(radial*0.076,z);
        normal = vec3(radial,0.);
        albedo = vec3(0.082,0.053,0.031);
    }
    let sun = camera.sun_extinction.xyz;
    let day = smoothstep(-0.11,0.19,sun.z);
    let diffuse = max(0.,dot(sun,normal));
    let light = 0.023+day*(0.38+0.79*diffuse);
    let haze = mix(vec3(0.003,0.005,0.012),vec3(0.56,0.64,0.72),day);
    let rgb = mix(haze,albedo*light,transmittance);
    let texture_strength = select(0.,transmittance*smoothstep(2.,8.,pixels),i<72u);
    return Tree(m * vec4(point.xyz+pos*r,1.),rgb,vec4(pos+seed,texture_strength));
}

@fragment
fn fragment(v:Tree) -> @location(0) vec4<f32> {
    // Keep the foliage fixed to the crown as the camera moves.
    let q = fract(floor(v.local.xyz*7.)*vec3(0.2031,0.11369,0.27173));
    let n = q + dot(q,q.yzx+19.);
    let grain = fract((n.x+n.y)*n.z)-0.5;
    return vec4(v.color*(1.+0.42*grain*v.local.w),1.);
}

// A short, soft projection onto the tangent plane. Depth testing suppresses
// overlays on nearer facades. No shadow map or additional depth writes.
struct Shadow {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv_opacity: vec3<f32>,
}

@vertex
fn shadow_vertex(@builtin(vertex_index) i:u32,@location(0) point:vec4<f32>) -> Shadow {
    let sun = camera.sun_extinction.xyz;
    let uv = array(vec2(-1.,-1.),vec2(1.,-1.),vec2(1.,1.),
                   vec2(-1.,-1.),vec2(1.,1.),vec2(-1.,1.))[i];
    let distance = max(length(point.xyz - camera.eye_half_height.xyz),1.);
    let transmittance = exp(-camera.sun_extinction.w*distance);
    let r = point.w;
    let offset = (uv*1.28 - sun.xy*1.55/max(sun.z,0.62))*r;
    let alpha = 0.47*smoothstep(0.,0.38,sun.z)*transmittance*(1.-smoothstep(650.,1300.,distance));
    let pos = point.xyz + vec3(offset,0.38);
    return Shadow(camera.clip * vec4(pos,1.),vec3(uv,alpha));
}

@fragment
fn shadow_fragment(v:Shadow) -> @location(0) vec4<f32> {
    let d = dot(v.uv_opacity.xy,v.uv_opacity.xy);
    return vec4(0.014,0.019,0.031,v.uv_opacity.z*(1.-smoothstep(0.12,1.,d)));
}
