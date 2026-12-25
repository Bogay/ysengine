//! 3D: particle programs, meshes, the 3D pass, shadows, and rendering to an image.

use super::*;

impl Gpu {
    /// The GPU particle batches' programs in one uniform buffer, one aligned
    /// slot each, and each batch's offset into it (by batch index); None
    /// when the frame has none. Makes the particle pipelines the first time.
    pub(super) fn particle_programs(&mut self, batches: &[Batch]) -> Option<(wgpu::BindGroup, Vec<u32>)> {
        if batches.iter().all(|b| b.particles.is_none()) {
            return None;
        }
        if self.particle_gpu.is_none() {
            let layout = crate::particles_gpu::program_layout(&self.device);
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("particles"),
                bind_group_layouts: &[Some(&self.uniform_layout), Some(&self.tex_layout), Some(&layout)],
                ..Default::default()
            });
            let pipelines = crate::particles_gpu::pipelines(&self.device, &pl, self.draw_format);
            let indices = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("particle quad"),
                contents: bytemuck::cast_slice(&crate::particles_gpu::INDICES),
                usage: wgpu::BufferUsages::INDEX,
            });
            self.particle_gpu = Some(ParticleGpu { pipelines, layout, indices, programs: None });
        }
        let size = crate::particles_gpu::PROGRAM_SIZE;
        let stride = (self.device.limits().min_uniform_buffer_offset_alignment as u64).max(size);
        let n = batches.iter().filter(|b| b.particles.is_some()).count() as u64;
        let mut data = vec![0u8; (stride * n) as usize];
        let mut offsets = vec![0u32; batches.len()];
        let mut k = 0u64;
        for (i, b) in batches.iter().enumerate() {
            if let Some(p) = &b.particles {
                let at = (stride * k) as usize;
                let bytes: &[u8] = bytemuck::cast_slice(&p.words);
                data[at..at + bytes.len()].copy_from_slice(bytes);
                offsets[i] = (stride * k) as u32;
                k += 1;
            }
        }
        let pg = self.particle_gpu.as_mut().unwrap();
        let need = data.len() as u64;
        if pg.programs.as_ref().is_none_or(|p| p.2 < need) {
            // Room for twice as many, so a growing effect doesn't remake it every frame.
            let cap = need.next_power_of_two().max(stride * 4);
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("particle programs"),
                size: cap,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("particle programs"),
                layout: &pg.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &buf, offset: 0, size: wgpu::BufferSize::new(size) }),
                }],
            });
            pg.programs = Some((buf, bind, cap));
        }
        let (buf, bind, _) = pg.programs.as_ref().unwrap();
        self.queue.write_buffer(buf, 0, &data);
        Some((bind.clone(), offsets))
    }

    /// The 3D pipeline, made on first use so 2D games never build it.
    pub(super) fn three(&mut self) -> &mut Three {
        if self.three.is_none() {
            let device = &self.device;
            let uniform = wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            };
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("3d"),
                entries: &[
                    uniform,
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    // The opaque meshes' packed depth (`depth_copy`), for shaders that read it.
                    wgpu::BindGroupLayoutEntry {
                        binding: 5,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });
            let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("shadow"), entries: &[uniform] });
            let shadow_pipe = shadow_pipeline(device, &shadow_layout);
            let no_shadow = shadow_texture(device, [1, 1]);
            let shadow_samp = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("shadow"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                compare: Some(wgpu::CompareFunction::LessEqual),
                ..Default::default()
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("3d"),
                bind_group_layouts: &[Some(&layout), Some(&self.tex_layout)],
                ..Default::default()
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("3d"),
                source: wgpu::ShaderSource::Wgsl(format!("{COMMON_3D}{VS_3D}{FINISH_3D}{DEFAULT_FS_3D}").into()),
            });
            let pipelines = pipelines_3d(device, &pl, &module, self.draw_format, false);
            let default_layout = pl;
            let shader_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("3d shaders"),
                bind_group_layouts: &[Some(&layout), Some(&self.tex_layout), Some(&self.params_layout)],
                ..Default::default()
            });
            let image_shader_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("3d shaders with images"),
                bind_group_layouts: &[Some(&layout), Some(&self.tex_layout), Some(&self.params_layout), Some(&self.image_layout)],
                ..Default::default()
            });
            let sky_pipe = sky_pipeline(device, &layout, self.draw_format);
            self.three = Some(Three {
                pipelines,
                layout,
                depth: None,
                shader_layout,
                image_shader_layout,
                shaders: HashMap::new(),
                modules: HashMap::new(),
                default_module: module,
                default_layout,
                culled: HashMap::new(),
                shadow: None,
                no_shadow,
                shadow_samp,
                shadow_pipe,
                shadow_layout,
                sky_pipe,
            });
        }
        self.three.as_mut().unwrap()
    }

    /// The 3D pipeline, a depth buffer the size of the target, and the
    /// pipelines of every `defshader` shader that can draw meshes. They are
    /// all built the first time a frame draws in 3D (and again after the
    /// shaders change), not when a draw first uses one, so a shader's first
    /// draw later on doesn't stall the frame it appears in.
    /// `shadow` is the size of the biggest shadow map the frame's scenes ask
    /// for, and the most cascades.
    /// `culled` lists the (shader, blend index, cull) of the frame's draws
    /// that leave faces out: their pipelines are made here, once.
    pub(super) fn prepare_3d(&mut self, target_size: (u32, u32), shadow: Option<(u32, usize)>, culled: &[(Option<u32>, usize, draw::Cull)]) {
        let t0 = std::time::Instant::now();
        let piped = self.pipes.on();
        if piped {
            self.want_3d(culled);
        }
        let device = self.device.clone();
        let format = self.draw_format;
        let mut sources: Vec<(u32, String, bool, bool)> = self
            .shaders3d
            .iter()
            .filter(|_| !piped)
            .filter(|(id, _)| self.three.as_ref().is_none_or(|t| !t.shaders.contains_key(*id)))
            .filter_map(|(id, (_, src))| Some((*id, src.as_ref().ok()?.clone(), self.shader_images.contains_key(id), self.each_shaders.contains_key(id))))
            .collect();
        sources.sort_unstable_by_key(|s| s.0);
        let n = sources.len();
        let three = self.three();
        for (id, src, images, each) in sources {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("3d shader"), source: wgpu::ShaderSource::Wgsl(src.into()) });
            let pipes = pipelines_3d(&device, if images { &three.image_shader_layout } else { &three.shader_layout }, &module, format, each);
            three.shaders.insert(id, pipes);
            three.modules.insert(id, (module, images, each));
        }
        for &key in culled {
            if three.culled.contains_key(&key) || (piped && key.0.is_some()) {
                continue;
            }
            let (module, layout, each) = match key.0 {
                None => (&three.default_module, &three.default_layout, false),
                Some(id) => match three.modules.get(&id) {
                    Some((m, images, each)) => (m, if *images { &three.image_shader_layout } else { &three.shader_layout }, *each),
                    // A shader without a mesh module: refused when parsed.
                    None => continue,
                },
            };
            let pipe = pipeline_3d(&device, layout, module, format, draw::Blend::ALL[key.1], key.2, each);
            three.culled.insert(key, pipe);
        }
        if n > 0 {
            self.pipes.note(&format!("prepare_3d: {n} shaders"), t0);
        }
        let three = self.three.as_mut().unwrap();
        if three.depth.as_ref().map(|d| d.1) != Some(target_size) {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("depth"),
                size: wgpu::Extent3d { width: target_size.0, height: target_size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                // TEXTURE_BINDING: `copy_depth` reads it.
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            three.depth = Some((tex.create_view(&Default::default()), target_size));
        }
        // The shadow maps, as big as the biggest a scene asks for (kept, so a
        // game that turns shadows off and on doesn't remake them).
        if let Some((size, n)) = shadow {
            let grid = cascade_grid(n);
            let size = size.min(device.limits().max_texture_dimension_2d / grid[0]);
            if three.shadow.as_ref().is_none_or(|s| s.size < size || s.grid[0] < grid[0] || s.grid[1] < grid[1]) {
                let view = shadow_texture(&device, [size * grid[0], size * grid[1]]);
                three.shadow = Some(SunMaps { view, size, grid });
            }
        }
    }

    /// Draw a scene's meshes over `target` with a fresh depth buffer (after
    /// `prepare_3d`), inside the `scissor` box (physical pixels).
    pub(super) fn draw_3d(
        &self,
        enc: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        [vx, vy, vw, vh]: [f32; 4],
        [sx, sy, sw, sh]: [u32; 4],
        logical: (u32, u32),
        scene: &draw::Scene3d,
        keep_depth: bool,
    ) {
        let vp = scene.view_proj(logical);
        let l = &scene.light;
        // U3 in COMMON_3D: every member a vec4 (or a mat4), so std140 packs
        // them with no gaps.
        let mut u = [0.0f32; U3_FLOATS];
        u[..16].copy_from_slice(&vp);
        u[16..19].copy_from_slice(&l.dir);
        u[20..23].copy_from_slice(&l.color);
        u[24..27].copy_from_slice(&l.ambient);
        let points = scene.point_lights();
        u[28..31].copy_from_slice(&scene.camera.pos);
        u[31] = points.len() as f32;
        if let Some(f) = scene.camera.fog {
            u[32..35].copy_from_slice(&f.color);
            u[35] = 1.0;
            (u[36], u[37]) = (f.near, f.far);
        }
        if let Some(cut) = scene.cut_y {
            (u[38], u[39]) = (cut, 1.0);
        }
        if scene.face_shade {
            u[19] = 1.0;
        }
        if let Some(plane) = scene.camera.clip {
            u[40..44].copy_from_slice(&plane);
        }
        for (k, p) in points.iter().enumerate() {
            let at = 44 + k * 8;
            u[at..at + 3].copy_from_slice(&p.pos);
            u[at + 3] = p.range;
            u[at + 4..at + 7].copy_from_slice(&p.color);
        }
        let sky = scene.camera.sky;
        if let Some(f) = scene.camera.fog
            && f.sky
            && sky.is_some()
        {
            u[U3_FLOATS - U3_DEPTH - U3_SKY + 16 + 4 + 3] = 1.0;
        }
        // The sky's image: its smooth copy (made by `draw_batches`) when it
        // has one, so `ambient: sky` can read a blurred mip level.
        let mut sky_view = None;
        if let Some(sk) = sky {
            let at = U3_FLOATS - U3_DEPTH - U3_SKY;
            u[at..at + 16].copy_from_slice(&invert4(&vp).unwrap_or(crate::mesh::IDENTITY));
            u[at + 16..at + 19].copy_from_slice(&sk.top);
            u[at + 19] = 1.0;
            u[at + 20..at + 23].copy_from_slice(&sk.horizon);
            u[at + 24..at + 27].copy_from_slice(&sk.bottom);
            if let (Some(k), false) = (l.ambient_sky, scene.face_shade) {
                u[at + 27] = k;
            }
            if let Some(id) = sk.image {
                let smooth = self.textures.get(id as usize).and_then(|t| Some((t.smooth.as_ref()?.as_ref()?.1.clone(), t.w.max(t.h))));
                let levels = smooth.as_ref().map_or(1.0, |(_, side)| side.max(1.0).log2().floor() + 1.0);
                if let Some(view) = smooth.map(|s| s.0).or_else(|| self.tex_view(id)) {
                    sky_view = Some(view);
                    u[at + 28..at + 31].copy_from_slice(&[1.0, levels, sk.turn]);
                }
            }
        }
        let at = U3_FLOATS - U3_DEPTH - U3_SKY - U3_SHADOW - 4;
        u[at] = logical.0 as f32;
        u[at + 1] = logical.1 as f32;
        u[at + 2] = self.time;
        // Opaque meshes near to far, then see-through ones, then billboards
        // far to near; what can't show is left out (`Scene3d::plan`).
        // A shader with a vertex part moves the vertices anywhere: no bounds,
        // so its draws are never culled.
        let warps = |d: &draw::Draw3d| d.shader.as_ref().is_some_and(|s| self.warping.contains(&s.0));
        let plan = scene.plan(logical, |d| draw::DrawInfo { bounds: self.cull_bounds(d), see_through: self.see_through(d) });
        if plan.is_empty() && sky.is_none() {
            return;
        }
        // Shaders that read the opaque meshes' depth: the frame is drawn in
        // two passes, the plan's opaque meshes (and the sky) first, then
        // everything with a shader, see-through or billboards, which sees
        // the first pass's depth, packed by `copy_depth` in between. Only
        // when a drawn shader reads it (`reads_opaque_depth`).
        let reads = |d: &draw::Draw3d| d.shader.as_ref().is_some_and(|s| self.depth_shaders.contains(&s.0));
        let two_pass = self.depth_copy.is_some() && plan.iter().any(|&(i, _)| reads(&scene.draws[i]));
        // Every draw with a shader is after the opaque ones (`Draw3d::is_opaque`).
        let split = if two_pass { plan.iter().position(|&(i, _)| !scene.draws[i].is_opaque(self.see_through(&scene.draws[i]))).unwrap_or(plan.len()) } else { plan.len() };
        if two_pass {
            let at = U3_FLOATS - U3_DEPTH - U3_SKY;
            u[at..at + 16].copy_from_slice(&invert4(&vp).unwrap_or(crate::mesh::IDENTITY));
            let at = U3_FLOATS - U3_DEPTH;
            u[at..at + 4].copy_from_slice(&[vx, vy, vw, vh]);
            let f = post_cam(&scene.camera, &vp);
            u[at + 4..at + 8].copy_from_slice(&f[36..40]);
        }
        let instances: Vec<Instance> = plan
            .iter()
            .map(|&(i, model)| {
                let d = &scene.draws[i];
                let n = crate::mesh::normal_matrix(&model);
                let col = |i: usize, w: f32| [n[i][0], n[i][1], n[i][2], w];
                Instance {
                    model,
                    normal: [col(0, if d.unlit { 1.0 } else { 0.0 } + if d.fog { 0.0 } else { 2.0 }), col(1, d.uv_offset[0]), col(2, d.uv_offset[1])],
                    tint: d.tint,
                    uv_rect: d.uv_rect,
                }
            })
            .collect();
        // Each draw's own params, for the shaders that take them.
        let each_of = |i: usize| {
            let sh = scene.draws[i].shader.as_deref()?;
            let list = self.each_shaders.get(&sh.0)?;
            Some(scene.draws[i].each.unwrap_or_else(|| draw::ShaderParam::shared_each(list, &sh.1)))
        };
        let ebuf = plan.iter().any(|&(i, _)| each_of(i).is_some()).then(|| {
            let each: Vec<[f32; draw::MAX_EACH]> = plan.iter().map(|&(i, _)| each_of(i).unwrap_or_default()).collect();
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("3d each params"),
                contents: bytemuck::cast_slice(&each),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        // Ribbons' strips for this camera, in one vertex and index buffer:
        // each one's (first index, index count) by its place in the plan.
        let mut strips: Vec<Option<(u32, u32)>> = vec![None; plan.len()];
        let (mut rverts, mut ridx) = (Vec::new(), Vec::new());
        for (k, &(i, _)) in plan.iter().enumerate() {
            if let Some(r) = &scene.draws[i].ribbon {
                let (v, ix) = crate::mesh::ribbon_strip(&scene.camera, r);
                let base = rverts.len() as u32;
                strips[k] = Some((ridx.len() as u32, ix.len() as u32));
                ridx.extend(ix.into_iter().map(|x| x + base));
                rverts.extend(v);
            }
        }
        let ribbon_bufs = (!ridx.is_empty()).then(|| {
            let vb = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("ribbons"),
                contents: bytemuck::cast_slice(&crate::mesh::gpu_verts_unwelded(&rverts)),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let ib = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("ribbon indices"),
                contents: bytemuck::cast_slice(&ridx),
                usage: wgpu::BufferUsages::INDEX,
            });
            (vb, ib)
        });
        let ibuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3d instances"),
            contents: bytemuck::cast_slice(&instances),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let three = self.three.as_ref().unwrap();
        let mut sun_map = &three.no_shadow;
        if let (Some(sh), Some(maps), false) = (l.shadows, &three.shadow, scene.face_shade) {
            let sh = crate::mesh::Shadows { size: maps.size, ..sh };
            let views = crate::mesh::sun_shadow_views(&scene.camera, scene.aspect(logical), l.dir, &sh);
            let at = U3_FLOATS - U3_DEPTH - U3_SKY - U3_SHADOW;
            let (tiles, tail) = (at + 16 * crate::mesh::MAX_CASCADES, at + 20 * crate::mesh::MAX_CASCADES);
            let [cols, rows] = maps.grid.map(|n| n as f32);
            for (i, v) in views.iter().enumerate() {
                u[at + 16 * i..at + 16 * i + 16].copy_from_slice(&v.vp);
                // Depth bias and normal offset of a texel and a half: no acne on lit faces,
                // and shadows that still meet what casts them.
                let [x, y] = [i as u32 % maps.grid[0], i as u32 / maps.grid[0]];
                u[tiles + 4 * i..tiles + 4 * i + 4].copy_from_slice(&[x as f32 / cols, y as f32 / rows, 1.5 * v.texel / v.range, 1.5 * v.texel]);
            }
            u[tail..tail + 6].copy_from_slice(&[views.len() as f32, 1.0 / maps.size as f32, sh.soft, 0.0, 1.0 / cols, 1.0 / rows]);
            self.draw_shadow(enc, three, maps, &views, scene, &warps);
            sun_map = &maps.view;
        }
        let uniform = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3d"),
            contents: bytemuck::cast_slice(&u),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        // Group 0 for the first pass (and the only one without a shader that
        // reads depth): binding 5 is a white texel, so depth reads as far.
        let white = self.tex_view(draw::WHITE_TEXTURE);
        let make_bind = |depth: &wgpu::TextureView| self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("3d"),
            layout: &three.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(sun_map) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&three.shadow_samp) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(sky_view.as_ref().unwrap_or(&self.clear_view)) },
                // Linear, repeating across (`wrap_index(true, [true, false])`).
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&self.wrap_samplers[3]) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(depth) },
            ],
        });
        let bind = make_bind(white.as_ref().unwrap_or(&self.clear_view));
        let depth_bind = if two_pass { self.depth_copy.as_ref().and_then(|t| t.view.as_ref()).map(&make_bind) } else { None };
        // A run of draws of one mesh with one image, sampler, blend and
        // shader is one instanced call: a batch's items, or single commands
        // that sort next to each other. A ribbon is a call of its own.
        let state = |k: usize| {
            let d = &scene.draws[plan[k].0];
            let one = if d.ribbon.is_some() { k } else { usize::MAX };
            (d.mesh, d.range, d.cull.under(&plan[k].1), d.texture, d.linear, wrap_index(d.linear, d.repeat), d.blend, one, d.shader.as_deref(), k >= split)
        };
        let mut runs = Vec::new();
        let mut start = 0;
        while start < plan.len() {
            let mut end = start + 1;
            while end < plan.len() && state(end) == state(start) {
                end += 1;
            }
            runs.push((start, end));
            start = end;
        }
        // Each shader run's params in an aligned slot of one buffer.
        let stride = (self.device.limits().min_uniform_buffer_offset_alignment as u64).max(PARAMS_SIZE);
        let shaded: Vec<usize> = runs.iter().enumerate().filter(|(_, r)| scene.draws[plan[r.0].0].shader.is_some()).map(|(i, _)| i).collect();
        let mut slot_of = vec![0u32; runs.len()];
        let pbind = (!shaded.is_empty()).then(|| {
            let mut data = vec![0u8; (stride * shaded.len() as u64) as usize];
            for (k, &i) in shaded.iter().enumerate() {
                let sh = scene.draws[plan[runs[i].0].0].shader.as_deref().unwrap();
                let at = (stride * k as u64) as usize;
                let bytes: &[u8] = bytemuck::cast_slice(&sh.1);
                data[at..at + bytes.len()].copy_from_slice(bytes);
                slot_of[i] = (stride * k as u64) as u32;
            }
            let buf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("3d shader params"), contents: &data, usage: wgpu::BufferUsages::UNIFORM });
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("3d shader params"),
                layout: &self.params_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &buf, offset: 0, size: wgpu::BufferSize::new(PARAMS_SIZE) }),
                }],
            })
        });
        // Group 3 for runs whose shader reads images by name.
        let ibinds: Vec<Option<wgpu::BindGroup>> = runs
            .iter()
            .map(|r| {
                let sh = scene.draws[plan[r.0].0].shader.as_deref()?;
                self.shader_images.contains_key(&sh.0).then(|| self.image_bind(None, &sh.2))
            })
            .collect();
        let stages = if two_pass && depth_bind.is_some() { 2 } else { 1 };
        let first_late = runs.iter().position(|r| r.0 >= split).unwrap_or(runs.len());
        for stage in 0..stages {
            let (first, last) = (stage == 0, stage + 1 == stages);
            let run_range = match (stages, first) {
                (1, _) => 0..runs.len(),
                (_, true) => 0..first_late,
                (_, false) => first_late..runs.len(),
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("3d"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &three.depth.as_ref().unwrap().0,
                    // Kept for `copy_depth` when a post reads it.
                    depth_ops: Some(wgpu::Operations {
                        load: if first { wgpu::LoadOp::Clear(1.0) } else { wgpu::LoadOp::Load },
                        store: if keep_depth || !last { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: self.pass_timing(),
                ..Default::default()
            });
            pass.set_viewport(vx, vy, vw, vh, 0.0, 1.0);
            pass.set_scissor_rect(sx, sy, sw, sh);
            pass.set_bind_group(0, if first { &bind } else { depth_bind.as_ref().unwrap() }, &[]);
            if sky.is_some() && first {
                pass.set_pipeline(&three.sky_pipe);
                pass.draw(0..3, 0..1);
            }
            if !plan.is_empty() {
                pass.set_vertex_buffer(1, ibuf.slice(..));
            }
            if let Some(b) = &ebuf {
                pass.set_vertex_buffer(2, b.slice(..));
            }
            let mut pipeline = None;
            for i in run_range {
                let (start, end) = runs[i];
                let d = &scene.draws[plan[start].0];
                let cull = d.cull.under(&plan[start].1);
                let key = (d.shader.as_ref().map(|b| b.0), d.blend, cull);
                if pipeline != Some(key) {
                    let pipe = match (key.0, cull) {
                        (_, draw::Cull::Back | draw::Cull::Front) => three.culled.get(&(key.0, d.blend.index(), cull)),
                        (None, _) => Some(&three.pipelines[d.blend.index()]),
                        (Some(_), _) if self.pipes.on() => three.culled.get(&(key.0, d.blend.index(), cull)),
                        (Some(id), _) => three.shaders.get(&id).map(|p| &p[d.blend.index()]),
                    };
                    // A shader without a mesh module was refused when parsed.
                    let Some(pipe) = pipe else { continue };
                    pass.set_pipeline(pipe);
                    pipeline = Some(key);
                }
                if let (Some(_), Some(pb)) = (key.0, &pbind) {
                    pass.set_bind_group(2, pb, &[slot_of[i]]);
                }
                if let Some(ib) = &ibinds[i] {
                    pass.set_bind_group(3, ib, &[]);
                }
                pass.set_bind_group(1, self.tex_bind3d(d), &[]);
                if let (Some((first, count)), Some((vb, ib))) = (strips[start], &ribbon_bufs) {
                    pass.set_vertex_buffer(0, vb.slice(..));
                    pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(first..first + count, 0, start as u32..end as u32);
                    continue;
                }
                let Some(m) = self.meshes.get(d.mesh as usize) else { continue };
                if let Some((vb, ib)) = &m.buffers {
                    pass.set_vertex_buffer(0, vb.slice(..));
                    pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(index_range(d.range, m.count), 0, start as u32..end as u32);
                }
            }
            drop(pass);
            if first && stages == 2 {
                self.copy_depth(enc);
            }
        }
    }

    /// Does a mesh shader drawn in `scene` read the opaque meshes' depth
    /// (`depth`, `world-at`, `screen-pos`)? Then `draw_3d` draws in two passes
    /// and the frame needs the depth pack's texture (`prepare_depth_copy`).
    pub(super) fn reads_opaque_depth(&self, scene: &draw::Scene3d) -> bool {
        !self.depth_shaders.is_empty() && scene.draws.iter().any(|d| d.shader.as_ref().is_some_and(|s| self.depth_shaders.contains(&s.0)))
    }

    /// Draw what casts the sun's shadow into its maps, one tile a view: the opaque, lit
    /// meshes (not billboards, ribbons, glows, see-through or vertex-moving ones) that
    /// reach the map's view, all of them, not only those the camera sees (but only the
    /// `lod` band the camera is in).
    fn draw_shadow(&self, enc: &mut wgpu::CommandEncoder, three: &Three, maps: &SunMaps, views: &[crate::mesh::SunView], scene: &draw::Scene3d, warps: &dyn Fn(&draw::Draw3d) -> bool) {
        let casts = |d: &&draw::Draw3d| {
            let self_lit = d.shader.as_ref().is_some_and(|s| self.sun_shaders.contains(&s.0));
            d.in_band(scene.camera.pos) && d.billboard.is_none() && d.ribbon.is_none() && d.blend == draw::Blend::Alpha && (!d.unlit || self_lit) && !warps(d) && !self.see_through(d)
        };
        // (map, mesh, part), and where it is drawn.
        type Caster = ((usize, u32, Option<[u32; 2]>), Instance);
        let mut casters: Vec<Caster> = Vec::new();
        for d in scene.draws.iter().filter(casts) {
            let Some(m) = self.meshes.get(d.mesh as usize).filter(|m| m.buffers.is_some()) else { continue };
            for (k, v) in views.iter().enumerate() {
                if !crate::mesh::outside_view(&crate::mesh::mul(&v.vp, &d.model), m.bounds.0, m.bounds.1) {
                    casters.push(((k, d.mesh, d.range), Instance { model: d.model, normal: [[0.0; 4]; 3], tint: [0.0; 4], uv_rect: [0.0; 4] }));
                }
            }
        }
        // Same meshes next to each other, so each mesh is one instanced call a map.
        casters.sort_by_key(|c| c.0);
        let instances: Vec<Instance> = casters.iter().map(|c| c.1).collect();
        let binds: Vec<wgpu::BindGroup> = views
            .iter()
            .map(|v| {
                let uniform = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("shadow"), contents: bytemuck::cast_slice(&v.vp), usage: wgpu::BufferUsages::UNIFORM });
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("shadow"),
                    layout: &three.shadow_layout,
                    entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
                })
            })
            .collect();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &maps.view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        if instances.is_empty() {
            return;
        }
        let ibuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("shadow instances"), contents: bytemuck::cast_slice(&instances), usage: wgpu::BufferUsages::VERTEX });
        pass.set_pipeline(&three.shadow_pipe);
        pass.set_vertex_buffer(1, ibuf.slice(..));
        let mut start = 0;
        while start < casters.len() {
            let key @ (k, mesh, range) = casters[start].0;
            let mut end = start + 1;
            while end < casters.len() && casters[end].0 == key {
                end += 1;
            }
            if start == 0 || casters[start - 1].0.0 != k {
                let [x, y] = [k as u32 % maps.grid[0] * maps.size, k as u32 / maps.grid[0] * maps.size];
                pass.set_viewport(x as f32, y as f32, maps.size as f32, maps.size as f32, 0.0, 1.0);
                pass.set_scissor_rect(x, y, maps.size, maps.size);
                pass.set_bind_group(0, &binds[k], &[]);
            }
            let m = &self.meshes[mesh as usize];
            if let Some((vb, ib)) = &m.buffers {
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(index_range(range, m.count), 0, start as u32..end as u32);
            }
            start = end;
        }
    }

    /// Render offscreen and return RGBA8 pixels (for screenshots / tests).
    pub fn render_to_image<'v, N: crate::node::Node<'v>>(
        &mut self,
        size: (u32, u32),
        background: [f32; 4],
        view: impl IntoIterator<Item = N>,
        overlay: Option<&str>,
    ) -> Result<image::RgbaImage> {
        self.render_to_image_at(size, size, background, view, overlay)
    }

    /// Render the `logical` canvas offscreen into an image of `size` pixels,
    /// as a window of that size would show it: shapes, text and 3D are drawn
    /// at `size`, sprites are sampled up with the game's filter (`shot --scale`).
    pub fn render_to_image_at<'v, N: crate::node::Node<'v>>(
        &mut self,
        logical: (u32, u32),
        size: (u32, u32),
        background: [f32; 4],
        view: impl IntoIterator<Item = N>,
        overlay: Option<&str>,
    ) -> Result<image::RgbaImage> {
        let limits = self.device.limits();
        let max = limits.max_texture_dimension_2d;
        anyhow::ensure!(
            size.0 <= max && size.1 <= max,
            "an image of {} x {} is larger than this GPU allows ({max} x {max})",
            size.0,
            size.1
        );
        // The pixels come back through one buffer, which has its own limit.
        let row = (size.0 * 4).div_ceil(256) * 256;
        anyhow::ensure!(
            row as u64 * size.1 as u64 <= limits.max_buffer_size,
            "an image of {} x {} is larger than this GPU can read back ({} MiB at most)",
            size.0,
            size.1,
            limits.max_buffer_size >> 20
        );
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view_tex = tex.create_view(&Default::default());
        // The image's aspect is the canvas's (up to rounding): fill it exactly.
        let saved = self.scaling;
        if size != logical {
            self.scaling = Scaling::Stretch;
        }
        let problems = self.render(&view_tex, size, logical, background, view, overlay);
        self.scaling = saved;
        for p in problems {
            gay_formats::note!("draw: {p}");
        }
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: row as u64 * size.1 as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| anyhow!("{e:?}"))?;
        let data = slice.get_mapped_range().map_err(|e| anyhow!("{e:?}"))?;
        let mut img = image::RgbaImage::new(size.0, size.1);
        let bgra = matches!(self.format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        for y in 0..size.1 {
            for x in 0..size.0 {
                let i = (y * row + x * 4) as usize;
                let p = &data[i..i + 4];
                let px = if bgra { [p[2], p[1], p[0], p[3]] } else { [p[0], p[1], p[2], p[3]] };
                img.put_pixel(x, y, image::Rgba(px));
            }
        }
        Ok(img)
    }
}

