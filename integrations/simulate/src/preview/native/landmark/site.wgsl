struct Frame {
    clip: mat4x4f,
    sun: vec4f,
    lights: vec4f,
}
@group(0) @binding(0) var<uniform> frame: Frame;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) surface: vec4f,
    @location(1) normal: vec3f,
    @location(2) glow: vec3f,
}

fn to_enu(q: vec4f, v: vec3f) -> vec3f {
    let r = v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v);
    return vec3f(r.x, -r.z, r.y);
}

@vertex
fn vertex(@location(0) p: vec3f, @location(1) n: vec3f,
    @location(2) t: vec3f, @location(3) q: vec4f, @location(4) s: vec3f,
    @location(5) color: vec4f, @location(6) emission: vec4f) -> Vertex {
    let point = to_enu(q, p * s) + vec3f(t.x, -t.z, t.y);
    return Vertex(frame.clip * vec4f(point, 1.0), color, normalize(to_enu(q, n / s)), emission.rgb);
}

@fragment
fn fragment(v: Vertex, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    if !front && v.surface.a == 0.0 { discard; }
    let normal = normalize(select(-v.normal, v.normal, front));
    let direct = max(0.0, dot(normal, frame.sun.xyz));
    let shade = mix(0.015, 0.35 + 0.65 * direct, frame.sun.w);
    return vec4f(v.surface.rgb * shade + frame.lights.x * v.glow, 1.0);
}
