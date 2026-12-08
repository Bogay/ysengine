// The closed form of src/eval.rs, in WGSL: particle `i` of a draw worked
// out from a program (crate::gpu::Program) alone, on the GPU. It is a
// library: the module that includes it supplies `fn word(i: u32) -> u32`,
// the program's i-th 32-bit word, and its own entry points (the renderer's
// vertex and fragment shaders, or a test's compute shader).
//
// It follows eval.rs step for step, in f32 instead of f64. The 64-bit
// hashes are done exactly on pairs of u32 (lo, hi), so every particle gets
// the same random numbers as on the CPU; only rounding differs. Nothing
// here needs more than WebGL2: no storage buffers, no compute.

// ---- 64-bit hashing on vec2<u32>(lo, hi)

fn mul32(a: u32, b: u32) -> vec2<u32> {
    let a0 = a & 0xffffu;
    let a1 = a >> 16u;
    let b0 = b & 0xffffu;
    let b1 = b >> 16u;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 16u) + (p01 & 0xffffu) + (p10 & 0xffffu);
    return vec2<u32>((p00 & 0xffffu) | (mid << 16u), p11 + (p01 >> 16u) + (p10 >> 16u) + (mid >> 16u));
}

fn mul64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let p = mul32(a.x, b.x);
    return vec2<u32>(p.x, p.y + a.x * b.y + a.y * b.x);
}

fn add64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let lo = a.x + b.x;
    return vec2<u32>(lo, a.y + b.y + select(0u, 1u, lo < a.x));
}

// a >> n for 0 < n < 32.
fn shr64(a: vec2<u32>, n: u32) -> vec2<u32> {
    return vec2<u32>((a.x >> n) | (a.y << (32u - n)), a.y >> n);
}

// math::mix, SplitMix64's finaliser.
fn mix64(z0: vec2<u32>) -> vec2<u32> {
    var z = add64(z0, vec2<u32>(0x7F4A7C15u, 0x9E3779B9u));
    z = mul64(z ^ shr64(z, 30u), vec2<u32>(0x1CE4E5B9u, 0xBF58476Du));
    z = mul64(z ^ shr64(z, 27u), vec2<u32>(0x133111EBu, 0x94D049BBu));
    return z ^ shr64(z, 31u);
}

fn hash(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    return mix64(a ^ mix64(b));
}

fn hashn(a: vec2<u32>, b: u32) -> vec2<u32> {
    return hash(a, vec2<u32>(b, 0u));
}

// math::unit: the top 24 of its 53 bits, which is all an f32 holds.
fn unit(h: vec2<u32>) -> f32 {
    return f32(h.y >> 8u) * (1.0 / 16777216.0);
}

const F_A: u32 = 1u;
const F_B: u32 = 2u;
const F_C: u32 = 3u;
const F_COUNT: u32 = 4u;
const F_QUALITY: u32 = 6u;
const F_X: u32 = 7u;
const F_Y: u32 = 8u;
const TAU: f32 = 6.283185307179586;
const PI: f32 = 3.141592653589793;
const NONE: u32 = 0xffffffffu;

// ---- reading the program

fn wf(i: u32) -> f32 {
    return bitcast<f32>(word(i));
}

fn wk(i: u32) -> vec2<u32> {
    return vec2<u32>(word(i), word(i + 1u));
}

fn w2(i: u32) -> vec2<f32> {
    return vec2<f32>(wf(i), wf(i + 1u));
}

fn w3(i: u32) -> vec3<f32> {
    return vec3<f32>(wf(i), wf(i + 1u), wf(i + 2u));
}

fn w4(i: u32) -> vec4<f32> {
    return vec4<f32>(wf(i), wf(i + 1u), wf(i + 2u), wf(i + 3u));
}

// A number or range (2 words, lo hi; a number is lo == hi).
fn pick(at: u32, u: f32) -> f32 {
    let lo = wf(at);
    return lo + (wf(at + 1u) - lo) * u;
}

// A colour or colour range (8 words).
fn pick_col(at: u32, u: f32) -> vec4<f32> {
    let a = w4(at);
    return a + (w4(at + 4u) - a) * u;
}

