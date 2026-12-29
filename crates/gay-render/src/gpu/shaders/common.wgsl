// cam_*: the camera of the 3D a post pass covers (`Gpu::post_cam`): view-
// projection, its inverse, its position and forward (w: its far distance).
// sun_dir on: that 3D's sun, fog and shadow maps as U3 has them (`post_sun::floats`),
// zeros unless a post reads them.
struct U { size: vec2<f32>, time: f32, _pad: f32, cam_vp: mat4x4<f32>, cam_inv: mat4x4<f32>, cam_pos: vec4<f32>, cam_fwd: vec4<f32>,
    sun_dir: vec4<f32>, sun_color: vec4<f32>, fog_color: vec4<f32>, fog_range: vec4<f32>,
    light_vp: array<mat4x4<f32>, 4>, sun_tile: array<vec4<f32>, 4>, shadow: vec4<f32>, shadow2: vec4<f32> };
@group(0) @binding(0) var<uniform> u: U;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) color: vec4<f32>, @location(2) xy: vec2<f32> };

// 2D lights (draw::Light2d): a: x y radius height, c: linear rgb, d: dir
// x y and the cone's two cosines, s: its group's first occluder edge, how
// many (0: no shadows), and the lamp's width (penumbra).
struct YsLight { a: vec4<f32>, c: vec4<f32>, d: vec4<f32>, s: vec4<f32> };
struct YsLights { l: array<YsLight, MAX_LIGHTS> };
@group(0) @binding(1) var<uniform> ys_lights: YsLights;
// The lights' shadow map (SHADOW_FS): row i is light i, column k the
// angle (k + 0.5) / SHADOW_W turns round from -pi, and each texel how far
// the light reaches that way before an occluder, over its radius (16 bits
// in red and green).
@group(0) @binding(2) var ys_shadow_map: texture_2d<f32>;

fn ys_reach(row: u32, col: i32) -> f32 {
    let w = i32(SHADOW_W);
    let t = textureLoad(ys_shadow_map, vec2<i32>(((col % w) + w) % w, i32(row)), 0);
    return (round(t.r * 255.0) * 256.0 + round(t.g * 255.0)) / 65535.0;
}

// How much of light `row` reaches the pixel `v` from it (`d` = |v|) past
// its group's occluders: 1 lit, 0 in shadow. A lamp with no width has hard
// edges, smoothed across one texel of angle; a wider one searches the
// angles its width covers for occluders nearer than the pixel, then blurs
// over the penumbra they leave at that distance.
fn ys_unshadowed(l: YsLight, row: u32, v: vec2<f32>, d: f32) -> f32 {
    if l.s.y < 0.5 {
        return 1.0;
    }
    let tau = 6.2831853;
    let per = f32(SHADOW_W) / tau;
    let r = d / l.a.z - 0.75 / l.a.z;
    let a = (atan2(v.y, v.x) + 3.14159265) * per - 0.5;
    let c0 = floor(a);
    if l.s.z <= 0.0 {
        let f = a - c0;
        let lit0 = select(0.0, 1.0, r <= ys_reach(row, i32(c0)));
        let lit1 = select(0.0, 1.0, r <= ys_reach(row, i32(c0) + 1));
        return mix(lit0, lit1, f);
    }
    let search = clamp(l.s.z / max(d, 1.0) * per, 1.0, 48.0);
    var near = 0.0;
    var hits = 0.0;
    for (var k = -4; k <= 4; k = k + 1) {
        let h = ys_reach(row, i32(round(a + f32(k) * search / 4.0)));
        if h < r {
            near = near + h;
            hits = hits + 1.0;
        }
    }
    if hits < 0.5 {
        return 1.0;
    }
    let hb = max(near / hits * l.a.z, 1.0);
    let spread = clamp(l.s.z * max(d - hb, 0.0) / (hb * max(d, 1.0)) * 0.5 * per, 1.0, 48.0);
    var lit = 0.0;
    for (var k = -4; k <= 4; k = k + 1) {
        lit = lit + select(0.0, 1.0, r <= ys_reach(row, i32(round(a + f32(k) * spread / 4.0))));
    }
    return lit / 9.0;
}
// A lit batch's normal map (draw::Batch::normal), laid out like `tex`.
// In a post pass, the 3D depth under each pixel instead (`Gpu::copy_depth`).
@group(3) @binding(0) var ys_ntex: texture_2d<f32>;
@group(3) @binding(1) var ys_nsamp: sampler;

