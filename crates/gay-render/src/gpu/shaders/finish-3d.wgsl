// How much sun reaches a point (1: all, 0: in shadow): 3 x 3 looks into the
// shadow map, each filtered by the sampler, `shadow.z` texels apart; fading
// to none at the map's edge.
fn ys_sunlit(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if (u.shadow.x < 0.5) { return 1.0; }
    let p = u.light_vp * vec4<f32>(world + n * u.shadow2.x, 1.0);
    let ndc = p.xyz / p.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let edge = max(abs(ndc.x), abs(ndc.y));
    if (edge >= 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0) { return 1.0; }
    let d = ndc.z - u.shadow.w;
    let step = u.shadow.y * max(u.shadow.z, 0.0) * 0.5;
    var sum = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            sum = sum + textureSampleCompareLevel(shadow_map, shadow_samp, uv + vec2<f32>(f32(x), f32(y)) * step, d);
        }
    }
    return mix(sum / 9.0, 1.0, smoothstep(0.85, 1.0, edge));
}

// The ambient light on a surface facing `n`: the light3d's `ambient`, or
// with `ambient: sky` the sky's colour that way, blurred (an image's mip
// level 16 x 8 or so).
fn ys_ambient_at(n: vec3<f32>) -> vec3<f32> {
    if (u.sky_bottom.w > 0.0) {
        return ys_sky(n, max(u.sky_info.y - 5.0, 0.0)) * u.sky_bottom.w;
    }
    return u.ambient.rgb;
}

// Light, cut out and fog the surface colour `c` (vertex colour times tint
// times texture, or what a shader made of them).
fn ys_finish3(i: VOut, c: vec4<f32>) -> vec4<f32> {
    // An editor's cut-y: nothing above it. Off, no pixel changes.
    if (u.fog_range.w > 0.5 && i.world.y > u.fog_range.z) { discard; }
    // The camera's clip plane: only its front side.
    if (dot(vec4<f32>(i.world, 1.0), u.clip) < 0.0) { discard; }
    let n = normalize(i.normal);
    let facing = max(dot(n, -u.sun_dir.xyz), 0.0);
    var lit = ys_ambient_at(n) + u.sun_color.rgb * facing * select(1.0, ys_sunlit(i.world, n), facing > 0.0);
    if (u.sun_dir.w > 0.5) {
        // An editor's full bright (draw::View3d): a grey for each way a face
        // turns (up lightest, then x, z, down), so a box's sides differ, and
        // lighter higher up, so a box's top stands out from the floor.
        let s = n * n;
        let face = s.x * 0.55 + s.z * 0.38 + s.y * select(0.3, 0.88, n.y > 0.0);
        lit = vec3<f32>(face * clamp(0.75 + 0.15 * i.world.y, 0.5, 1.0));
    }
    // Point lights: (1 - d / range)^2, times how much the surface faces it.
    let count = u32(u.eye.w);
    for (var k = 0u; k < count; k = k + 1u) {
        let p = u.points[k];
        let to = p.pos_range.xyz - i.world;
        let d = length(to);
        let fall = max(1.0 - d / p.pos_range.w, 0.0);
        lit = lit + p.color.rgb * (fall * fall * max(dot(n, to / max(d, 1e-6)), 0.0));
    }
    // `unlit` carries the draw's flags: 1 unlit, plus 2 for `fog: false`.
    let no_fog = i.unlit > 1.5;
    let light = mix(lit, vec3<f32>(1.0), select(i.unlit, i.unlit - 2.0, no_fog));
    // Cut out clear texels so they leave the depth buffer alone.
    if (c.a < 0.01) { discard; }
    var rgb = c.rgb * light;
    // Fog by distance from the camera, over lit and unlit alike.
    if (u.fog_color.w > 0.5 && !no_fog) {
        let f = clamp((distance(i.world, u.eye.xyz) - u.fog_range.x) / (u.fog_range.y - u.fog_range.x), 0.0, 1.0);
        // Into the sky behind the pixel, when the fog takes its colour.
        var fog = u.fog_color.rgb;
        if (u.sky_horizon.w > 0.5) {
            fog = ys_sky(normalize(i.world - u.eye.xyz), 0.0);
        }
        rgb = mix(rgb, fog, f);
    }
    return vec4<f32>(rgb, c.a);
}
