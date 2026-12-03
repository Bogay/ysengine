//! `{particles ...}` drawn on the GPU (VFX on the GPU, WebGPU plan P2-P3): one
//! quad instance per would-be particle, each worked out in the vertex shader
//! from a small program (crates/gay-particles `gpu`). It runs on whatever
//! wgpu runs on, WebGL2 included: no storage buffers, no compute.
//!
//! `draw::Builder` asks the renderer for a plan (`Textures::particle_plan`),
//! builds one program per output block and adds a batch that carries it
//! (`Batch::particles`); `Gpu::draw_batches` draws such a batch with the
//! pipelines here. Without a plan (`Gpu::gpu_particles` off: a software
//! adapter or `GAY_PARTICLES=cpu`; or a system the shader can't take, see
//! `gay_particles::gpu::plan`) the CPU evaluator draws it.

use crate::draw;

/// Bytes of a program's uniform slot (`gay_particles::gpu::MAX_WORDS` words).
pub const PROGRAM_SIZE: u64 = gay_particles::gpu::MAX_WORDS as u64 * 4;

/// The render module: the particle library plus the bindings and entry
/// points (bind groups as the 2D pipeline's: 0 the frame size, 1 the
/// texture, 2 the program).
pub fn render_wgsl() -> String {
    format!("{}\n{RENDER}", gay_particles::gpu::WGSL)
}

const RENDER: &str = r#"
struct U { size: vec2<f32>, time: f32, _pad: f32 };
@group(0) @binding(0) var<uniform> u: U;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;
@group(2) @binding(0) var<uniform> prog: array<vec4<u32>, 512>;

fn word(i: u32) -> u32 {
    let j = min(i, 2047u);
    return prog[j >> 2u][j & 3u];
}

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) q: vec2<f32>,
    @location(3) circle: f32,
};

@vertex fn vs(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VOut {
    var o: VOut;
    let qd = quad_of(eval_particle(ii));
    if !qd.ok {
        // Off the canvas: the quad draws nothing.
        o.pos = vec4<f32>(2.0, 2.0, 0.0, 1.0);
        o.uv = vec2<f32>(0.0);
        o.color = vec4<f32>(0.0);
        o.q = vec2<f32>(0.0);
        o.circle = 0.0;
        return o;
    }
    let k = vi & 3u;
    let p = corner(qd, k);
    o.pos = vec4<f32>(p.x / u.size.x * 2.0 - 1.0, 1.0 - p.y / u.size.y * 2.0, 0.0, 1.0);
    var uv = qd.uv.xy;
    var q = vec2<f32>(-1.0, -1.0);
    if k == 1u {
        uv = qd.uv.zy;
        q = vec2<f32>(1.0, -1.0);
    } else if k == 2u {
        uv = qd.uv.zw;
        q = vec2<f32>(1.0, 1.0);
    } else if k == 3u {
        uv = qd.uv.xw;
        q = vec2<f32>(-1.0, 1.0);
    }
    o.uv = uv;
    o.q = q;
    o.color = vec4<f32>(srgb_to_linear(qd.color.x), srgb_to_linear(qd.color.y), srgb_to_linear(qd.color.z), qd.color.w);
    o.circle = select(0.0, 1.0, qd.circle);
    return o;
}

@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    var c = textureSample(tex, samp, i.uv) * i.color;
    // Circles: the quad's inscribed disc, its edge smoothed over a pixel.
    let d = length(i.q);
    let e = max(fwidth(d), 1e-4);
    let cover = clamp((1.0 - d) / e + 0.5, 0.0, 1.0);
    c.w *= mix(1.0, cover, i.circle);
    return c;
}
"#;

/// The quad's corners, as two triangles (corners 0..3 of `corner`).
pub const INDICES: [u16; 6] = [0, 1, 2, 0, 2, 3];

/// The bind group layout of a program slot (group 2).
pub fn program_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("particles"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(PROGRAM_SIZE),
            },
            count: None,
        }],
    })
}

/// One pipeline per blend mode (`draw::Blend::index`).
pub fn pipelines(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> [wgpu::RenderPipeline; draw::Blend::ALL.len()] {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("particles"),
        source: wgpu::ShaderSource::Wgsl(render_wgsl().into()),
    });
    draw::Blend::ALL.map(|blend| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("particles"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(crate::gpu::blend_state(blend)),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    })
}