// math::Ease::at, by the encoder's numbers.
fn ease(e: u32, t0: f32) -> f32 {
    let t = clamp(t0, 0.0, 1.0);
    var r = t;
    switch e {
        case 1u: {
            r = select(0.0, 1.0, t >= 1.0);
        }
        case 2u: {
            r = 1.0 - cos(t * PI / 2.0);
        }
        case 3u: {
            r = sin(t * PI / 2.0);
        }
        case 4u: {
            r = (1.0 - cos(PI * t)) / 2.0;
        }
        case 5u: {
            r = t * t;
        }
        case 6u: {
            r = 1.0 - (1.0 - t) * (1.0 - t);
        }
        case 7u: {
            if t < 0.5 {
                r = 2.0 * t * t;
            } else {
                r = 1.0 - (2.0 - 2.0 * t) * (2.0 - 2.0 * t) / 2.0;
            }
        }
        case 8u: {
            r = 1.0 - sqrt(max(1.0 - t * t, 0.0));
        }
        case 9u: {
            r = sqrt(max(1.0 - (t - 1.0) * (t - 1.0), 0.0));
        }
        case 10u: {
            if t < 0.5 {
                r = (1.0 - sqrt(max(1.0 - (2.0 * t) * (2.0 * t), 0.0))) / 2.0;
            } else {
                r = (sqrt(max(1.0 - (2.0 - 2.0 * t) * (2.0 - 2.0 * t), 0.0)) + 1.0) / 2.0;
            }
        }
        case 11u: {
            r = select(pow(2.0, 10.0 * t - 10.0), 0.0, t <= 0.0);
        }
        case 12u: {
            r = select(1.0 - pow(2.0, -10.0 * t), 1.0, t >= 1.0);
        }
        case 13u: {
            if t <= 0.0 {
                r = 0.0;
            } else if t >= 1.0 {
                r = 1.0;
            } else if t < 0.5 {
                r = pow(2.0, 20.0 * t - 10.0) / 2.0;
            } else {
                r = (2.0 - pow(2.0, 10.0 - 20.0 * t)) / 2.0;
            }
        }
        case 14u: {
            r = t * t * t;
        }
        case 15u: {
            r = 1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t);
        }
        case 16u: {
            if t < 0.5 {
                r = 4.0 * t * t * t;
            } else {
                r = 1.0 - (2.0 - 2.0 * t) * (2.0 - 2.0 * t) * (2.0 - 2.0 * t) / 2.0;
            }
        }
        case 17u: {
            r = 2.70158 * t * t * t - 1.70158 * t * t;
        }
        case 18u: {
            let u = t - 1.0;
            r = 1.0 + 2.70158 * u * u * u + 1.70158 * u * u;
        }
        case 19u: {
            let c2 = 1.70158 * 1.525;
            if t < 0.5 {
                r = (2.0 * t) * (2.0 * t) * ((c2 + 1.0) * 2.0 * t - c2) / 2.0;
            } else {
                r = ((2.0 * t - 2.0) * (2.0 * t - 2.0) * ((c2 + 1.0) * (t * 2.0 - 2.0) + c2) + 2.0) / 2.0;
            }
        }
        default: {}
    }
    return r;
}

// system::Curve::at. Layout: [length kind n ease data...]; stops are 4
// words each, keys 6 (t, value, ease).
fn curve(at: u32, u: f32) -> vec4<f32> {
    let kind = word(at + 1u);
    let n = word(at + 2u);
    let d = at + 4u;
    if n == 0u {
        return vec4<f32>(0.0);
    }
    if kind == 0u {
        if n < 2u {
            return w4(d);
        }
        let seg = ease(word(at + 3u), u) * f32(n - 1u);
        let i = min(u32(max(floor(seg), 0.0)), n - 2u);
        let a = w4(d + i * 4u);
        return a + (w4(d + (i + 1u) * 4u) - a) * (seg - f32(i));
    }
    if u < wf(d) {
        return w4(d + 1u);
    }
    // The last key at or before u, and the one after it.
    var i = 0u;
    for (var j = 0u; j < n; j++) {
        if wf(d + j * 6u) <= u {
            i = j;
        }
    }
    let a = w4(d + i * 6u + 1u);
    if i + 1u >= n {
        return a;
    }
    let t0 = wf(d + i * 6u);
    let span = wf(d + (i + 1u) * 6u) - t0;
    var k = 1.0;
    if span > 0.0 {
        k = ease(word(d + (i + 1u) * 6u + 5u), (u - t0) / span);
    }
    if k == 0.0 {
        return a;
    }
    return a + (w4(d + (i + 1u) * 6u + 1u) - a) * k;
}