/// The image a mesh file colours itself with: its one image as it is, or
/// its images shrunk or grown into the slots of an atlas, with the slot
/// after them white (`mesh::MeshImages`). An image that can't be decoded is
/// said and left white. None when none decodes.
pub(super) fn mesh_image(mesh: &str, t: &crate::mesh::MeshImages) -> Option<image::RgbaImage> {
    let decoded: Vec<Option<image::RgbaImage>> = t
        .images
        .iter()
        .enumerate()
        .map(|(k, b)| match crate::load::load::<crate::load_media::NetImage>(b.as_slice()) {
            Ok(mut i) => {
                crate::mesh::apply_alpha(&mut i.0, t.alpha.get(k).copied().unwrap_or(crate::mesh::ImageAlpha::Blend));
                Some(i.0)
            }
            Err(e) => {
                gay_formats::note!("mesh {mesh}: image {k}: {e}");
                None
            }
        })
        .collect();
    if t.grid == 0 {
        return decoded.into_iter().next().flatten();
    }
    if decoded.iter().all(Option::is_none) {
        return None;
    }
    let side = t.grid * t.slot;
    let mut atlas = image::RgbaImage::from_pixel(side, side, image::Rgba([255; 4]));
    for (k, img) in decoded.iter().enumerate() {
        let Some(img) = img else { continue };
        let fit = image::imageops::resize(img, t.slot, t.slot, image::imageops::FilterType::Triangle);
        let (x, y) = ((k as u32 % t.grid) * t.slot, (k as u32 / t.grid) * t.slot);
        image::imageops::replace(&mut atlas, &fit, x as i64, y as i64);
    }
    Some(atlas)
}

