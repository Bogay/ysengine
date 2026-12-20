@vertex fn vs(
    @location(0) pos: vec3<f32>, @location(1) normal: vec3<f32>, @location(2) color: vec4<f32>, @location(11) uv: vec2<f32>,
    @location(3) m0: vec4<f32>, @location(4) m1: vec4<f32>, @location(5) m2: vec4<f32>, @location(6) m3: vec4<f32>,
    @location(7) n0: vec4<f32>, @location(8) n1: vec4<f32>, @location(9) n2: vec4<f32>, @location(10) tint: vec4<f32>, @location(12) uv_rect: vec4<f32>, @location(13) smooth_normal: vec3<f32>,
) -> VOut {
    var o: VOut;
    // (view_proj * model) * pos, as before point lights and fog: the same
    // pixels for scenes without them.
    o.pos = u.view_proj * mat4x4<f32>(m0, m1, m2, m3) * vec4<f32>(pos, 1.0);
    let world = mat4x4<f32>(m0, m1, m2, m3) * vec4<f32>(pos, 1.0);
    o.world = world.xyz / world.w;
    o.normal = mat3x3<f32>(n0.xyz, n1.xyz, n2.xyz) * normal;
    o.color = color * tint;
    o.unlit = n0.w;
    // `offset` moves the uvs before the region places them; `repeat` is
    // the sampler's address mode.
    o.uv = uv_rect.xy + (uv + vec2<f32>(n1.w, n2.w)) * uv_rect.zw;
    // Where on the canvas, in logical pixels (a shader's `xy`): ys_xy
    // divides the clip position per pixel, since dividing it here and
    // interpolating the result bends across a surface seen at an angle.
    o.clip = o.pos;
    o.xy = ys_xy(o.pos);
    return o;
}
