@group(0) @binding(0) var depth: texture_2d<f32>;
// Sampled through a nearest sampler, not loaded: on WebGL2 a depth texture
// with no sampler bound is incomplete and reads 0.
@group(0) @binding(1) var near: sampler;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = p.xy / vec2<f32>(textureDimensions(depth));
    let z = clamp(textureSampleLevel(depth, near, uv, 0.0).r, 0.0, 1.0);
    let v = u32(round(z * 16777215.0));
    return vec4<f32>(f32((v >> 16u) & 255u), f32((v >> 8u) & 255u), f32(v & 255u), 255.0) / 255.0;
}
