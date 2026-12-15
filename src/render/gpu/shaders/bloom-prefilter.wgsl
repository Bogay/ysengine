@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    let o = ys_params.p[1].xy * 0.5;
    let c = (textureSample(tex, samp, i.uv - o).rgb + textureSample(tex, samp, i.uv + o).rgb
        + textureSample(tex, samp, i.uv + vec2<f32>(o.x, -o.y)).rgb + textureSample(tex, samp, i.uv + vec2<f32>(-o.x, o.y)).rgb) * 0.25;
    let th = ys_params.p[0].x;
    let knee = max(th * 0.5, 0.0001);
    let br = max(c.r, max(c.g, c.b));
    let soft = clamp(br - th + knee, 0.0, 2.0 * knee);
    let w = max(soft * soft / (4.0 * knee), br - th) / max(br, 0.0001);
    return vec4<f32>(c * w, 1.0);
}
