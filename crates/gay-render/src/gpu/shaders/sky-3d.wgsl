// The camera's sky (mesh::Sky), drawn first in the 3D pass: one triangle
// over the viewport, each pixel the sky seen through it. After COMMON_3D.
struct SkyOut { @builtin(position) pos: vec4<f32>, @location(0) ndc: vec2<f32> };
@vertex fn vs_sky(@builtin(vertex_index) i: u32) -> SkyOut {
    let xy = vec2<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0);
    var o: SkyOut;
    o.pos = vec4<f32>(xy, 0.0, 1.0);
    o.ndc = xy;
    return o;
}
@fragment fn fs_sky(i: SkyOut) -> @location(0) vec4<f32> {
    // Two points on the pixel's ray (perspective or orthographic): the way it looks.
    let a = u.inv_vp * vec4<f32>(i.ndc, 0.0, 1.0);
    let b = u.inv_vp * vec4<f32>(i.ndc, 0.5, 1.0);
    let d = normalize(b.xyz / b.w - a.xyz / a.w);
    return vec4<f32>(ys_sky(d, 0.0), 1.0);
}
