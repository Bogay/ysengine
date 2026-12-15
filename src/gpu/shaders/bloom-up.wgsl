@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    let h = ys_params.p[1].xy * (0.5 + ys_params.p[0].z);
    var c = textureSample(tex, samp, i.uv + vec2<f32>(-2.0 * h.x, 0.0)).rgb + textureSample(tex, samp, i.uv + vec2<f32>(2.0 * h.x, 0.0)).rgb
        + textureSample(tex, samp, i.uv + vec2<f32>(0.0, -2.0 * h.y)).rgb + textureSample(tex, samp, i.uv + vec2<f32>(0.0, 2.0 * h.y)).rgb;
    c = c + 2.0 * (textureSample(tex, samp, i.uv + h).rgb + textureSample(tex, samp, i.uv - h).rgb
        + textureSample(tex, samp, i.uv + vec2<f32>(h.x, -h.y)).rgb + textureSample(tex, samp, i.uv + vec2<f32>(-h.x, h.y)).rgb);
    return vec4<f32>(c / 12.0, 1.0);
}