fn noise_at(key: vec2<u32>, n: f32) -> f32 {
    let k = i32(n);
    let h = hash(key, vec2<u32>(bitcast<u32>(k), select(0u, 0xffffffffu, k < 0)));
    return unit(h) * 2.0 - 1.0;
}

// math::noise.
fn noise(key: vec2<u32>, x: f32) -> f32 {
    let i = floor(x);
    let f = x - i;
    let a = noise_at(key, i);
    let b = noise_at(key, i + 1.0);
    let s = f * f * (3.0 - 2.0 * f);
    return a + (b - a) * s;
}

fn rot2(p: vec2<f32>, a: f32) -> vec2<f32> {
    if a == 0.0 {
        return p;
    }
    let s = sin(a);
    let c = cos(a);
    return vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);
}

// ---- the program's header (crate::gpu, H_*)

const H_RUNS: u32 = 0u;
const H_RUNS_AT: u32 = 1u;
const H_INIT_AT: u32 = 2u;
const H_INITS: u32 = 3u;
const H_KILL_AT: u32 = 4u;
const H_KILLS: u32 = 5u;
const H_UPDATE_AT: u32 = 6u;
const H_UPDATES: u32 = 7u;
const H_PATH_AT: u32 = 8u;
const H_PATH: u32 = 9u;
const H_DRAG_AT: u32 = 10u;
const H_DRAGS: u32 = 11u;
const H_ATTR_AT: u32 = 12u;
const H_SLOTS: u32 = 13u;
const H_LOCAL: u32 = 14u;
const H_T: u32 = 16u;
const H_X: u32 = 17u;
const H_Y: u32 = 18u;
const H_ROT: u32 = 19u;
const H_SCALE: u32 = 20u;
const H_QUALITY: u32 = 21u;
const H_GRAVITY: u32 = 22u;
const H_XF: u32 = 24u;
const H_OUT_AT: u32 = 30u;

const MAX_SLOTS: u32 = 16u;

// A particle's custom attributes, while it is worked out.
var<private> attrs: array<f32, 16>;

struct Start {
    off: vec2<f32>,
    vel: vec2<f32>,
    life: f32,
    size: f32,
    color: vec4<f32>,
    rot: f32,
    spin: f32,
}

struct P {
    pos: vec2<f32>,
    vel: vec2<f32>,
    size: f32,
    rot: f32,
    color: vec4<f32>,
    age: f32,
    life: f32,
    alive: bool,
}

fn u_of(k: vec2<u32>, f: u32) -> f32 {
    return unit(hashn(k, f));
}

