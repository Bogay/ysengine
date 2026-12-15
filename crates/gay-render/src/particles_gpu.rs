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
pub fn pipelines(device: &wgpu::Device, layout: &wgpu::PipelineLayout, format: wgpu::TextureFormat) -> [wgpu::RenderPipeline; draw::Blend::ALL.len()] {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("particles"),
        source: wgpu::ShaderSource::Wgsl(render_wgsl().into()),
    });
    draw::Blend::ALL.map(|blend| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("particles"),
            layout: Some(layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(crate::gpu::blend_state(blend)), write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    })
}