// Post passes: the depth buffer's value at `uv` (0 near .. 1 far or
// nothing drawn), packed in r g b, and what it means through the camera.
fn ys_depth_raw(uv: vec2<f32>) -> f32 {
    let d = vec2<i32>(textureDimensions(ys_ntex));
    let p = clamp(vec2<i32>(floor(uv * vec2<f32>(d))), vec2<i32>(0, 0), d - vec2<i32>(1, 1));
    let t = textureLoad(ys_ntex, p, 0);
    return dot(round(t.rgb * 255.0), vec3<f32>(65536.0, 256.0, 1.0)) / 16777215.0;
}
// How many pixels wide and high it is: the picture the posts cover.
fn ys_depth_size() -> vec2<f32> {
    return vec2<f32>(textureDimensions(ys_ntex));
}
fn ys_world_at(uv: vec2<f32>) -> vec3<f32> {
    let c = u.cam_inv * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, ys_depth_raw(uv), 1.0);
    return c.xyz / c.w;
}
fn ys_depth(uv: vec2<f32>) -> f32 {
    if ys_depth_raw(uv) >= 1.0 {
        return u.cam_fwd.w;
    }
    return dot(ys_world_at(uv) - u.cam_pos.xyz, u.cam_fwd.xyz);
}
fn ys_screen_pos(p: vec3<f32>) -> vec3<f32> {
    let c = u.cam_vp * vec4<f32>(p, 1.0);
    let n = c.xy / c.w;
    return vec3<f32>((n.x + 1.0) * 0.5, (1.0 - n.y) * 0.5, dot(p - u.cam_pos.xyz, u.cam_fwd.xyz));
}

// The normal map's direction at `uv`, turned into canvas space (x right,
// y down, z out of the screen). The image's axes on screen come from how
// uv changes across the pixel, so rotated, flipped and scaled sprites turn
// their normals with them. The map is OpenGL style: green points up.
fn ys_normal(uv: vec2<f32>, xy: vec2<f32>) -> vec3<f32> {
    // Sprites are sRGB textures: undo the decode to get the stored bytes.
    let s = textureSample(ys_ntex, ys_nsamp, uv).xyz;
    let e = select(1.055 * pow(s, vec3<f32>(1.0 / 2.4)) - 0.055, s * 12.92, s <= vec3<f32>(0.0031308));
    let t = e * 2.0 - 1.0;
    let ux = dpdx(uv);
    let uy = dpdy(uv);
    let px = dpdx(xy);
    let py = dpdy(xy);
    let det = ux.x * uy.y - uy.x * ux.y;
    if abs(det) < 1e-12 {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    // Canvas pixels per step along u and along v.
    let du = (px * uy.y - py * ux.y) / det;
    let dv = (py * ux.x - px * uy.x) / det;
    let side = t.x * normalize(du) - t.y * normalize(dv);
    return normalize(vec3<f32>(side, max(t.z, 0.0)));
}

// A lit batch's colour times its group's ambient plus each of its lights
// (ys_params.ys_lit: 1, first light, how many, normal-mapped). Unlit
// batches as they are. With a normal map each light is also scaled by how
// much the surface faces it, from `height` above the canvas.
fn ys_light(c: vec4<f32>, xy: vec2<f32>, uv: vec2<f32>) -> vec4<f32> {
    let info = ys_params.ys_lit;
    if info.x < 0.5 {
        return c;
    }
    var sum = ys_params.ys_ambient.rgb;
    let first = u32(info.y);
    let n = u32(info.z);
    if info.w > 0.5 {
        let nrm = ys_normal(uv, xy);
        for (var i = 0u; i < n; i = i + 1u) {
            let l = ys_lights.l[min(first + i, MAX_LIGHTS - 1u)];
            let v = xy - l.a.xy;
            let d = length(v);
            let t = clamp(d / l.a.z, 0.0, 1.0);
            let fall = (1.0 - t * t) * (1.0 - t * t);
            let along = select(1.0, dot(v / max(d, 1e-6), l.d.xy), d > 1e-4);
            let cone = smoothstep(l.d.z, l.d.w, along);
            let to = vec3<f32>(-v, l.a.w);
            let face = max(dot(nrm, to / max(length(to), 1e-6)), 0.0);
            let lit = fall * cone * face;
            if lit > 0.0 {
                sum = sum + l.c.rgb * (lit * ys_unshadowed(l, min(first + i, MAX_LIGHTS - 1u), v, d));
            }
        }
        return vec4<f32>(c.rgb * sum, c.a);
    }
    for (var i = 0u; i < n; i = i + 1u) {
        let l = ys_lights.l[min(first + i, MAX_LIGHTS - 1u)];
        let v = xy - l.a.xy;
        let d = length(v);
        let t = clamp(d / l.a.z, 0.0, 1.0);
        let fall = (1.0 - t * t) * (1.0 - t * t);
        let along = select(1.0, dot(v / max(d, 1e-6), l.d.xy), d > 1e-4);
        let cone = smoothstep(l.d.z, l.d.w, along);
        let lit = fall * cone;
        if lit > 0.0 {
            sum = sum + l.c.rgb * (lit * ys_unshadowed(l, min(first + i, MAX_LIGHTS - 1u), v, d));
        }
    }
    return vec4<f32>(c.rgb * sum, c.a);
}

@vertex fn vs(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>) -> VOut {
    var o: VOut;
    o.pos = vec4<f32>(pos.x / u.size.x * 2.0 - 1.0, 1.0 - pos.y / u.size.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    o.color = color;
    o.xy = pos;
    return o;
}