// eval::start: what the init blocks give particle `key`.
fn start(key: vec2<u32>) -> Start {
    var st: Start;
    st.off = vec2<f32>(0.0);
    st.vel = vec2<f32>(0.0);
    st.life = 1.0;
    st.size = 1.0;
    st.color = vec4<f32>(1.0);
    st.rot = 0.0;
    st.spin = 0.0;
    let ns = min(word(H_SLOTS), MAX_SLOTS);
    let sat = word(H_ATTR_AT);
    for (var s = 0u; s < ns; s++) {
        attrs[s] = wf(sat + s);
    }
    var radial_sp = array<f32, 4>(0.0, 0.0, 0.0, 0.0);
    var radial_u = array<f32, 4>(0.0, 0.0, 0.0, 0.0);
    var nr = 0u;
    var pc = word(H_INIT_AT);
    let n = word(H_INITS);
    for (var b = 0u; b < n; b++) {
        let op = word(pc);
        let k = hash(key, wk(pc + 1u));
        let a = pc + 3u;
        switch op {
            case 1u: {
                st.off += w2(a);
                pc = a + 2u;
            }
            case 2u: {
                st.off += vec2<f32>((u_of(k, F_A) - 0.5) * wf(a), (u_of(k, F_B) - 0.5) * wf(a + 1u));
                pc = a + 2u;
            }
            case 3u: {
                let r = pick(a, u_of(k, F_C)) * sqrt(u_of(k, F_A));
                let ang = u_of(k, F_B) * TAU;
                st.off += vec2<f32>(r * cos(ang), r * sin(ang));
                pc = a + 2u;
            }
            case 4u: {
                let r = pick(a, u_of(k, F_A));
                let ang = u_of(k, F_B) * TAU;
                st.off += vec2<f32>(r * cos(ang), r * sin(ang));
                pc = a + 2u;
            }
            case 5u: {
                let f = u_of(k, F_A);
                st.off += vec2<f32>(wf(a) + (wf(a + 2u) - wf(a)) * f, wf(a + 1u) + (wf(a + 3u) - wf(a + 1u)) * f);
                pc = a + 4u;
            }
            case 6u: {
                let ang = pick(a, u_of(k, F_A)) + (u_of(k, F_B) - 0.5) * pick(a + 2u, u_of(k, F_COUNT));
                let sp = pick(a + 4u, u_of(k, F_C));
                st.vel += vec2<f32>(cos(ang) * sp, sin(ang) * sp);
                pc = a + 6u;
            }
            case 7u: {
                if nr < 4u {
                    radial_sp[nr] = pick(a, u_of(k, F_C));
                    radial_u[nr] = u_of(k, F_B);
                    nr += 1u;
                }
                pc = a + 2u;
            }
            case 8u: {
                st.life = pick(a, u_of(k, F_A));
                pc = a + 2u;
            }
            case 9u: {
                st.size = pick(a, u_of(k, F_A));
                pc = a + 2u;
            }
            case 10u: {
                st.color = pick_col(a, u_of(k, F_A));
                pc = a + 8u;
            }
            case 11u: {
                st.rot = pick(a, u_of(k, F_A));
                pc = a + 2u;
            }
            case 12u: {
                st.spin = pick(a, u_of(k, F_A));
                pc = a + 2u;
            }
            case 13u: {
                // set: [n] then per attr [index slot width kind values...]
                let m = word(a);
                var q = a + 1u;
                let ka = hashn(k, F_A);
                for (var e = 0u; e < m; e++) {
                    let uu = unit(hashn(ka, word(q)));
                    let slot = word(q + 1u);
                    let width = word(q + 2u);
                    let kind = word(q + 3u);
                    var vals = vec4<f32>(0.0);
                    if kind == 0u {
                        vals.x = pick(q + 4u, uu);
                        q += 6u;
                    } else if kind == 1u {
                        vals = vec4<f32>(wf(q + 4u), wf(q + 5u), 0.0, 0.0);
                        q += 6u;
                    } else {
                        vals = pick_col(q + 4u, uu);
                        q += 12u;
                    }
                    for (var c = 0u; c < width; c++) {
                        if slot + c < MAX_SLOTS {
                            attrs[slot + c] = vals[c];
                        }
                    }
                }
                pc = q;
            }
            default: {
                // Not a block this shader knows: stop reading.
                b = n;
            }
        }
    }
    for (var r = 0u; r < nr; r++) {
        let d = length(st.off);
        var dir: vec2<f32>;
        if d > 1e-9 {
            dir = st.off / d;
        } else {
            let ang = radial_u[r] * TAU;
            dir = vec2<f32>(cos(ang), sin(ang));
        }
        st.vel += dir * radial_sp[r];
    }
    return st;
}

// eval::death: its life, or sooner where a kill attr reaches its value.
// Kills are [slot at rate], the rate already summed by the encoder.
fn death(st: Start) -> f32 {
    var d = st.life;
    let at = word(H_KILL_AT);
    for (var i = 0u; i < word(H_KILLS); i++) {
        let k = at + i * 3u;
        let when = (wf(k + 1u) - attrs[min(word(k), MAX_SLOTS - 1u)]) / wf(k + 2u);
        d = min(d, max(when, 0.0));
    }
    return d;
}

