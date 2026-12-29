// A shader's `sunlit-at(p)`: how much sun reaches the world point `p` (1 lit, 0 in
// shadow), one filtered look in the sharpest shadow map that has it; past the maps
// (`sun-range`), and with no shadows, 1. Unlike `sunlit` it has no surface to move
// off, so it is for points in the air.
fn ys_sunlit_at(world: vec3<f32>) -> f32 {
    let count = u32(u.shadow.x);
    for (var k = 0u; k < count; k = k + 1u) {
        let p = u.light_vp[k] * vec4<f32>(world, 1.0);
        let ndc = p.xyz / p.w;
        if (max(abs(ndc.x), abs(ndc.y)) >= 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0) { continue; }
        // Half a texel in, so the filter doesn't read the tile beside it.
        let inset = vec2<f32>(u.shadow.y * 0.5);
        let q = clamp(vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5), inset, 1.0 - inset);
        let tile = u.sun_tile[k];
        return textureSampleCompareLevel(shadow_map, shadow_samp, tile.xy + q * u.shadow2.xy, ndc.z - tile.z);
    }
    return 1.0;
}

// `fog-at(p)`: how much of the camera's fog covers the world point `p`, 0 (none) to
// 1 (all fog), as the meshes have it.
fn ys_fog_at(world: vec3<f32>) -> f32 {
    if (u.fog_color.w < 0.5) { return 0.0; }
    return clamp((distance(world, u.eye.xyz) - u.fog_range.x) / max(u.fog_range.y - u.fog_range.x, 1e-6), 0.0, 1.0);
}
