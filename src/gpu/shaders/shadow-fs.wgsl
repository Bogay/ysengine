struct YsLight { a: vec4<f32>, c: vec4<f32>, d: vec4<f32>, s: vec4<f32> };
struct YsLights { l: array<YsLight, MAX_LIGHTS> };
@group(0) @binding(0) var<uniform> ys_lights: YsLights;
@group(0) @binding(1) var ys_edges: texture_2d<f32>;

fn cross2(a: vec2<f32>, b: vec2<f32>) -> f32 { return a.x * b.y - a.y * b.x; }

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let l = ys_lights.l[min(u32(p.y), MAX_LIGHTS - 1u)];
    let ang = p.x / f32(SHADOW_W) * 6.2831853 - 3.14159265;
    let dir = vec2<f32>(cos(ang), sin(ang));
    let o = l.a.xy;
    let first = u32(l.s.x);
    let n = u32(l.s.y);
    var best = l.a.z;
    for (var i = 0u; i < n; i = i + 1u) {
        let k = first + i;
        let e = textureLoad(ys_edges, vec2<i32>(i32(k % EDGES_W), i32(k / EDGES_W)), 0);
        let ab = e.zw - e.xy;
        let ao = e.xy - o;
        // Only edges the light is behind (on their left) block it.
        if cross2(ab, -ao) <= 0.0 {
            continue;
        }
        let den = cross2(dir, ab);
        if abs(den) < 1e-6 {
            continue;
        }
        let t = cross2(ao, ab) / den;
        let s = cross2(ao, dir) / den;
        if t >= 0.0 && s >= 0.0 && s <= 1.0 {
            best = min(best, t);
        }
    }
    let q = u32(round(clamp(best / l.a.z, 0.0, 1.0) * 65535.0));
    return vec4<f32>(f32(q >> 8u) / 255.0, f32(q & 255u) / 255.0, 0.0, 1.0);
}
