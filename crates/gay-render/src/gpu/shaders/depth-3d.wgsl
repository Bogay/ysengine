// A mesh shader's `depth`, `world-at` and `screen-pos`: what the opaque
// meshes drew, packed in r g b by the depth pack pass (`Gpu::copy_depth`).
// Every draw with a shader comes after the opaque meshes, so it sees them
// (and not the see-through ones); where nothing opaque is, it reads as far.
@group(0) @binding(5) var ys_ntex: texture_2d<f32>;

// The depth buffer's value (0 near .. 1 far or nothing drawn) at `uv`, the
// camera view's place in 0..1 (down and right from the top left).
fn ys_depth_raw(uv: vec2<f32>) -> f32 {
    let d = vec2<i32>(textureDimensions(ys_ntex));
    let p = clamp(vec2<i32>(floor(u.depth_view.xy + uv * u.depth_view.zw)), vec2<i32>(0, 0), d - vec2<i32>(1, 1));
    let t = textureLoad(ys_ntex, p, 0);
    return dot(round(t.rgb * 255.0), vec3<f32>(65536.0, 256.0, 1.0)) / 16777215.0;
}
// How many pixels wide and high the camera's view of it is.
fn ys_depth_size() -> vec2<f32> {
    return u.depth_view.zw;
}
fn ys_world_at(uv: vec2<f32>) -> vec3<f32> {
    let c = u.inv_vp * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, ys_depth_raw(uv), 1.0);
    return c.xyz / c.w;
}
fn ys_depth(uv: vec2<f32>) -> f32 {
    if ys_depth_raw(uv) >= 1.0 {
        return u.depth_fwd.w;
    }
    return dot(ys_world_at(uv) - u.eye.xyz, u.depth_fwd.xyz);
}
fn ys_screen_pos(p: vec3<f32>) -> vec3<f32> {
    let c = u.view_proj * vec4<f32>(p, 1.0);
    let n = c.xy / c.w;
    return vec3<f32>((n.x + 1.0) * 0.5, (1.0 - n.y) * 0.5, dot(p - u.eye.xyz, u.depth_fwd.xyz));
}
