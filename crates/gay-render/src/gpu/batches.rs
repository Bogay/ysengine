//! Drawing the 2D batches, and the 2D light shadow map.

use super::*;

/// How many draws go in one submit: WebGL2 keeps all that a submit holds until
/// it is done, and a street of fifty canvases in one took over 1 GB.
const MAX_PENDING: usize = 32;

impl Gpu {
    /// Take the vertex lists of batches that have been drawn, so the next
    /// frame fills the same memory: last first, since a `Builder` takes them
    /// from the end and a view's batches seldom change much. One far bigger
    /// than what was in it is let go.
    pub(super) fn keep_verts(&mut self, batches: Vec<Batch>) {
        self.spare_verts = batches.into_iter().rev().map(|b| b.verts).filter(|v| v.capacity() <= v.len().max(256) * 4).collect();
        self.spare_verts.iter_mut().for_each(Vec::clear);
    }

    /// Put `len` bytes, filled in by `fill`, in the buffer the frame's drawing
    /// reads from, and return where: None for no bytes. Nothing that waits in
    /// `pending` is written over, so many draws can go in one submit.
    fn frame_bytes(&mut self, len: usize, fill: impl FnOnce(wgpu::WriteOnly<'_, [u8]>)) -> Option<(wgpu::Buffer, u64)> {
        let bytes = len as u64;
        let size = wgpu::BufferSize::new(bytes)?;
        if self.frame_buf.as_ref().is_none_or(|b| b.size() < self.frame_used + bytes) {
            let most = self.device.limits().max_buffer_size;
            let old = self.frame_buf.as_ref().map_or(0, |b| b.size());
            self.frame_buf = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("frame data"),
                size: bytes.max(old + 1).next_power_of_two().clamp(1 << 16, most).max(bytes),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.frame_used = 0;
        }
        let (buf, at) = (self.frame_buf.clone()?, self.frame_used);
        let mut to = self.queue.write_buffer_with(&buf, at, size)?;
        fill(to.slice(..));
        drop(to);
        self.frame_used += bytes;
        Some((buf, at))
    }

    /// Write `data` into `buf` for what `enc` draws from here on.
    pub(super) fn write_in(&mut self, enc: &mut wgpu::CommandEncoder, buf: &wgpu::Buffer, data: &[u8]) {
        if let Some((from, at)) = self.frame_bytes(data.len(), |mut to| to.copy_from_slice(data)) {
            enc.copy_buffer_to_buffer(&from, at, buf, 0, data.len() as u64);
        }
    }

    /// Send the GPU what was drawn since the last time. Each submit costs the
    /// browser's GPU thread most of a millisecond, so a frame has one. What is
    /// written to the queue goes in before all of it: data that changes
    /// between two draws goes through `write_in`, or needs this first.
    pub(super) fn submit_pending(&mut self) {
        self.send_pending();
        self.frame_used = 0;
    }

    /// `submit_pending` while a draw is being put together: what it wrote
    /// already (`frame_bytes`) stays.
    fn send_pending(&mut self) {
        if !self.pending.is_empty() {
            self.queue.submit(self.pending.drain(..));
        }
    }

    /// The batches' vertices, one batch after another: the buffer and where
    /// they start in it, or None when there are none.
    fn write_vertices(&mut self, batches: &[Batch]) -> Option<(wgpu::Buffer, u64)> {
        let len = batches.iter().map(|b| std::mem::size_of_val(&b.verts[..])).sum();
        self.frame_bytes(len, |mut to| {
            let mut at = 0;
            for b in batches {
                let verts: &[u8] = bytemuck::cast_slice(&b.verts);
                to.slice(at..at + verts.len()).copy_from_slice(verts);
                at += verts.len();
            }
        })
    }

    pub(super) fn draw_batches(
        &mut self,
        target: &wgpu::TextureView,
        target_size: (u32, u32),
        logical: (u32, u32),
        bg: [f32; 4],
        batches: &[Batch],
        lights: &[draw::LightSet],
        scenes3d: &[draw::Scene3d],
    ) {
        for b in batches.iter().filter(|b| b.linear && b.texture < POST_TEXTURE) {
            self.ensure_smooth(b.texture);
            if let Some(n) = b.normal {
                self.ensure_smooth(n);
            }
        }
        // Images a shader reads by name (`image("name" uv)`) are read through
        // their mip chain, so a fine pattern seen small or at a grazing angle
        // averages out instead of aliasing.
        let read: Vec<u32> = batches
            .iter()
            .flat_map(|b| b.images)
            .chain(scenes3d.iter().flat_map(|s| &s.draws).filter_map(|d| d.shader.as_deref()).flat_map(|sh| sh.2))
            .filter(|&id| id != 0 && id < POST_TEXTURE)
            .collect();
        for id in read {
            self.ensure_smooth(id);
        }
        for id in scenes3d.iter().filter_map(|s| s.camera.sky?.image) {
            self.ensure_smooth(id);
        }
        let mut last = None;
        for d in scenes3d.iter().flat_map(|s| &s.draws) {
            let image = (d.texture, d.linear, d.repeat);
            if last.replace(image) == Some(image) {
                continue;
            }
            if d.linear {
                self.ensure_smooth(d.texture);
            }
            self.ensure_wrap(d);
        }
        let mut u = [0.0f32; U_FLOATS];
        u[..4].copy_from_slice(&[logical.0 as f32, logical.1 as f32, self.time, 0.0]);
        u[4..4 + POST_CAM_FLOATS].copy_from_slice(&self.post_cam);
        u[4 + POST_CAM_FLOATS..].copy_from_slice(&self.post_sun);
        let mut enc = self.device.create_command_encoder(&Default::default());
        let uniform = self.uniform.clone();
        self.write_in(&mut enc, &uniform, bytemuck::cast_slice(&u));
        if self.keep_depth.is_some() || scenes3d.iter().any(|s| self.reads_opaque_depth(s)) {
            self.prepare_depth_copy(target_size);
        }
        let vbuf = self.write_vertices(batches);
        // One aligned slot of shader parameters per batch (slot 0: background).
        let stride = (self.device.limits().min_uniform_buffer_offset_alignment as u64).max(PARAMS_SIZE);
        // The lit groups' lights, one after another; each group's first.
        let mut firsts = Vec::with_capacity(lights.len());
        let mut packed: Vec<f32> = Vec::new();
        // The groups' occluder edges, one after another (draw::MAX_EDGES).
        let mut edges: Vec<f32> = Vec::new();
        for set in lights {
            firsts.push(packed.len() / 16);
            let first = (edges.len() / 4).min(draw::MAX_EDGES);
            let n = set.edges.len().min(draw::MAX_EDGES - first);
            edges.extend(set.edges[..n].iter().flatten());
            for l in &set.lights {
                let count = if l.shadows { n as f32 } else { 0.0 };
                packed.extend([l.pos[0], l.pos[1], l.radius, l.height, l.color[0], l.color[1], l.color[2], 0.0]);
                packed.extend([l.dir[0], l.dir[1], l.cone[0], l.cone[1], first as f32, count, l.penumbra, 0.0]);
            }
        }
        packed.truncate(draw::MAX_LIGHTS * 16);
        if !packed.is_empty() {
            let to = self.lights.clone();
            self.write_in(&mut enc, &to, bytemuck::cast_slice(&packed));
        }
        // Lit batches whose lights have occluders: draw the shadow map.
        let shadowed = (0..packed.len() / 16).any(|i| packed[i * 16 + 13] > 0.0);
        if shadowed && batches.iter().any(|b| b.lit.is_some()) {
            self.draw_shadow_map(&mut enc, &edges, packed.len() / 16);
        }
        let mut params = vec![0u8; (stride * (batches.len() as u64 + 1)) as usize];
        for (i, b) in batches.iter().enumerate() {
            let at = stride as usize * (i + 1);
            let mut slot = [0.0f32; draw::MAX_PARAMS + 8];
            slot[..draw::MAX_PARAMS].copy_from_slice(&b.params);
            if let Some(set) = b.lit.and_then(|k| lights.get(k as usize)) {
                let first = firsts[b.lit.unwrap() as usize].min(draw::MAX_LIGHTS);
                let n = set.lights.len().min(draw::MAX_LIGHTS - first);
                let [r, g, bl] = set.ambient;
                let bump = if b.normal.is_some() { 1.0 } else { 0.0 };
                slot[draw::MAX_PARAMS..].copy_from_slice(&[r, g, bl, 1.0, 1.0, first as f32, n as f32, bump]);
            }
            params[at..at + PARAMS_SIZE as usize].copy_from_slice(bytemuck::cast_slice(&slot));
        }
        let pbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: &params,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let pbind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.params_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &pbuf,
                    offset: 0,
                    size: wgpu::BufferSize::new(PARAMS_SIZE),
                }),
            }],
        });
        // One aligned program slot per GPU particle batch.
        let progs = self.particle_programs(&mut enc, batches);
        // Each 3D scene draws between the 2D batches before and after its
        // split: 2D behind it, the scene, 2D on top (up to the next scene).
        // A scene with a sky draws it even with no meshes.
        let mut scenes: Vec<(usize, &draw::Scene3d)> = scenes3d
            .iter()
            .filter(|s| !s.draws.is_empty() || s.camera.sky.is_some())
            .filter_map(|s| s.split.map(|k| (k.min(batches.len()), s)))
            .collect();
        scenes.sort_by_key(|&(k, s)| (k, s.order));
        let sun_of = self.sun_scene.and_then(|k| scenes3d.get(k));
        let is_sun = |s: &draw::Scene3d| sun_of.is_some_and(|k| std::ptr::eq(k, s));
        // Another scene's shadows would be drawn over the map the posts read.
        let own_map = sun_of.is_some_and(|k| k.light.shadows.is_some()) && scenes.iter().any(|(_, s)| !is_sun(s) && s.light.shadows.is_some());
        if !scenes.is_empty() {
            let shadow = scenes.iter().filter_map(|(_, s)| s.light.shadows).fold(None, |most: Option<(u32, usize)>, sh| {
                let (size, n) = most.unwrap_or_default();
                Some((size.max(sh.size), n.max(sh.cascades)))
            });
            self.prepare_3d(target_size, shadow, own_map);
        }
        self.want_drawn(batches, scenes3d);
        let [vx, vy, vw, vh] = viewport(target_size, logical, self.scaling);
        let scissor = clip_scissor(target_size, logical, [vx, vy, vw, vh]);
        let mut starts = Vec::with_capacity(batches.len() + 1);
        starts.push(0u32);
        for b in batches {
            starts.push(starts.last().unwrap() + b.verts.len() as u32);
        }
        let draw_range = |pass: &mut wgpu::RenderPass, range: std::ops::Range<usize>| {
            if range.is_empty() {
                return;
            }
            pass.set_bind_group(0, &self.uniform_bind, &[]);
            if let Some((buf, at)) = &vbuf {
                pass.set_vertex_buffer(0, buf.slice(*at..));
            }
            let mut clip = None;
            for i in range {
                let b = &batches[i];
                let Some([sx, sy, sw, sh]) = scissor(b.clip) else { continue };
                if clip != Some(b.clip) {
                    pass.set_scissor_rect(sx, sy, sw, sh);
                    clip = Some(b.clip);
                }
                if let Some(p) = &b.particles {
                    let (Some(pg), Some((bind, offsets))) = (&self.particle_gpu, &progs) else { continue };
                    // There, or `particles_ready` had the CPU draw them.
                    let Some(pipe) = self.pipes.get(PARTICLE_SHADER, Kind::flat(b.blend)) else { continue };
                    pass.set_pipeline(pipe);
                    pass.set_bind_group(1, self.tex_bind(b.texture, b.linear), &[]);
                    pass.set_bind_group(2, bind, &[offsets[i]]);
                    pass.set_index_buffer(pg.indices.slice(..), wgpu::IndexFormat::Uint16);
                    pass.draw_indexed(0..6, 0, 0..p.count);
                    continue;
                }
                if vbuf.is_none() || starts[i] == starts[i + 1] {
                    continue;
                }
                // Still being built, or it can't be: nothing is drawn.
                let Some(pipe) = self.pipes.get(b.shader, Kind::flat(b.blend)) else { continue };
                pass.set_pipeline(pipe);
                pass.set_bind_group(2, &pbind, &[(stride * (i as u64 + 1)) as u32]);
                pass.set_bind_group(1, self.tex_bind(b.texture, b.linear), &[]);
                // Batches without a normal map never read it: any texture.
                // (A post pass's is the 3D depth: lit is None there.)
                if self.shader_images.contains_key(&b.shader) {
                    pass.set_bind_group(3, &self.image_bind(b.normal, &b.images), &[]);
                } else {
                    pass.set_bind_group(3, self.tex_bind(b.normal.unwrap_or(0), b.linear), &[]);
                }
                pass.draw(starts[i]..starts[i + 1], 0..1);
            }
        };
        {
            // Clear the whole target to black (letterbox), then the canvas to
            // bg; a `canvas` image is cleared to its background as it is.
            let clear = match self.canvas_clear {
                Some([r, g, b, a]) => wgpu::Color { r: r as f64, g: g as f64, b: b as f64, a: a as f64 },
                None if self.transparent => wgpu::Color::TRANSPARENT,
                None => wgpu::Color::BLACK,
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store: wgpu::StoreOp::Store },
                })],
                timestamp_writes: self.pass_timing(),
                ..Default::default()
            });
            pass.set_viewport(vx, vy, vw, vh, 0.0, 1.0);
            pass.set_pipeline(&self.pipes.made[&(0, Kind::flat(draw::Blend::Alpha))]);
            pass.set_bind_group(0, &self.uniform_bind, &[]);
            pass.set_bind_group(2, &pbind, &[0]);
            // Background: a full-canvas quad (keeps the letterbox black).
            let (lw, lh) = (logical.0 as f32, logical.1 as f32);
            let bgq: Vec<Vertex> = [[0.0, 0.0], [lw, 0.0], [lw, lh], [0.0, 0.0], [lw, lh], [0.0, lh]]
                .map(|pos| Vertex { pos, uv: [4.0 / 128.0, 68.0 / 72.0], color: bg })
                .to_vec();
            let bgbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&bgq),
                usage: wgpu::BufferUsages::VERTEX,
            });
            pass.set_bind_group(1, &self.textures[0].bind, &[]);
            pass.set_bind_group(3, &self.textures[0].bind, &[]);
            pass.set_vertex_buffer(0, bgbuf.slice(..));
            if self.canvas_clear.is_none() {
                pass.draw(0..6, 0..1);
            }
            draw_range(&mut pass, 0..scenes.first().map_or(batches.len(), |s| s.0));
        }
        let kept = self.keep_depth.and_then(|k| scenes3d.get(k));
        let mut sun_shadows = None;
        for (n, &(split, scene)) in scenes.iter().enumerate() {
            let keep = kept.is_some_and(|k| std::ptr::eq(k, scene));
            if let Some(rect) = scissor(scene.clip) {
                let drawn = self.draw_3d(&mut enc, target, [vx, vy, vw, vh], rect, logical, scene, keep, own_map && is_sun(scene));
                if is_sun(scene) {
                    sun_shadows = drawn;
                }
                if keep {
                    self.copy_depth(&mut enc);
                }
            }
            let end = scenes.get(n + 1).map_or(batches.len(), |s| s.0);
            if end == split {
                continue;
            }
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                timestamp_writes: self.pass_timing(),
                ..Default::default()
            });
            pass.set_viewport(vx, vy, vw, vh, 0.0, 1.0);
            draw_range(&mut pass, split..end);
        }
        self.pending.push(enc.finish());
        if self.pending.len() >= MAX_PENDING {
            self.submit_pending();
        }
        if let Some(scene) = sun_of {
            self.keep_post_sun(scene, sun_shadows);
        }
    }

    /// Draw the shadow map's first `rows` rows (one per light) from the
    /// frame's occluder `edges` (4 floats each); the lights are already in
    /// `self.lights`. Makes the pass the first time. The edges' image is
    /// shared, so what was drawn with the last ones is sent first.
    pub(super) fn draw_shadow_map(&mut self, enc: &mut wgpu::CommandEncoder, edges: &[f32], rows: usize) {
        if self.shadow_gpu.is_none() {
            let device = &self.device;
            let edge_rows = (draw::MAX_EDGES as u32).div_ceil(EDGES_W);
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("occluder edges"),
                size: wgpu::Extent3d { width: EDGES_W, height: edge_rows, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("shadow map"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(LIGHTS_SIZE),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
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
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("shadow map"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.lights.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())) },
                ],
            });
            let source = SHADOW_FS
                .replace("MAX_LIGHTS", &format!("{}u", draw::MAX_LIGHTS))
                .replace("SHADOW_W", &format!("{SHADOW_W}u"))
                .replace("EDGES_W", &format!("{EDGES_W}u"));
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("shadow map"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("shadow map"),
                bind_group_layouts: &[Some(&layout)],
                ..Default::default()
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("shadow map"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
            self.shadow_gpu = Some(ShadowGpu { pipeline, bind, edges: texture });
        }
        self.send_pending();
        let sg = self.shadow_gpu.as_ref().unwrap();
        let n = (edges.len() / 4).min(draw::MAX_EDGES);
        if n > 0 {
            // Whole rows of EDGES_W texels, the last one padded.
            let rows_of = (n as u32).div_ceil(EDGES_W);
            let mut data = edges[..n * 4].to_vec();
            data.resize((rows_of * EDGES_W * 4) as usize, 0.0);
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &sg.edges, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                bytemuck::cast_slice(&data),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(EDGES_W * 16), rows_per_image: None },
                wgpu::Extent3d { width: EDGES_W, height: rows_of, depth_or_array_layers: 1 },
            );
        }
        let view = self.shadow_map.create_view(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow map"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            let rows = rows.clamp(1, draw::MAX_LIGHTS) as u32;
            pass.set_scissor_rect(0, 0, SHADOW_W, rows);
            pass.set_pipeline(&sg.pipeline);
            pass.set_bind_group(0, &sg.bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
