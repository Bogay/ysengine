@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(tex, samp, i.uv).rgb * ys_params.p[0].y, 1.0);
}