// Where the emitter was at instance time s (eval::Instance::at).
fn anchor_at(s: f32) -> vec2<f32> {
    let n = word(H_PATH);
    let now = vec3<f32>(wf(H_T), wf(H_X), wf(H_Y));
    if n == 0u {
        return now.yz;
    }
    let at = word(H_PATH_AT);
    var prev = w3(at);
    if s <= prev.x {
        return prev.yz;
    }
    for (var i = 1u; i <= n; i++) {
        var q = now;
        if i < n {
            q = w3(at + i * 3u);
        }
        if s <= q.x {
            let span = q.x - prev.x;
            var k = 1.0;
            if span > 0.0 {
                k = (s - prev.x) / span;
            }
            return prev.yz + (q.yz - prev.yz) * k;
        }
        prev = q;
    }
    return now.yz;
}

// eval::particle: particle `key` at age `a`.
fn particle(key: vec2<u32>, st: Start, a: f32, anchor: vec2<f32>) -> P {
    let local = word(H_LOCAL) != 0u;
    let irot = wf(H_ROT);
    var tin = irot;
    var tout = 0.0;
    if local {
        tin = 0.0;
        tout = irot;
    }
    let off = rot2(st.off, tin);
    let v0 = rot2(st.vel, tin);
    let g = w2(H_GRAVITY);
    var d = 0.0;
    let dat = word(H_DRAG_AT);
    for (var i = 0u; i < word(H_DRAGS); i++) {
        let r = dat + i * 4u;
        d += pick(r + 2u, unit(hashn(hash(key, wk(r)), F_A)));
    }
    // One solved motion of velocity, gravity and drag: p = v0 k + g m and
    // v = v0 e + g k, with k = (1 - e^-da) / d and m = (a - k) / d. Near
    // d a = 0 their series, which f32 can't get from the exponential.
    let x = d * a;
    let e = exp(-x);
    var k: f32;
    var m: f32;
    if abs(x) < 0.01 {
        k = a * (1.0 - x / 2.0 + x * x / 6.0 - x * x * x / 24.0);
        m = a * a * (0.5 - x / 6.0 + x * x / 24.0 - x * x * x / 120.0);
    } else {
        k = (1.0 - e) / d;
        m = (a - k) / d;
    }
    let p = v0 * k + g * m;
    var v = v0 * e + g * k;
    var rel = off + p;
    var size = st.size;
    var color = st.color;
    var alpha = 1.0;
    var rot = st.rot + st.spin * a;
    let speed = length(v);
    var life_share = 1.0;
    if st.life > 0.0 {
        life_share = a / st.life;
    }
    var pc = word(H_UPDATE_AT);
    let n = word(H_UPDATES);
    for (var b = 0u; b < n; b++) {
        let op = word(pc);
        let tag = wk(pc + 1u);
        let at = pc + 3u;
        switch op {
            case 1u: {
                rel = rot2(rel, pick(at, unit(hashn(hash(key, tag), F_A))) * a);
                pc = at + 2u;
            }
            case 2u: {
                let kk = hash(key, tag);
                let kx = hashn(kk, F_X);
                let ky = hashn(kk, F_Y);
                let xx = a * wf(at + 1u);
                let strength = wf(at);
                rel.x += (noise(kx, xx) - noise(kx, 0.0)) * 0.5 * strength;
                rel.y += (noise(ky, xx) - noise(ky, 0.0)) * 0.5 * strength;
                pc = at + 2u;
            }
            case 3u: {
                // rate-of: [n] then [slot width r0 r1] each
                let m2 = word(at);
                for (var i = 0u; i < m2; i++) {
                    let r = at + 1u + i * 4u;
                    let slot = word(r);
                    for (var c = 0u; c < min(word(r + 1u), 2u); c++) {
                        if slot + c < MAX_SLOTS {
                            attrs[slot + c] += wf(r + 2u + c) * a;
                        }
                    }
                }
                pc = at + 1u + m2 * 4u;
            }
            case 4u: {
                // over: [target tslot twidth by bslot lo hi] then a curve
                let tgt = word(at);
                let by = word(at + 3u);
                var xv = life_share;
                switch by {
                    case 1u: {
                        xv = a;
                    }
                    case 2u: {
                        xv = st.life;
                    }
                    case 3u: {
                        xv = size;
                    }
                    case 4u: {
                        xv = speed;
                    }
                    case 5u: {
                        xv = attrs[min(word(at + 4u), MAX_SLOTS - 1u)];
                    }
                    default: {}
                }
                let lo = wf(at + 5u);
                let hi = wf(at + 6u);
                var f = 0.0;
                if hi != lo {
                    f = clamp((xv - lo) / (hi - lo), 0.0, 1.0);
                }
                let val = curve(at + 7u, f);
                switch tgt {
                    case 0u: {
                        size *= val.x;
                    }
                    case 1u: {
                        color = val;
                    }
                    case 2u: {
                        alpha *= val.x;
                    }
                    case 3u: {
                        rot += val.x;
                    }
                    default: {
                        let slot = word(at + 1u);
                        for (var c = 0u; c < word(at + 2u); c++) {
                            if slot + c < MAX_SLOTS {
                                attrs[slot + c] = val[c];
                            }
                        }
                    }
                }
                pc = at + 7u + word(at + 7u);
            }
            default: {
                b = n;
            }
        }
    }
    let s = wf(H_SCALE);
    rel = rot2(rel, tout);
    v = rot2(v, tout);
    var base = anchor;
    if local {
        base = vec2<f32>(wf(H_X), wf(H_Y));
    }
    color.w *= alpha;
    var o: P;
    o.pos = base + rel * s;
    o.vel = v * s;
    o.size = size * s;
    o.rot = rot + irot;
    o.color = color;
    o.age = a;
    o.life = st.life;
    o.alive = true;
    return o;
}

