@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    let t = ys_params.p[1].xy;
    let c = textureSample(tex, samp, i.uv).rgb * 4.0 + textureSample(tex, samp, i.uv - t).rgb + textureSample(tex, samp, i.uv + t).rgb
        + textureSample(tex, samp, i.uv + vec2<f32>(t.x, -t.y)).rgb + textureSample(tex, samp, i.uv + vec2<f32>(-t.x, t.y)).rgb;
    return vec4<f32>(c / 8.0, 1.0);
}
