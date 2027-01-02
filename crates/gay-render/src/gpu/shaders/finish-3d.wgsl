// Where a point is in the sun's shadow map `k`: clip x and y, depth, and how
// near the map's edge (0 the middle, 1 the edge; 2 outside).
fn ys_sun_at(k: u32, world: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    let p = u.light_vp[k] * vec4<f32>(world + n * u.sun_tile[k].w, 1.0);
    let ndc = p.xyz / p.w;
    let edge = max(abs(ndc.x), abs(ndc.y));
    if (edge >= 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0) { return vec4<f32>(ndc, 2.0); }
    return vec4<f32>(ndc, edge);
}

// How much sun map `k` lets through at a place in it (`ys_sun_at`): 3 x 3
// looks, each filtered by the sampler, `shadow.z` texels apart.
fn ys_sun_look(k: u32, at: vec4<f32>) -> f32 {
    let uv = vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5);
    let tile = u.sun_tile[k];
    let d = at.z - tile.z;
    let step = u.shadow.y * max(u.shadow.z, 0.0) * 0.5;
    // Half a texel in, so the filter doesn't read the tile beside it.
    let inset = vec2<f32>(u.shadow.y * 0.5);
    var sum = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let q = clamp(uv + vec2<f32>(f32(x), f32(y)) * step, inset, 1.0 - inset);
            sum = sum + textureSampleCompareLevel(shadow_map, shadow_samp, tile.xy + q * u.shadow2.xy, d);
        }
    }
    return sum / 9.0;
}