// The run (crate::gpu, 8 words: start count base first age0 dage) that
// instance i is in, or NONE.
fn find_run(i: u32) -> u32 {
    let at = word(H_RUNS_AT);
    for (var r = 0u; r < word(H_RUNS); r++) {
        let a = at + r * 8u;
        if i < word(a) + word(a + 1u) {
            return a;
        }
    }
    return NONE;
}

// Instance i of the draw: a particle, or not alive (dead, not spawned, or
// left out by quality).
fn eval_particle(i: u32) -> P {
    var none: P;
    none.alive = false;
    let r = find_run(i);
    if r == NONE {
        return none;
    }
    let j = i - word(r);
    let key = hash(wk(r + 2u), add64(wk(r + 4u), vec2<u32>(j, 0u)));
    let q = wf(H_QUALITY);
    if q < 1.0 && !(unit(hashn(key, F_QUALITY)) < q) {
        return none;
    }
    let a = wf(r + 6u) - f32(j) * wf(r + 7u);
    let st = start(key);
    if !(a < death(st)) {
        return none;
    }
    var anchor = vec2<f32>(0.0);
    if word(H_LOCAL) == 0u {
        anchor = anchor_at(wf(H_T) - a);
    }
    return particle(key, st, a, anchor);
}

// ---- drawing one particle (eval::out_num, commands)

// An output number: [kind value...]: 0 none (dflt), 1 fixed, 2 a curve
// over life, 3 a number attr.
fn out_num(at: u32, p: P, dflt: f32) -> f32 {
    switch word(at) {
        case 1u: {
            return wf(at + 1u);
        }
        case 2u: {
            var u = 1.0;
            if p.life > 0.0 {
                u = p.age / p.life;
            }
            return curve(at + 1u, u).x;
        }
        case 3u: {
            return attrs[min(word(at + 1u), MAX_SLOTS - 1u)];
        }
        default: {
            return dflt;
        }
    }
}

