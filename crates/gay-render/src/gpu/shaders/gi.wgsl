// TRIAL: indirect light in two nested grids of points, traced through the sun's shadow maps.
@group(1) @binding(0) var gi_raw: texture_2d<f32>;
struct GiOut { @builtin(position) pos: vec4<f32> };
@vertex fn vs_gi(@builtin(vertex_index) i: u32) -> GiOut {
    return GiOut(vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0));
}
fn gi_hash(p: vec3<f32>) -> f32 {
    var q = fract(p * 0.1031);
    q = q + dot(q, q.zyx + 31.32);
    return fract((q.x + q.y) * q.z);
}
fn gi_behind(p: vec3<f32>) -> bool { return ys_sunlit_at(p) < 0.5; }
fn gi_axis(f: i32) -> vec3<f32> {
    let s = select(1.0, -1.0, f % 2 == 1);
    if (f < 2) { return vec3<f32>(s, 0.0, 0.0); }
    if (f < 4) { return vec3<f32>(0.0, s, 0.0); }
    return vec3<f32>(0.0, 0.0, s);
}
// Last frame's light on a surface at p facing n (the grid has moved by gi_shift since).
fn gi_old(l: i32, p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    if (u.gi_shift[l].w > 0.5) { return ys_ambient_at(n); }
    let g = ys_gi_level(l, p + u.gi_shift[l].xyz * u.gi_org[l].w, n);
    return select(ys_ambient_at(n), g.rgb / max(g.a, 1e-4), g.a > 0.02);
}
fn gi_lamps(p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    var s = vec3<f32>(0.0);
    let count = min(u32(u.eye.w), 64u);
    for (var k = 0u; k < count; k = k + 1u) { s = s + ys_lamp(ys_point(k), p, n); }
    return s;
}
const UP: vec3<f32> = vec3<f32>(0.0, 1.0, 0.0);
// rgb: the light that comes from d; a: 0 when the way goes through the back of a surface.
fn gi_ray(l: i32, p: vec3<f32>, d: vec3<f32>, j: f32) -> vec4<f32> {
    let s = u.gi_org[l].w;
    let sunward = -u.sun_dir.xyz;
    var t = 0.0;
    var dt = s * 0.3;
    var was = gi_behind(p);
    var q0 = p;
    for (var i = 0; i < 16; i = i + 1) {
        let q = p + d * (t + dt * (0.4 + 0.6 * j));
        t = t + dt;
        let now = gi_behind(q);
        if (now != was) {
            let gap = max(dt * 1.3, 0.35);
            if (now) {
                if (!gi_behind(q + sunward * gap)) {
                    let lit = u.sun_color.rgb * max(sunward.y, 0.3) + gi_old(l, q0, UP) + gi_lamps(q, UP);
                    return vec4<f32>(u.gi_bounce.rgb * lit, 1.0);
                }
            } else if (!gi_behind(q0 + sunward * gap)) {
                return vec4<f32>(u.gi_bounce.rgb * gi_old(l, p, -UP) * 0.6, 0.0);
            }
        }
        was = now;
        q0 = q;
        dt = dt * 1.22;
    }
    if (d.y < -0.05) {
        let q = p + d * min(s / -d.y, 6.0 * s);
        return vec4<f32>(u.gi_bounce.rgb * (gi_old(l, q, UP) + gi_lamps(q, UP)), 1.0);
    }
    return vec4<f32>(ys_ambient_at(d), 1.0);
}
@fragment fn fs_gi(i: GiOut) -> @location(0) vec4<f32> {
    let at = vec2<i32>(i.pos.xy);
    let n = vec3<i32>(u.gi_dim.xyz);
    let l = at.y / (n.z * 6);
    let f = (at.y / n.z) % 6;
    let id = vec3<i32>(at.x % n.x, at.x / n.x, at.y % n.z);
    let p = u.gi_org[l].xyz + vec3<f32>(id) * u.gi_org[l].w;
    let old = id + vec3<i32>(u.gi_shift[l].xyz);
    let fresh = u.gi_shift[l].w > 0.5 || any(old < vec3<i32>(0)) || any(old >= n);
    // The grid's place in the world picks the order of the ways, so it stays while the grid moves.
    let h = gi_hash(floor(p / u.gi_org[l].w + 0.5) + f32(f) * 17.0);
    let k = u.gi_dim.w;
    let r = fract(vec2<f32>(h + k * 0.7548777, h * 7.3 + k * 0.5698403));
    let ax = gi_axis(f);
    let a = r.x * 6.2831853;
    let z = r.y * 2.0 - 1.0;
    let c = sqrt(max(1.0 - z * z, 0.0));
    let d = normalize(ax * 1.001 + vec3<f32>(c * cos(a), z, c * sin(a)));
    let got = gi_ray(l, p, d, fract(h * 3.7 + k * 0.618));
    if (fresh) {
        if (u.gi_shift[l].w > 0.5) { return got; }
        let g = gi_old(l, p, ax);
        return vec4<f32>(g, 1.0);
    }
    let was = textureLoad(gi_raw, vec2<i32>(old.y * n.x + old.x, (l * 6 + f) * n.z + old.z), 0);
    // gi_bounce.w: how much a new look counts.
    return mix(was, got, max(u.gi_bounce.w, 1.0 / (k + 1.0)));
}
// The light as the meshes read it: times how far the point is out in the open (not in the ground or a wall).
@fragment fn fs_gi_out(i: GiOut) -> @location(0) vec4<f32> {
    let at = vec2<i32>(i.pos.xy);
    let n = vec3<i32>(u.gi_dim.xyz);
    let l = at.y / (n.z * 6);
    let z = at.y % n.z;
    let base = l * 6 * n.z + z;
    var open = 0.0;
    for (var f = 0; f < 6; f = f + 1) {
        if (f == 2 || f == 3) { continue; }
        open = open + textureLoad(gi_raw, vec2<i32>(at.x, base + f * n.z), 0).a;
    }
    let w = clamp((open * 0.25 - 0.12) / 0.2, 0.001, 1.0);
    return vec4<f32>(textureLoad(gi_raw, at, 0).rgb * w, w);
}