#[cfg(test)]
mod tests {
    use gay_particles::eval::{self, Instance};
    use gay_particles::gpu::{plan, program};
    use gay_particles::{Library, Particle, Sys};
    use serde_json::json;
    use std::sync::Arc;
    use wgpu::util::DeviceExt;

    const CHECK: &str = r#"
@group(0) @binding(0) var<uniform> prog: array<vec4<u32>, 512>;
@group(0) @binding(1) var<storage, read_write> out: array<vec4<f32>>;

fn word(i: u32) -> u32 {
    let j = min(i, 2047u);
    return prog[j >> 2u][j & 3u];
}

@compute @workgroup_size(64) fn cs(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= word(31u) {
        return;
    }
    let p = eval_particle(i);
    let q = quad_of(p);
    out[i * 4u] = vec4<f32>(select(0.0, 1.0, p.alive), p.pos, p.size);
    out[i * 4u + 1u] = vec4<f32>(p.rot, p.vel, p.age);
    out[i * 4u + 2u] = p.color;
    out[i * 4u + 3u] = vec4<f32>(select(0.0, 1.0, q.ok), q.half.x * 2.0, q.color.w, q.half.y * 2.0);
}
"#;

    /// A device that can run the check's compute shader (lavapipe in the
    /// container), or None without one.
    fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = crate::gpu::instance();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .ok()
    }

    struct Checker {
        device: wgpu::Device,
        queue: wgpu::Queue,
        pipeline: wgpu::ComputePipeline,
    }

    impl Checker {
        fn new() -> Option<Checker> {
            let (device, queue) = device()?;
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(
                    format!("{}\n{CHECK}", gay_particles::gpu::WGSL).into(),
                ),
            });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout: None,
                module: &module,
                entry_point: Some("cs"),
                compilation_options: Default::default(),
                cache: None,
            });
            Some(Checker {
                device,
                queue,
                pipeline,
            })
        }

        /// What the shader works out for each instance of a program:
        /// [alive x y size] [rot vx vy age] [colour] [drawn size alpha height].
        fn run(&self, words: &[u32], count: u32) -> Vec<[[f32; 4]; 4]> {
            let mut w = words.to_vec();
            w.resize(gay_particles::gpu::MAX_WORDS, 0);
            let prog = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents: bytemuck::cast_slice(&w),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
            let size = (count.max(1) as u64) * 64;
            let out = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let read = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: prog.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: out.as_entire_binding(),
                    },
                ],
            });
            let mut enc = self.device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &bind, &[]);
                pass.dispatch_workgroups(count.div_ceil(64).max(1), 1, 1);
            }
            enc.copy_buffer_to_buffer(&out, 0, &read, 0, size);
            self.queue.submit([enc.finish()]);
            let slice = read.slice(..);
            slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
            self.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let data: Vec<f32> =
                bytemuck::cast_slice::<u8, f32>(&slice.get_mapped_range().unwrap()[..]).to_vec();
            data.chunks_exact(16)
                .take(count as usize)
                .map(|c| [0, 1, 2, 3].map(|k| [c[k * 4], c[k * 4 + 1], c[k * 4 + 2], c[k * 4 + 3]]))
                .collect()
        }
    }

    /// Every particle system of the games, in the stage form.
    fn game_systems() -> Vec<(String, Library)> {
        let mut out = Vec::new();
        for g in ["sparks", "juice"] {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("games")
                .join(g);
            let game = crate::game::Game::open(&dir, 1, crate::save::Saves::default()).unwrap();
            let mut lib = Library::new();
            lib.set(&game.particles);
            out.push((g.to_string(), lib));
        }
        out
    }

    struct Worst {
        pos: f64,
        color: f64,
        size: f64,
        compared: usize,
        edge: usize,
    }

    /// Compare the shader with the CPU evaluator, instance by instance.
    fn compare(
        ck: &Checker,
        what: &str,
        sys: &Sys,
        inst: &Instance,
        quality: f64,
        worst: &mut Worst,
    ) {
        let runs = plan(sys, inst).unwrap_or_else(|e| panic!("{what}: no GPU plan: {e}"));
        for (oi, o) in sys.outputs.iter().enumerate() {
            let frames = match &o.look {
                gay_particles::system::Look::Sprite { clip: Some(c), .. }
                    if !c.frames.is_empty() =>
                {
                    c.frames.len()
                }
                _ => 1,
            };
            let uvs = vec![[0.0, 0.0, 1.0, 1.0]; frames];
            let p = program(
                sys,
                &runs,
                inst,
                quality,
                [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                oi,
                &uvs,
            )
            .unwrap();
            let got = ck.run(&p.words, p.count);
            let mut i = 0;
            for r in &runs {
                for j in 0..r.count {
                    let g = got[i];
                    i += 1;
                    let want: Option<Particle> = eval::one(sys, inst, r, j, quality);
                    let alive = g[0][0] > 0.5;
                    match &want {
                        None if !alive => continue,
                        // At the very edge of its life, f32 and f64 may disagree.
                        None => {
                            worst.edge += 1;
                            continue;
                        }
                        Some(w) if !alive => {
                            assert!(
                                w.life - w.age < 1e-3 || w.age < 1e-3,
                                "{what} #{i}: the GPU dropped a live particle {w:?}"
                            );
                            worst.edge += 1;
                            continue;
                        }
                        Some(_) => {}
                    }
                    let w = want.unwrap();
                    let scale = 1.0 + w.x.abs().max(w.y.abs()) * 1e-5;
                    let dp = ((g[0][1] as f64 - w.x)
                        .abs()
                        .max((g[0][2] as f64 - w.y).abs()))
                        / scale;
                    let ds = (g[0][3] as f64 - w.size).abs() / (1.0 + w.size.abs());
                    let dc = (0..4)
                        .map(|k| (g[2][k] as f64 - w.color[k]).abs())
                        .fold(0.0, f64::max);
                    assert!(
                        dp < 0.05,
                        "{what} #{i}: position {:?} vs ({}, {}) {w:?}",
                        g[0],
                        w.x,
                        w.y
                    );
                    assert!(ds < 1e-3, "{what} #{i}: size {} vs {}", g[0][3], w.size);
                    assert!(dc < 2e-3, "{what} #{i}: colour {:?} vs {:?}", g[2], w.color);
                    // What the output block draws.
                    let size = w.size * o.size.as_ref().map_or(1.0, |n| eval::out_num(n, &w));
                    let a = w.color[3] * o.alpha.as_ref().map_or(1.0, |n| eval::out_num(n, &w));
                    let line = matches!(o.look, gay_particles::system::Look::Line { .. });
                    let drawn = a > 1e-4 && (size > 1e-4 || line);
                    if drawn && g[3][0] > 0.5 {
                        assert!(
                            (g[3][2] as f64 - a.clamp(0.0, 1.0)).abs() < 2e-3,
                            "{what} #{i}: alpha {} vs {a}",
                            g[3][2]
                        );
                        if !line {
                            assert!(
                                (g[3][1] as f64 - size).abs() / (1.0 + size) < 1e-3,
                                "{what} #{i}: drawn size {} vs {size}",
                                g[3][1]
                            );
                        }
                    }
                    worst.pos = worst.pos.max(dp);
                    worst.color = worst.color.max(dc);
                    worst.size = worst.size.max(ds);
                    worst.compared += 1;
                }
            }
        }
    }

    fn instances(sys: &Sys) -> Vec<Instance> {
        let mut out = Vec::new();
        for (k, t) in [0.0, 0.05, 0.4, 1.0, 2.7, 12.5, 300.25]
            .into_iter()
            .enumerate()
        {
            let mut inst = Instance {
                t,
                seed: 7 + k as u64,
                x: 120.0,
                y: 80.0,
                ..Default::default()
            };
            if k % 2 == 1 {
                inst.rot = 0.6;
                inst.scale = 1.5;
            }
            if !sys.local && k == 3 {
                inst.path = vec![[0.0, 10.0, 10.0], [0.3, 40.0, 20.0], [0.6, 80.0, 70.0]];
            }
            out.push(inst);
        }
        out
    }

    #[test]
    fn the_shader_works_out_what_the_cpu_does() {
        let Some(ck) = Checker::new() else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let mut worst = Worst {
            pos: 0.0,
            color: 0.0,
            size: 0.0,
            compared: 0,
            edge: 0,
        };
        let mut systems: Vec<(String, Arc<Sys>)> = Vec::new();
        for (g, lib) in game_systems() {
            for name in lib.names() {
                systems.push((format!("{g}/{name}"), lib.system(&name, None).unwrap()));
                // As effects draw them: a burst, a stream, params.
                let cmd = json!({"particles": name, "burst": 30, "rate": 25});
                systems.push((
                    format!("{g}/{name}+burst+rate"),
                    lib.system_for(&cmd).unwrap(),
                ));
            }
        }
        // Blocks no game uses yet.
        let extra = json!({
            "attrs": {"heat": 1.0, "tint": "#ff8000", "drift": [0, 0]},
            "spawn": [{"rate": [20, 40]}, {"burst": {"count": [3, 6], "at": 0.2, "repeat": 4, "every": 0.5}}],
            "init": [{"position": {"ring": [4, 9]}}, {"position": {"line": [-5, 0, 5, 2]}}, {"position": {"point": [1, 2]}},
                     {"velocity": {"radial": [10, 30]}}, {"velocity": {"angle": 0.5, "spread": 1, "speed": [5, 15]}},
                     {"life": [0.5, 2]}, {"size": [2, 8]}, {"rotation": [0, 3]}, {"spin": 1},
                     {"color": ["#ff0000", "#0000ff"]}, {"set": {"heat": [0.5, 1.0], "tint": ["#00ff00", "#ffffff"], "drift": [1, 2]}}],
            "update": [{"gravity": [3, 30]}, {"drag": [0.2, 2]}, {"orbit": [-1, 1]}, {"noise": {"strength": 4, "freq": 3}},
                       {"rate-of": {"heat": -0.4}},
                       {"size-over": {"by": "heat", "stops": [1, 3], "ease": "in-out-sine"}},
                       {"color-over": {"by": "speed", "lo": 0, "hi": 40, "stops": ["#ffffff", "#ff0000"], "ease": "out-expo"}},
                       {"alpha-over-life": [{"t": 0, "v": 0}, {"t": 0.2, "v": 1, "ease": "out-quad"}, {"t": 1, "v": 0, "ease": "in-circ"}]},
                       {"rot-over-life": {"stops": [0, 2], "ease": "in-out-expo"}},
                       {"kill": {"heat": 0.1}}],
            "output": [{"shape": {"kind": "rect", "alpha": "heat"}},
                       {"line": {"width": 2, "stretch": 0.1}},
                       {"sprite": {"image": "glow", "facing": "velocity", "size": [{"t": 0, "v": 1}, {"t": 1, "v": 3}]}}]
        });
        match Sys::from_json(&extra) {
            Ok(s) => systems.push(("extra".into(), Arc::new(s))),
            Err(e) => panic!("extra system: {e}"),
        }
        for (name, sys) in &systems {
            for (k, inst) in instances(sys).iter().enumerate() {
                for q in [1.0, 0.5] {
                    if gay_particles::gpu::plan(sys, inst).is_err() {
                        continue;
                    }
                    compare(
                        &ck,
                        &format!("{name} t {} q {q} (#{k})", inst.t),
                        sys,
                        inst,
                        q,
                        &mut worst,
                    );
                }
            }
        }
        eprintln!(
            "compared {} particles: worst position {:.2e} px, size {:.2e}, colour {:.2e}; {} at the edge of life",
            worst.compared, worst.pos, worst.size, worst.color, worst.edge
        );
        assert!(
            worst.compared > 1000,
            "only {} particles compared",
            worst.compared
        );
        assert!(
            worst.edge * 100 < worst.compared,
            "{} edge cases of {}",
            worst.edge,
            worst.compared
        );
    }

    /// Every game particle system drawn both ways, inside a turned and
    /// scaled group: the pictures agree but for edges (GPU circles are
    /// smooth discs, CPU ones polygons) and rounding.
    #[test]
    fn gpu_and_cpu_draw_the_same_pictures() {
        let instance = crate::gpu::instance();
        for (g, lib) in game_systems() {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("games")
                .join(&g);
            let Ok((mut gpu, _)) = pollster::block_on(crate::gpu::Gpu::new(
                &instance,
                None,
                None,
                dir.join("assets"),
            )) else {
                eprintln!("no GPU adapter: skipped");
                return;
            };
            let game = crate::game::Game::open(&dir, 1, crate::save::Saves::default()).unwrap();
            gpu.set_particles(&game.particles);
            let mut cells = Vec::new();
            for (i, name) in lib.names().iter().enumerate() {
                for (k, t) in [0.3, 1.1].into_iter().enumerate() {
                    let (x, y) = (60.0 + 120.0 * k as f64, 60.0 + 110.0 * i as f64);
                    cells.push(json!({"particles": name, "t": t, "seed": 3 + i, "x": x, "y": y, "burst": 40, "blend": "add"}));
                }
            }
            let view = [json!({"group": cells, "x": 20, "y": 10, "rot": 0.1, "scale": [1.1, 0.9]})];
            let size = (320, 120 * lib.names().len() as u32);
            let mut shots = Vec::new();
            for on in [false, true] {
                gpu.gpu_particles = on;
                shots.push(
                    gpu.render_to_image(size, [0.0, 0.0, 0.0, 1.0], view.iter(), None)
                        .unwrap(),
                );
            }
            let (a, b) = (&shots[0], &shots[1]);
            if let Ok(d) = std::env::var("GAY_PARTICLE_SHOTS") {
                a.save(format!("{d}/{g}-cpu.png")).unwrap();
                b.save(format!("{d}/{g}-gpu.png")).unwrap();
            }
            let (mut sum, mut off, mut lit) = (0u64, 0usize, 0usize);
            for (p, q) in a.pixels().zip(b.pixels()) {
                let d = (0..3)
                    .map(|c| (p[c] as i32 - q[c] as i32).unsigned_abs())
                    .max()
                    .unwrap();
                sum += d as u64;
                if d > 40 {
                    off += 1;
                }
                if p[0] > 20 || p[1] > 20 || p[2] > 20 {
                    lit += 1;
                }
            }
            let mean = sum as f64 / (a.width() * a.height()) as f64;
            eprintln!(
                "{g}: {lit} lit pixels, {off} differ by more than 40, mean difference {mean:.3}"
            );
            assert!(lit > 2000, "{g}: too little drawn ({lit} pixels)");
            // Small circles: their edges are most of what differs.
            assert!(off * 20 < lit, "{g}: {off} of {lit} pixels differ");
            assert!(mean < 1.0, "{g}: mean difference {mean}");
        }
    }

    /// Frame times of 100k sprites both ways through the whole renderer
    /// (`cargo test --release frame_times -- --ignored --nocapture`). On a
    /// software adapter (lavapipe) the "GPU" is the CPU too.
    #[test]
    #[ignore]
    fn frame_times() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("games/sparks");
        let instance = crate::gpu::instance();
        let (mut gpu, adapter) = pollster::block_on(crate::gpu::Gpu::new(
            &instance,
            None,
            None,
            dir.join("assets"),
        ))
        .unwrap();
        eprintln!("adapter: {:?}", adapter.get_info().name);
        for (name, look) in [
            (
                "sprites",
                json!([{"sprite": {"image": "glow", "blend": "add", "facing": "velocity"}}]),
            ),
            ("circles", json!([{"shape": "circle"}])),
        ] {
            gpu.set_particles(&json!({"probe": {
                "spawn": [{"rate": 100000}],
                "init": [{"position": {"circle": 20}}, {"velocity": {"speed": [30, 90]}}, {"life": [0.8, 1.2]}, {"size": 6}, {"spin": [-2, 2]}],
                "update": [{"gravity": 40}, {"drag": 0.5}, {"noise": {"strength": 6, "freq": 2}}, {"size-over-life": [1, 0.2]}, {"color-over-life": ["#fff3b0", "#ff9a3d", "#40101000"]}],
                "output": look}}));
            for on in [false, true] {
                gpu.gpu_particles = on;
                let mut ms = Vec::new();
                for i in 0..8 {
                    let view = [
                        json!({"particles": "probe", "t": 5.0 + i as f64 / 60.0, "seed": 1, "x": 240, "y": 160}),
                    ];
                    let t = std::time::Instant::now();
                    gpu.render_to_image((480, 320), [0.0, 0.0, 0.0, 1.0], view.iter(), None)
                        .unwrap();
                    ms.push(t.elapsed().as_secs_f64() * 1000.0);
                }
                ms.sort_by(f64::total_cmp);
                eprintln!(
                    "100k {name}, {}: {:.1} ms a frame (median of 8, with readback)",
                    if on { "GPU" } else { "CPU" },
                    ms[4]
                );
            }
        }
    }
}
