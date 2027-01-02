// Point and spot lights (lamps::PointLight): pos_range: x y z range, color:
// linear rgb and (w) how fast a spot's edge fades; cone: the way a spot
// shines and (w) the cosine of its edge (-2: a point light).
struct PointLight { pos_range: vec4<f32>, color: vec4<f32>, cone: vec4<f32> };
// sun_dir: xyz and (w) 1 for an editor's full-bright face shading;
// eye: the camera's position and (w) how many point lights there are;
// fog_color: rgb and (w) 1 with fog; fog_range: near, far, and the
// viewport's cut-y (z) with (w) 1 when it cuts (draw::View3d, editors only);
// clip: the camera's clip plane (mesh::Camera::clip), pixels with
// dot(vec4(world, 1), clip) below 0 left out (all zeros: none).
struct U3 {
    view_proj: mat4x4<f32>, sun_dir: vec4<f32>, sun_color: vec4<f32>, ambient: vec4<f32>,
    eye: vec4<f32>, fog_color: vec4<f32>, fog_range: vec4<f32>, clip: vec4<f32>, points: array<PointLight, 8>, more_points: array<PointLight, 56>,
    // The canvas size and game time, as `defshader` shaders read them.
    size: vec2<f32>, time: f32, _pad3: f32,
    // The sun's shadow maps (mesh::sun_shadow_views), sharpest first, tiles of
    // one texture. light_vp: world -> a map's clip space; sun_tile: (xy) where
    // its tile starts in uv, (z) the depth bias, (w) how far a point moves along
    // its normal before the lookup, in world units; shadow: (x) how many maps
    // (0: off), (y) a texel in a tile's uv, (z) the blur in texels, (w) how far from
    // the camera they reach; shadow2:
    // (xy) a tile's size in uv.
    light_vp: array<mat4x4<f32>, 4>, sun_tile: array<vec4<f32>, 4>, shadow: vec4<f32>, shadow2: vec4<f32>,
    // The camera's sky (mesh::Sky): inv_vp: clip space -> world; the
    // gradient's colours, with sky_top.w 1 when there is a sky, sky_horizon.w
    // 1 when fog fades into it, sky_bottom.w the `ambient: sky` strength
    // (0: the plain ambient); sky_info: (x) 1 with an image, (y) its mip
    // levels, (z) its turn around y in radians.
    inv_vp: mat4x4<f32>, sky_top: vec4<f32>, sky_horizon: vec4<f32>, sky_bottom: vec4<f32>, sky_info: vec4<f32>,
    // For shaders that read the opaque meshes' depth (shaders/depth-3d.wgsl):
    // depth_view: the viewport in target pixels (x, y, width, height);
    // depth_fwd: the way the camera looks and (w) its far distance.
    depth_view: vec4<f32>, depth_fwd: vec4<f32>,
    // The lights that reach each of the picture's 16 x 8 tiles (lamps::Lit),
    // two words of bits a tile, so two tiles a vec4.
    lamp_tiles: array<vec4<u32>, 64>,
    gi_org: array<vec4<f32>, 2>, gi_shift: array<vec4<f32>, 2>, gi_dim: vec4<f32>, gi_bounce: vec4<f32>, gi_mode: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: U3;
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var shadow_samp: sampler_comparison;
// The sky's image (equirectangular, mipmapped when it can be), repeating
// across.
@group(0) @binding(3) var sky_tex: texture_2d<f32>;
@group(0) @binding(4) var sky_samp: sampler;
@group(0) @binding(6) var gi_tex: texture_2d<f32>;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VOut { @builtin(position) pos: vec4<f32>, @location(0) normal: vec3<f32>, @location(1) color: vec4<f32>, @location(2) unlit: f32, @location(3) uv: vec2<f32>, @location(4) world: vec3<f32>, @location(5) xy: vec2<f32>, @location(6) clip: vec4<f32> };

// Where a clip position is on the canvas, in logical pixels (a shader's
// `xy`).
fn ys_xy(clip: vec4<f32>) -> vec2<f32> {
    let ndc = clip.xy / clip.w;
    return vec2<f32>((ndc.x * 0.5 + 0.5) * u.size.x, (0.5 - ndc.y * 0.5) * u.size.y);
}

// The sky's colour (linear) seen along the unit direction `d`: its image
// at mip `level`, else the gradient: horizon at y 0, top straight up,
// bottom straight down.
fn ys_sky(d: vec3<f32>, level: f32) -> vec3<f32> {
    if (u.sky_info.x > 0.5) {
        let c = cos(u.sky_info.z);
        let s = sin(u.sky_info.z);
        let r = vec3<f32>(c * d.x + s * d.z, d.y, c * d.z - s * d.x);
        // Straight ahead (-z) is the image's middle, +x to its right, up its top.
        let uv = vec2<f32>(atan2(r.x, -r.z) * 0.15915494 + 0.5, acos(clamp(r.y, -1.0, 1.0)) * 0.31830989);
        return textureSampleLevel(sky_tex, sky_samp, uv, level).rgb;
    }
    if (d.y >= 0.0) {
        return mix(u.sky_horizon.rgb, u.sky_top.rgb, sqrt(d.y));
    }
    return mix(u.sky_horizon.rgb, u.sky_bottom.rgb, sqrt(-d.y));
}

// A shader's `sky(dir blur)`: the sky's colour seen along `dir` (any
// length); an image's at `blur` 0 is sharp and at 1 as smooth as `ambient:
// sky` has it. Without a sky, the plain ambient light.
fn ys_sky_at(dir: vec3<f32>, blur: f32) -> vec3<f32> {
    if (u.sky_top.w < 0.5) { return u.ambient.rgb; }
    let d = dir / max(length(dir), 1e-6);
    return ys_sky(d, clamp(blur, 0.0, 1.0) * max(u.sky_info.y - 5.0, 0.0));
}
