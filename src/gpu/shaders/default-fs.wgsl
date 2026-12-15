struct YsParams { p: array<vec4<f32>, 14>, ys_ambient: vec4<f32>, ys_lit: vec4<f32> };
@group(2) @binding(0) var<uniform> ys_params: YsParams;
@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    return ys_light(textureSample(tex, samp, i.uv) * i.color, i.xy, i.uv);
}
