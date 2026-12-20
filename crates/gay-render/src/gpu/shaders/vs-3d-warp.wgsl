@vertex fn vs(
    @location(0) pos: vec3<f32>, @location(1) normal: vec3<f32>, @location(2) color: vec4<f32>, @location(11) uv: vec2<f32>,
    @location(3) m0: vec4<f32>, @location(4) m1: vec4<f32>, @location(5) m2: vec4<f32>, @location(6) m3: vec4<f32>,
    @location(7) n0: vec4<f32>, @location(8) n1: vec4<f32>, @location(9) n2: vec4<f32>, @location(10) tint: vec4<f32>, @location(12) uv_rect: vec4<f32>, @location(13) smooth_normal: vec3<f32>,
) -> VOut {
    var o: VOut;
    let w0 = mat4x4<f32>(m0, m1, m2, m3) * vec4<f32>(pos, 1.0);
    o.normal = mat3x3<f32>(n0.xyz, n1.xyz, n2.xyz) * normal;
    o.color = color * tint;
    o.uv = uv_rect.xy + (uv + vec2<f32>(n1.w, n2.w)) * uv_rect.zw;
    // The vertex part sees its world normal (unit length), colour, uv and
    // smoothed (outline) normal.
    let wn = o.normal * inverseSqrt(max(dot(o.normal, o.normal), 1e-20));
    let sm = mat3x3<f32>(n0.xyz, n1.xyz, n2.xyz) * smooth_normal;
    let ws = sm * inverseSqrt(max(dot(sm, sm), 1e-20));
    o.world = ys_vertex(w0.xyz / w0.w, wn, o.color, o.uv, ws);
    o.pos = u.view_proj * vec4<f32>(o.world, 1.0);
    o.unlit = n0.w;
    o.clip = o.pos;
    o.xy = ys_xy(o.pos);
    return o;
}