/// The indices a draw of a mesh with `count` of them takes: its part's
/// (`Draw3d::range`, cut to the mesh), else all.
fn index_range(range: Option<[u32; 2]>, count: u32) -> std::ops::Range<u32> {
    match range {
        Some([first, n]) => first.min(count)..first.saturating_add(n).min(count),
        None => 0..count,
    }
}

/// The 3D pass's pipelines for one shader module, one per blend
/// (`draw::Blend::index`).
pub(super) fn pipelines_3d(device: &wgpu::Device, pl: &wgpu::PipelineLayout, module: &wgpu::ShaderModule, format: wgpu::TextureFormat, each: bool) -> [wgpu::RenderPipeline; 2] {
    // One pipeline per blend (`draw::Blend::index`), both sides drawn.
    draw::Blend::ALL.map(|blend| pipeline_3d(device, pl, module, format, blend, draw::Cull::None, each))
}

/// A 3D pipeline: `add` tests depth but doesn't write it, so glows never
/// hide each other; `cull` leaves faces out; `each`: its module takes each
/// item's own params, from a third vertex buffer.
#[allow(clippy::too_many_arguments)]
pub(super) fn pipeline_3d(device: &wgpu::Device, pl: &wgpu::PipelineLayout, module: &wgpu::ShaderModule, format: wgpu::TextureFormat, blend: draw::Blend, cull: draw::Cull, each: bool) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("3d"),
        layout: Some(pl),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<crate::mesh::GpuVertex3>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 11 => Float32x2, 13 => Float32x3],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
                        7 => Float32x4, 8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 12 => Float32x4
                    ],
                }),
                each.then_some(wgpu::VertexBufferLayout {
                    array_stride: (draw::MAX_EACH * 4) as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![14 => Float32x4, 15 => Float32x4],
                }),
            ][..if each { 3 } else { 2 }],
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(match blend {
                    draw::Blend::Alpha => wgpu::BlendState::ALPHA_BLENDING,
                    other => blend_state(other),
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        // Counter-clockwise faces are the front ones (glTF's way).
        primitive: wgpu::PrimitiveState {
            cull_mode: match cull {
                draw::Cull::None => None,
                draw::Cull::Back => Some(wgpu::Face::Back),
                draw::Cull::Front => Some(wgpu::Face::Front),
            },
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(blend == draw::Blend::Alpha),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// The pipeline that draws a camera's sky (`SKY_3D`): one triangle over the
/// viewport, behind everything (it neither tests nor writes depth).
pub(super) fn sky_pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("sky"), source: wgpu::ShaderSource::Wgsl(format!("{COMMON_3D}{SKY_3D}").into()) });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("sky"), bind_group_layouts: &[Some(layout)], ..Default::default() });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sky"),
        layout: Some(&pl),
        vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_sky"), compilation_options: Default::default(), buffers: &[] },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_sky"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// A depth texture for the sun's shadow maps.
pub(super) fn shadow_texture(device: &wgpu::Device, [width, height]: [u32; 2]) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow map"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SHADOW_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

/// The shadow pass's pipeline: mesh vertices and instances (as `pipelines_3d`
/// lays them out) into depth only, pushed back along their slope a little so
/// a lit face doesn't shadow itself.
pub(super) fn shadow_pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("shadow"), source: wgpu::ShaderSource::Wgsl(SHADOW_3D.into()) });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("shadow"), bind_group_layouts: &[Some(layout)], ..Default::default() });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("shadow"),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<crate::mesh::GpuVertex3>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4],
                }),
            ],
        },
        fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[] }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: SHADOW_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: wgpu::DepthBiasState { constant: 0, slope_scale: 1.5, clamp: 0.0 },
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}