// The frame a sprite clip shows at age t (system::Clip::index). Output
// words: [.. frames fps looping durations_at ..], durations_at NONE for fps.
fn frame_of(o: u32, t: f32) -> u32 {
    let n = word(o + 6u);
    if n <= 1u {
        return 0u;
    }
    let looping = word(o + 8u) != 0u;
    let dat = word(o + 9u);
    var i = 0u;
    if dat != NONE {
        var total = 0.0;
        for (var j = 0u; j < n; j++) {
            total += wf(dat + j);
        }
        if total > 0.0 {
            var tt = t;
            if looping {
                tt = t - floor(t / total) * total;
            }
            var acc = 0.0;
            for (var j = 0u; j < n; j++) {
                acc += wf(dat + j);
                if tt >= acc {
                    i += 1u;
                }
            }
        }
    } else {
        let f = u32(max(floor(t * wf(o + 7u)), 0.0));
        i = f;
        if looping {
            i = f % n;
        }
    }
    return min(i, n - 1u);
}

const LOOK_CIRCLE: u32 = 0u;
const LOOK_RECT: u32 = 1u;
const LOOK_SPRITE: u32 = 2u;
const LOOK_LINE: u32 = 3u;

// What a particle draws: a w x h box around c turned by rot, its colour
// (sRGB, alpha in 0..1) and texture rect.
struct Quad {
    c: vec2<f32>,
    half: vec2<f32>,
    rot: f32,
    color: vec4<f32>,
    uv: vec4<f32>,
    circle: bool,
    ok: bool,
}

fn angle_of(v: vec2<f32>) -> f32 {
    if v.x == 0.0 && v.y == 0.0 {
        return 0.0;
    }
    return atan2(v.y, v.x);
}

// Output words at H_OUT_AT: [look facing stretch size_at alpha_at width_at
// frames fps looping durations_at uvs_at].
fn quad_of(p: P) -> Quad {
    var q: Quad;
    q.ok = false;
    q.circle = false;
    q.uv = vec4<f32>(0.0);
    if !p.alive {
        return q;
    }
    let o = word(H_OUT_AT);
    let look = word(o);
    let size = p.size * out_num(word(o + 3u), p, 1.0);
    let a = p.color.w * out_num(word(o + 4u), p, 1.0);
    if !(a > 0.0) || (!(size > 0.0) && look != LOOK_LINE) {
        return q;
    }
    q.color = vec4<f32>(p.color.xyz, clamp(a, 0.0, 1.0));
    q.c = p.pos;
    q.half = vec2<f32>(size / 2.0);
    q.rot = p.rot;
    switch look {
        case 0u: {
            q.rot = 0.0;
            q.circle = true;
        }
        case 2u: {
            if word(o + 1u) != 0u {
                q.rot = angle_of(p.vel) + p.rot;
            }
            q.uv = w4(word(o + 10u) + frame_of(o, p.age) * 4u);
        }
        case 3u: {
            let w = out_num(word(o + 5u), p, p.size);
            if !(w > 0.0) {
                return q;
            }
            let stretch = wf(o + 2u);
            let len = max(length(p.vel) * stretch, w);
            q.c = p.pos - p.vel * stretch / 2.0;
            q.half = vec2<f32>(len / 2.0, w / 2.0);
            q.rot = angle_of(p.vel);
        }
        default: {}
    }
    q.ok = true;
    return q;
}

// Corner k (0..3: top left, top right, bottom right, bottom left) of a
// quad, through the draw's group transform, in logical pixels.
fn corner(q: Quad, k: u32) -> vec2<f32> {
    var d = vec2<f32>(-1.0, -1.0);
    if k == 1u {
        d = vec2<f32>(1.0, -1.0);
    } else if k == 2u {
        d = vec2<f32>(1.0, 1.0);
    } else if k == 3u {
        d = vec2<f32>(-1.0, 1.0);
    }
    let l = d * q.half;
    let s = sin(q.rot);
    let c = cos(q.rot);
    let pt = q.c + vec2<f32>(l.x * c - l.y * s, l.x * s + l.y * c);
    let m0 = w4(H_XF);
    let m1 = w2(H_XF + 4u);
    return vec2<f32>(m0.x * pt.x + m0.z * pt.y + m1.x, m0.y * pt.x + m0.w * pt.y + m1.y);
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}
