@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    return ys_finish3(i, i.color * textureSample(tex, samp, i.uv));
}
