//! TRIAL: indirect light from the sun's shadow maps (shaders/gi.wgsl).
use super::*;

const N: [usize; 3] = [32, 12, 32];
const SIZE: (u32, u32) = ((N[0] * N[1]) as u32, (N[2] * 12) as u32);
pub(super) const FLOATS: usize = 28;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

pub(super) struct State {
    raw: [wgpu::TextureView; 2],
    out: wgpu::TextureView,
    layout: wgpu::BindGroupLayout,
    step: wgpu::RenderPipeline,
    resolve: wgpu::RenderPipeline,
    at: [[i32; 3]; 2],
    spacing: [f32; 2],
    frame: u32,
    file: Option<wgpu::TextureView>,
}

fn texture(gpu: &Gpu, (width, height): (u32, u32), data: Option<&[u8]>) -> wgpu::TextureView {
    let d = wgpu::TextureDescriptor {
        label: Some("gi"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    };
    match data {
        Some(b) => gpu.device.create_texture_with_data(&gpu.queue, &d, wgpu::util::TextureDataOrder::LayerMajor, b),
        None => gpu.device.create_texture(&d),
    }
    .create_view(&Default::default())
}

fn env(k: &str) -> Option<String> { std::env::var(k).ok() }

impl State {
    fn new(gpu: &Gpu, three: &Three) -> State {
        let d = &gpu.device;
        let layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gi"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            }],
        });
        let src = format!("{COMMON_3D}{}{SUN_AT}{}", FINISH_3D, include_str!("shaders/gi.wgsl"));
        if let Err(e) = super::shaders::validate_wgsl(&src) { panic!("{e}") }
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("gi"), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let pl = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("gi"), bind_group_layouts: &[Some(&three.layout), Some(&layout)], ..Default::default() });
        let pipe = |fs: &str| {
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("gi"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_gi"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fs), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format: FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        // A file of the same numbers worked out elsewhere: GI_FILE=w,h,path (a grid, or a picture with GI_REF).
        let file = env("GI_FILE").map(|s| {
            let p: Vec<&str> = s.splitn(3, ',').collect();
            texture(gpu, (p[0].parse().unwrap(), p[1].parse().unwrap()), Some(&std::fs::read(p[2]).unwrap()))
        });
        State { raw: [texture(gpu, SIZE, None), texture(gpu, SIZE, None)], out: texture(gpu, SIZE, None), step: pipe("fs_gi"), resolve: pipe("fs_gi_out"), layout, at: [[0; 3]; 2], spacing: [0.0; 2], frame: 0, file }
    }
}

/// Where the two grids stand for this camera, in whole steps.
fn places(c: &crate::mesh::Camera, spacing: [f32; 2]) -> [[i32; 3]; 2] {
    let d: Vec<f32> = (0..3).map(|i| c.target[i] - c.pos[i]).collect();
    let len = d.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-3);
    std::array::from_fn(|l| {
        let s = spacing[l];
        // In front of the camera, so that it stands near one side.
        let go = (s * N[0] as f32 * 0.36).min(len.max(s * 6.0));
        std::array::from_fn(|i| {
            let mid = c.pos[i] + d[i] / len * go;
            let share = if i == 1 { 0.4 } else { 0.5 };
            (mid / s - N[i] as f32 * share).round() as i32
        })
    })
}