// How much sun reaches a point (1: all, 0: in shadow), from the sharpest
// shadow map that has it. Near that map's edge it blends into the next map,
// and at the last one's edge to none.
fn ys_sunlit(world: vec3<f32>, n: vec3<f32>) -> f32 {
    let count = u32(u.shadow.x);
    for (var k = 0u; k < count; k = k + 1u) {
        let at = ys_sun_at(k, world, n);
        if (at.w >= 1.0) { continue; }
        let look = ys_sun_look(k, at);
        let fade = smoothstep(0.85, 1.0, at.w);
        if (k + 1u == count) { return mix(look, 1.0, fade); }
        if (fade <= 0.0) { return look; }
        let next = ys_sun_at(k + 1u, world, n);
        // The next map may not reach back this near: this one is all there is.
        if (next.w >= 1.0) { return look; }
        return mix(look, ys_sun_look(k + 1u, next), fade);
    }
    return 1.0;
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

// TRIAL. Grid l's light on a surface at p facing n, times its weight (a).
fn ys_gi_level(l: i32, p: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    let m = u.gi_dim.xyz;
    let g = clamp((p - u.gi_org[l].xyz) / u.gi_org[l].w, vec3<f32>(0.0), m - 1.001);
    let y0 = floor(g.y);
    let fy = g.y - y0;
    let size = vec2<f32>(m.x * m.y, m.z * 12.0);
    let n2 = n * n;
    let faces = vec3<f32>(select(0.0, 1.0, n.x < 0.0), select(2.0, 3.0, n.y < 0.0), select(4.0, 5.0, n.z < 0.0));
    var s = vec4<f32>(0.0);
    for (var a = 0; a < 3; a = a + 1) {
        if (n2[a] < 0.004) { continue; }
        let v = (f32(l * 6) + faces[a]) * m.z + g.z + 0.5;
        let c0 = textureSampleLevel(gi_tex, sky_samp, vec2<f32>(y0 * m.x + g.x + 0.5, v) / size, 0.0);
        let c1 = textureSampleLevel(gi_tex, sky_samp, vec2<f32>((y0 + 1.0) * m.x + g.x + 0.5, v) / size, 0.0);
        s = s + mix(c0, c1, fy) * n2[a];
    }
    return s;
}
// How far inside grid l p is: 1 well in, 0 at its edge.
fn ys_gi_in(l: i32, p: vec3<f32>) -> f32 {
    let m = u.gi_dim.xyz;
    let g = (p - u.gi_org[l].xyz) / u.gi_org[l].w;
    let e = min(g, m - 1.0 - g);
    return clamp(min(min(e.x, e.z) / 3.0, e.y), 0.0, 1.0);
}
fn ys_indirect(world: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let base = ys_ambient_at(n);
    if (u.gi_mode.x < 0.5) { return base; }
    if (u.gi_mode.x > 2.5) {
        // Open ground all round: half of what a wall sees is the sunlit ground.
        let down = 0.5 - 0.5 * n.y;
        return base * (1.0 - down) + u.gi_bounce.rgb * (u.sun_color.rgb * max(-u.sun_dir.y, 0.0) + base) * down;
    }
    if (u.gi_mode.x > 1.5) {
        let c = u.view_proj * vec4<f32>(world, 1.0);
        return textureSampleLevel(gi_tex, sky_samp, c.xy / c.w * vec2<f32>(0.5, -0.5) + 0.5, 0.0).rgb;
    }
    var out = base;
    for (var l = 1; l >= 0; l = l - 1) {
        let k = ys_gi_in(l, world);
        if (k <= 0.0 || (l == 1 && ys_gi_in(0, world) >= 1.0)) { continue; }
        let g = ys_gi_level(l, world + n * u.gi_org[l].w * 0.55, n);
        out = mix(out, g.rgb / max(g.a, 1e-4), k * clamp(g.a * 12.0, 0.0, 1.0));
    }
    return out;
}

// The light of the lamp `p` on a surface at `world` facing `n`:
// (1 - d / range)^2, times how much the surface faces it, and a spot's from
// its cone's edge (0) to where it is full (1).
fn ys_lamp(p: PointLight, world: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let to = p.pos_range.xyz - world;
    let d = length(to);
    let fall = max(1.0 - d / p.pos_range.w, 0.0);
    let way = to / max(d, 1e-6);
    let beam = clamp((dot(-way, p.cone.xyz) - p.cone.w) * p.color.w, 0.0, 1.0);
    return p.color.rgb * (fall * fall * max(dot(n, way), 0.0)) * (beam * beam * (3.0 - 2.0 * beam));
}

// Lamp `k` of all of them.
fn ys_point(k: u32) -> PointLight {
    if (k < 8u) { return u.points[k]; }
    return u.more_points[k - 8u];
}

// `start` and the light of the lamps: of eight or fewer, all; of more, those
// that reach the tile of the picture `world` is in. Picking them costs more
// than working out a few that light nothing. The first eight are an array of
// their own: with one long array, a scene of eight lamps drew a quarter slower
// on Mesa.
fn ys_lamps(start: vec3<f32>, world: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    var lit = start;
    let count = u32(u.eye.w);
    if (count <= 8u) {
        for (var k = 0u; k < count; k = k + 1u) { lit = lit + ys_lamp(u.points[k], world, n); }
        return lit;
    }
    let c = u.view_proj * vec4<f32>(world, 1.0);
    let at = vec2<u32>(clamp((c.xy / c.w * vec2<f32>(0.5, -0.5) + 0.5) * vec2<f32>(16.0, 8.0), vec2<f32>(0.0), vec2<f32>(15.0, 7.0)));
    let tile = at.y * 16u + at.x;
    let pair = u.lamp_tiles[tile / 2u];
    let words = select(pair.xy, pair.zw, tile % 2u == 1u);
    // The lowest bit's place is its exponent as a float (WebGL2 has no
    // firstTrailingBit).
    for (var bits = words.x; bits != 0u; bits = bits & (bits - 1u)) {
        lit = lit + ys_lamp(ys_point((bitcast<u32>(f32(bits & (~bits + 1u))) >> 23u) - 127u), world, n);
    }
    for (var bits = words.y; bits != 0u; bits = bits & (bits - 1u)) {
        lit = lit + ys_lamp(ys_point((bitcast<u32>(f32(bits & (~bits + 1u))) >> 23u) - 95u), world, n);
    }
    return lit;
}

// All the light a surface at `world` facing `n` takes: the ambient light,
// the sun past its shadows, and the point and spot lights.
fn ys_light_at(world: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let facing = max(dot(n, -u.sun_dir.xyz), 0.0);
    var lit = ys_indirect(world, n) + u.sun_color.rgb * facing * select(1.0, ys_sunlit(world, n), facing > 0.0);
    if (u.sun_dir.w > 0.5) {
        // An editor's full bright (draw::View3d): a grey for each way a face
        // turns (up lightest, then x, z, down), so a box's sides differ, and
        // lighter higher up, so a box's top stands out from the floor.
        let s = n * n;
        let face = s.x * 0.55 + s.z * 0.38 + s.y * select(0.3, 0.88, n.y > 0.0);
        lit = vec3<f32>(face * clamp(0.75 + 0.15 * world.y, 0.5, 1.0));
    }
    if (u.eye.w > 0.5) { lit = ys_lamps(lit, world, n); }
    return lit;
}

// Light, cut out and fog the surface colour `c` (vertex colour times tint
// times texture, or what a shader made of them).
fn ys_finish3(i: VOut, c: vec4<f32>) -> vec4<f32> {
    // An editor's cut-y: nothing above it. Off, no pixel changes.
    if (u.fog_range.w > 0.5 && i.world.y > u.fog_range.z) { discard; }
    // The camera's clip plane: only its front side.
    if (dot(vec4<f32>(i.world, 1.0), u.clip) < 0.0) { discard; }
    let n = normalize(i.normal);
    let lit = ys_light_at(i.world, n);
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