impl Gpu {
    pub(super) fn gi_pass(&self, enc: &mut wgpu::CommandEncoder, three: &Three, scene: &draw::Scene3d, head: &[u8], sun_map: &wgpu::TextureView, sky: Option<&wgpu::TextureView>) -> (Option<wgpu::TextureView>, [f32; FLOATS]) {
        let mut g = [0.0; FLOATS];
        let Some(k) = scene.light.gi else { return (None, g) };
        if k[2] < 0.0 {
            g[20..23].copy_from_slice(&k[3..6]);
            g[24] = 3.0;
            return (None, g);
        }
        let mut lock = three.gi.lock().unwrap();
        let st = lock.get_or_insert_with(|| State::new(self, three));
        let spacing = [k[0], k[1]];
        let at = places(&scene.camera, spacing);
        let far = (0..2).any(|l| (0..3).any(|i| (at[l][i] - st.at[l][i]).abs() > 10));
        let reset = st.frame == 0 || st.spacing != spacing || far;
        if reset { st.frame = 0 }
        let fill = |st: &State, reset: bool, shift: bool| {
            let mut g = [0.0; FLOATS];
            for l in 0..2 {
                for i in 0..3 {
                    g[l * 4 + i] = at[l][i] as f32 * spacing[l];
                    g[8 + l * 4 + i] = if shift { (at[l][i] - st.at[l][i]) as f32 } else { 0.0 };
                }
                g[l * 4 + 3] = spacing[l];
                g[8 + l * 4 + 3] = if reset { 1.0 } else { 0.0 };
            }
            g[16..20].copy_from_slice(&[N[0] as f32, N[1] as f32, N[2] as f32, st.frame as f32]);
            g[20..24].copy_from_slice(&[k[3], k[4], k[5], k[2]]);
            g[24] = if env("GI_REF").is_some() { 2.0 } else { 1.0 };
            g
        };
        if let Some(f) = &st.file {
            return (Some(f.clone()), fill(st, false, false));
        }
        let rounds = if reset { env("GI_WARM").and_then(|x| x.parse().ok()).unwrap_or(48) } else { 1 };
        for r in 0..rounds {
            let floats = fill(st, reset && r == 0, r == 0 && !reset);
            let uniform = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("gi"), contents: &[head, bytemuck::cast_slice(&floats)].concat(), usage: wgpu::BufferUsages::UNIFORM });
            let bind = |gi: &wgpu::TextureView| self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gi"),
                layout: &three.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(sun_map) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&three.shadow_samp) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(sky.unwrap_or(&self.clear_view)) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&self.wrap_samplers[3]) },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&self.clear_view) },
                    wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(gi) },
                ],
            });
            let raw = |v: &wgpu::TextureView| self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("gi raw"), layout: &st.layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(v) }] });
            for (target, from, gi, pipe) in [(&st.raw[1], &st.raw[0], &st.out, &st.step), (&st.out, &st.raw[1], &self.clear_view, &st.resolve)] {
                let (b, rb) = (bind(gi), raw(from));
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("gi"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: target, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })],
                    timestamp_writes: self.pass_timing(),
                    ..Default::default()
                });
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, &b, &[]);
                pass.set_bind_group(1, &rb, &[]);
                pass.draw(0..3, 0..1);
            }
            st.raw.swap(0, 1);
            st.frame += 1;
        }
        st.at = at;
        st.spacing = spacing;
        g = fill(st, false, false);
        (Some(st.out.clone()), g)
    }
}

/// The scene's lit triangles and lights for the baker: 64 head floats, then 16 a triangle:
/// 9 of places, 3 of colour, 3 of own light, 1 spare.
pub(super) fn dump(gpu: &Gpu, scene: &draw::Scene3d, u: &[f32], path: &std::ffi::OsStr) {
    let c = &scene.camera;
    let l = &scene.light;
    let mut out: Vec<f32> = Vec::new();
    out.extend(c.pos);
    out.extend(c.target);
    out.extend([c.fov, c.near]);
    out.extend(l.dir);
    out.extend(l.color);
    out.extend(l.ambient);
    let sky = c.sky.map_or([[0.0; 3]; 3], |s| [s.top, s.horizon, s.bottom]);
    sky.iter().for_each(|s| out.extend(s));
    out.push(l.ambient_sky.unwrap_or(0.0));
    let gi = l.gi.unwrap_or_default();
    out.extend(gi);
    for (k, p) in places(c, [gi[0], gi[1]]).iter().enumerate() {
        out.extend(p.map(|x| x as f32 * gi[k]));
    }
    out.push(u[31]);
    out.resize(64, 0.0);
    out.extend(&u[44..44 + 64 * 12]);
    for d in &scene.draws {
        let Some(m) = gpu.meshes.get(d.mesh as usize).and_then(|m| m.cpu.clone()) else { continue };
        if d.billboard.is_some() || d.ribbon.is_some() || d.tint[3] < 0.99 || d.blend != draw::Blend::Alpha || d.shader.is_some() { continue }
        let xf = |v: [f32; 3]| -> [f32; 3] { std::array::from_fn(|i| d.model[i] * v[0] + d.model[4 + i] * v[1] + d.model[8 + i] * v[2] + d.model[12 + i]) };
        let range = match d.range { Some([a, n]) => a as usize..(a + n) as usize, None => 0..m.indices.len() };
        for t in m.indices[range].chunks_exact(3) {
            let v = [0, 1, 2].map(|i| &m.verts[t[i] as usize]);
            if v[0].color[3] < 0.99 { continue }
            v.iter().for_each(|v| out.extend(xf(v.pos)));
            let col: [f32; 3] = std::array::from_fn(|i| (v[0].color[i] + v[1].color[i] + v[2].color[i]) / 3.0 * d.tint[i]);
            let (a, e) = if d.unlit { ([0.0; 3], col) } else { (col, [0.0; 3]) };
            out.extend(a);
            out.extend(e);
            out.push(if d.texture > 1 { 1.0 } else { 0.0 });
        }
    }
    std::fs::write(path, bytemuck::cast_slice::<f32, u8>(&out)).unwrap();
}
