//! A frame: render, HDR, presenting, canvases and images, GPU timing, picking.

use super::*;

impl Gpu {
    /// Build geometry for a view and draw it into `target`.
    /// Returns messages for draw commands that could not be drawn.
    pub fn render<'v, N: crate::node::Node<'v>>(
        &mut self,
        target: &wgpu::TextureView,
        target_size: (u32, u32),
        logical: (u32, u32),
        background: [f32; 4],
        view: impl IntoIterator<Item = N>,
        overlay: Option<&str>,
    ) -> Vec<String> {
        if let Some(t) = &mut self.timer {
            t.begin(&self.device);
        }
        self.trim_glyphs();
        self.begin_pipes();
        self.in_frame = true;
        self.layer_next = 0;
        let mut problems = if self.draw_format != self.format {
            // An hdr frame: drawn in HDR_FORMAT, then copied into the target.
            let frame = self.hdr_frame_view(target_size);
            let problems = self.render_frame(&frame, target_size, logical, background, view, overlay);
            self.present(target);
            problems
        } else {
            self.render_frame(target, target_size, logical, background, view, overlay)
        };
        self.in_frame = false;
        self.layer_pool.truncate(self.layer_next);
        if let Some(t) = &mut self.timer {
            t.end(&self.device, &self.queue);
        }
        self.end_pipes();
        self.drop_unseen_canvases();
        self.end_posed_frame();
        self.image_binds.get_mut().end_frame();
        // Each problem once a frame: a broken shader fails every draw that
        // uses it, often a hundred a frame.
        let mut seen = std::collections::HashSet::new();
        problems.retain(|p| seen.insert(p.clone()));
        problems
    }

    /// Draw the game's frames in HDR_FORMAT (`hdr` in its config), so
    /// colours past white are kept until a post pass (`post: tonemap`, or
    /// the frame's copy into the target, which clamps) brings them back; or
    /// in the target's format again. Everything drawn in the other format
    /// is made again. Returns a problem when the device can't draw HDR
    /// (the game then draws in 8 bits).
    pub fn set_hdr(&mut self, on: bool) -> Option<String> {
        if on == self.hdr_wanted {
            return None;
        }
        self.hdr_wanted = on;
        let want = if on && self.hdr_ok { HDR_FORMAT } else { self.format };
        if want != self.draw_format {
            self.draw_format = want;
            // Nothing made for the other format is kept, and the next frame
            // is drawn whole.
            self.pipes.made.clear();
            self.pipes.now = true;
            for blend in draw::Blend::ALL {
                self.want_pipe(0, Kind::flat(blend));
            }
            self.three = None;
            let shaders = std::mem::take(&mut self.shader_source);
            let _ = self.set_shaders(&shaders);
            self.shader_source = shaders;
            (self.bloom_targets, self.bloom_sizes) = (Vec::new(), Vec::new());
            (self.post_targets, self.post_size) = (Vec::new(), (0, 0));
            self.layer_pool.clear();
            self.hdr_frame = None;
            let canvases: Vec<u32> = self.canvases.drain().flat_map(|(_, c)| c.slots()).collect();
            for id in canvases {
                self.free_slot(id);
            }
        }
        (on && !self.hdr_ok).then(|| "hdr: this GPU can't draw in 16-bit float colour, so the game draws in 8 bits".to_string())
    }

    /// The hdr frame, made (again) at `size`: a view to draw it.
    pub(super) fn hdr_frame_view(&mut self, size: (u32, u32)) -> wgpu::TextureView {
        if self.hdr_frame.as_ref().is_none_or(|f| (f.0.w as u32, f.0.h as u32) != size) {
            self.present_pipeline();
            let layout = &self.present_pipe.as_ref().unwrap().1;
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("hdr frame"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HDR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("present"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ],
            });
            let tex = Tex {
                bind: self.bind_texture(&view),
                w: size.0 as f32,
                h: size.1 as f32,
                texture: Some(texture),
                name: None,
                smooth: None,
                view: Some(view),
                wrap: Default::default(),
                alpha: Alpha::Soft,
            };
            self.hdr_frame = Some((tex, bind));
        }
        self.hdr_frame.as_ref().unwrap().0.view.clone().unwrap()
    }

    /// The pass that copies the hdr frame into the target (PRESENT), made
    /// the first time.
    pub(super) fn present_pipeline(&mut self) -> &(wgpu::RenderPipeline, wgpu::BindGroupLayout) {
        if self.present_pipe.is_none() {
            let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("present"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                        count: None,
                    },
                ],
            });
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("present"),
                bind_group_layouts: &[Some(&layout)],
                ..Default::default()
            });
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("present"), source: wgpu::ShaderSource::Wgsl(PRESENT.into()) });
            let pipe = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("present"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: self.format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            });
            self.present_pipe = Some((pipe, layout));
        }
        self.present_pipe.as_ref().unwrap()
    }

    /// Stretch the canvas `name` over all of `target` (another window's
    /// frame, in this GPU's format), or clear it when this frame drew no
    /// canvas of that name. A see-through target is cleared to nothing,
    /// any other to black.
    pub fn show_canvas(&mut self, name: &str, target: &wgpu::TextureView, transparent: bool) -> bool {
        if self.blit_pipe.is_none() {
            let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("blit"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                        count: None,
                    },
                ],
            });
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("blit"),
                bind_group_layouts: &[Some(&layout)],
                ..Default::default()
            });
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("blit"), source: wgpu::ShaderSource::Wgsl(BLIT.into()) });
            let pipe = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("blit"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: self.format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            });
            self.blit_pipe = Some((pipe, layout));
        }
        let view = self.canvases.get(name).and_then(|c| self.textures.get(c.id as usize)).and_then(|t| t.view.clone());
        let (pipe, layout) = self.blit_pipe.as_ref().unwrap();
        let bind = view.as_ref().map(|v| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blit"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(v) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ],
            })
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let clear = if transparent { wgpu::Color::TRANSPARENT } else { wgpu::Color::BLACK };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blit"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            if let Some(bind) = &bind {
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, bind, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        self.queue.submit([enc.finish()]);
        bind.is_some()
    }

    /// Copy the hdr frame just drawn into `target`, clamped to 0..1.
    pub(super) fn present(&mut self, target: &wgpu::TextureView) {
        let (Some((pipe, _)), Some((_, bind))) = (&self.present_pipe, &self.hdr_frame) else { return };
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(if self.transparent { wgpu::Color::TRANSPARENT } else { wgpu::Color::BLACK }), store: wgpu::StoreOp::Store },
                })],
                timestamp_writes: self.pass_timing(),
                ..Default::default()
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
    }

    /// Free the posed meshes this frame did not draw (their slots stay for
    /// the next poses); the rest may be posed afresh next frame.
    pub(super) fn end_posed_frame(&mut self) {
        for p in &mut self.posed {
            if !p.used && p.base.is_some() {
                p.base = None;
                p.key.clear();
                self.meshes[p.id as usize] = GpuMesh::empty();
            }
            p.used = false;
        }
        self.outlined.swap(0, 1);
        self.outlined[0].clear();
    }

    /// Let the image in texture slot `id` go (a 1x1 stand-in takes its
    /// place) and keep the slot for the next canvas or http image.
    pub(super) fn free_slot(&mut self, id: u32) {
        let (stand_in, _) = self.make_texture(1, 1, &[0; 4], wgpu::TextureUsages::empty());
        self.textures.swap(id as usize, stand_in as usize);
        self.textures.pop();
        self.spare_slots.push(id);
    }

    /// An image fetched over http (`"as" "image"`, crates/gay-http/src/lib.rs), drawn by
    /// `name` from now on in place of `assets/<name>.png`; one of the same
    /// name is replaced.
    pub fn add_image(&mut self, name: &str, img: image::RgbaImage) {
        self.drop_image(name);
        if let Some(Some(id)) = self.by_name.remove(name) {
            self.free_slot(id);
        }
        self.image_version += 1;
        self.net_images.insert(name.to_string(), (Arc::new(img), self.image_version));
    }

    /// Draw every canvas again the next time it is drawn: a file it may
    /// have been drawn without (still loading in a browser) has arrived.
    /// Only the browser loads files late (web/engine/src/render.rs).
    pub fn redraw_canvases(&mut self) {
        for c in self.canvases.values_mut() {
            c.key = 0;
        }
    }

    /// The size of the canvas `name` as this frame drew it, if it did.
    pub fn canvas_size(&self, name: &str) -> Option<(u32, u32)> {
        self.canvases.get(name).map(|c| c.size)
    }

    /// Start copying canvas `name` (as last drawn) out of the GPU, for an
    /// fs `write` or `save-as` of it (#688). The desktop waits for it
    /// (`canvas_png`); the browser's renderer maps it on its own.
    pub fn canvas_copy(&mut self, name: &str) -> Result<CanvasCopy, String> {
        let c = self.canvases.get(name).ok_or_else(|| format!("canvas {name:?} isn't drawn (a canvas lives while the view draws it)"))?;
        let size = c.size;
        let texture = self.textures[c.id as usize].texture.as_ref().ok_or_else(|| format!("canvas {name:?} has no texture"))?;
        // An hdr game's canvas has 8 bytes a pixel (four half floats).
        let half = self.draw_format == HDR_FORMAT;
        let row = (size.0 * if half { 8 } else { 4 }).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("canvas copy"),
            size: row as u64 * size.1 as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None } },
            wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        let bgra = matches!(self.draw_format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        Ok(CanvasCopy { buf, size, row, bgra, half })
    }

    /// Canvas `name`'s pixels as a PNG, waiting for the GPU.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn canvas_png(&mut self, name: &str) -> Result<Vec<u8>, String> {
        let copy = self.canvas_copy(name)?;
        copy.buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("canvas {name:?}: {e:?}"))?;
        copy.png()
    }

    /// An `image-drop` effect: forget an image fetched over http.
    pub fn drop_image(&mut self, name: &str) {
        self.drop_live(name);
        if self.net_images.remove(name).is_some()
            && let Some(Some(id)) = self.by_name.remove(name)
        {
            self.free_slot(id);
        }
    }

    /// For the http answers of an input (`input.http`) that name an image
    /// this renderer doesn't have (a replay, `shot` or `movie`, which fetch
    /// nothing): a grey checkerboard of the answer's size in its place, so
    /// the layout matches.
    pub fn image_placeholders(&mut self, answers: Option<&serde_json::Value>) {
        let Some(m) = answers.and_then(serde_json::Value::as_object) else { return };
        for a in m.values() {
            let (Some(name), Some(size)) = (a.get("image").and_then(serde_json::Value::as_str), a.get("size")) else { continue };
            if a.get("ok") != Some(&serde_json::Value::Bool(true)) || self.net_images.contains_key(name) {
                continue;
            }
            let side = |i: usize| size.get(i).and_then(serde_json::Value::as_u64).filter(|&n| (1..=4096).contains(&n));
            let (Some(w), Some(h)) = (side(0), side(1)) else { continue };
            let img = image::RgbaImage::from_fn(w as u32, h as u32, |x, y| {
                let v = if (x / 8 + y / 8) % 2 == 0 { 96 } else { 128 };
                image::Rgba([v, v, v, 255])
            });
            self.add_image(name, img);
        }
    }

    /// Free the canvases this frame's view no longer draws (their images
    /// are a cache of the view), keeping their slots for the next ones.
    pub(super) fn drop_unseen_canvases(&mut self) {
        let gone: Vec<String> = self.canvases.iter().filter(|(_, c)| !c.seen).map(|(n, _)| n.clone()).collect();
        for name in gone {
            self.drop_canvas(&name);
        }
        for c in self.canvases.values_mut() {
            c.seen = false;
        }
    }

    /// Does the last view drawn have a `feedback` canvas?
    pub fn feeding(&self) -> bool {
        self.canvases.values().any(|c| c.feedback.is_some())
    }

    /// Draw the canvases of `view` as `render` would at `tick` and `time`,
    /// and nothing else: for a tick no frame shows (several run before a
    /// frame, or a headless run saves no picture of it), so a `feedback`
    /// canvas misses none.
    pub fn advance_canvases<'v, N: crate::node::Node<'v>>(&mut self, logical: (u32, u32), view: impl IntoIterator<Item = N>) {
        self.trim_glyphs();
        self.in_frame = true;
        self.layer_next = 0;
        let (hosted, linear) = (self.hosted.clone(), self.linear);
        let mut b = draw::Builder::new(self);
        (b.hosted, b.linear, b.logical) = (hosted, linear, Some(logical));
        for cmd in view {
            // What can't be drawn is said by the frame that is saved.
            let _ = b.command(cmd);
        }
        self.in_frame = false;
        self.drop_unseen_canvases();
        self.end_posed_frame();
        self.image_binds.get_mut().end_frame();
    }

    /// Before a canvas is saved: draw again those that left out a draw
    /// whose shader was still being built, waiting for it this time.
    pub fn finish_canvases<'v, N: crate::node::Node<'v>>(&mut self, logical: (u32, u32), view: impl IntoIterator<Item = N>) {
        if self.pipes.has_thread() && self.canvases.values().any(|c| c.key == 0 && c.feedback.is_none()) {
            self.complete(|g| g.advance_canvases(logical, view));
        }
    }

    /// Whether this device can time frames on the GPU (timestamp queries:
    /// desktop and WebGPU, not WebGL2).
    pub fn gpu_timing(&self) -> bool {
        self.timer.is_some()
    }

    /// GPU milliseconds of the latest frame whose timings came back (they
    /// arrive a frame or two late), or None without timestamp queries.
    pub fn gpu_ms(&self) -> Option<f64> {
        self.timer.as_ref()?.last
    }

    /// GPU milliseconds of every frame timed since the last take, and how
    /// many frames that was; None without timestamp queries. `wait` first
    /// waits for the frames already drawn (headless runs, at the end).
    pub fn gpu_time_take(&mut self, wait: bool) -> Option<(f64, u64)> {
        let t = self.timer.as_mut()?;
        if wait {
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        }
        t.collect(&self.device);
        Some((std::mem::take(&mut t.total_ms), std::mem::take(&mut t.frames)))
    }

    /// Timestamp writes for the next render pass of this frame (None when
    /// not timing, or the frame has used every query).
    pub(super) fn pass_timing(&self) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.timer.as_ref()?.pass()
    }

    pub(super) fn render_frame<'v, N: crate::node::Node<'v>>(
        &mut self,
        target: &wgpu::TextureView,
        target_size: (u32, u32),
        logical: (u32, u32),
        background: [f32; 4],
        view: impl IntoIterator<Item = N>,
        overlay: Option<&str>,
    ) -> Vec<String> {
        let mut problems = Vec::new();
        let [_, _, vw, vh] = viewport(target_size, logical, self.scaling);
        let scale = vw / logical.0.max(1) as f32;
        self.last_scale = scale;
        let hosted = self.hosted.clone();
        let linear = self.linear;
        let (mut scene, mut posts, mut scenes3d, mut lights, layers) = {
            let spare = std::mem::take(&mut self.spare_verts);
            let kept = std::mem::take(&mut self.kept_lists);
            let mut b = draw::Builder::new(self);
            b.spare = spare;
            b.kept = kept;
            b.scale = scale;
            b.hosted = hosted;
            b.linear = linear;
            b.logical = Some(logical);
            for cmd in view {
                if let Err(e) = b.command(cmd) {
                    problems.push(e);
                }
            }
            let mut scenes3d = vec![b.scene];
            scenes3d.append(&mut b.clipped);
            let mut kept = b.kept;
            kept.end_frame();
            let drawn = (b.batches, b.posts, scenes3d, b.lights, b.layers);
            self.kept_lists = kept;
            drawn
        };
        // Layers are drawn at the size the canvas has on screen.
        let px = (vw.round().max(1.0) as u32, vh.round().max(1.0) as u32);
        if !layers.is_empty() {
            let read = self.layers_read(&layers, &scene, &scenes3d, &posts, logical);
            let ids = self.draw_layers(layers, &read, px, logical);
            place_layers(&mut scene, &mut scenes3d, &ids);
            place_post_images(&mut posts, &ids);
        }
        // The dev HUD and the error overlay are drawn after post-processing.
        let hud = std::mem::take(&mut self.hud);
        let over = {
            let mut b = draw::Builder::new(self);
            b.scale = scale;
            for cmd in &hud {
                let _ = b.command(cmd);
            }
            if let Some(msg) = overlay {
                error_overlay(&mut b, msg, logical);
            }
            // Lit groups in the HUD come after the view's.
            let first = lights.len() as u32;
            for batch in &mut b.batches {
                batch.lit = batch.lit.map(|k| k + first);
            }
            lights.append(&mut b.lights);
            b.batches
        };
        self.hud = hud;
        if posts.is_empty() {
            let mut all = scene;
            all.extend(over);
            self.draw_batches(target, target_size, logical, background, &all, &lights, &scenes3d);
            self.keep_verts(all);
            return problems;
        }
        // Render to texture: draw the scene offscreen at the size the canvas
        // has on screen, then run each post shader over the previous frame.
        self.ensure_post_targets(px);
        let mut posts = passes::frame_posts(&posts);
        let quad = full_quad(logical);
        let views: Vec<wgpu::TextureView> =
            self.post_targets.iter().map(|t| t.texture.as_ref().unwrap().create_view(&Default::default())).collect();
        let saved = self.scaling;
        self.scaling = Scaling::Stretch;
        let depth = self.begin_posts(&posts, &scenes3d, logical);
        self.draw_batches(&views[0], px, logical, background, &scene, &lights, &scenes3d);
        self.keep_verts(scene);
        self.keep_depth = None;
        // Which of the two frames holds the picture so far.
        let mut at = 0;
        for i in 0..posts.len() {
            let (shader, params, images, into) = posts[i];
            let src = POST_TEXTURE + at as u32;
            if into.is_some() {
                self.post_into(&mut posts[i..], src, depth, px, logical, &quad);
                continue;
            }
            let batches = if shader == draw::BLOOM_POST {
                self.bloom_pass(src, px, logical, &quad, params, false)
            } else {
                vec![Batch { normal: Some(depth), images, ..quad_batch(src, self.post_shader(shader, draw::Blend::Alpha), params, &quad, draw::Blend::Alpha) }]
            };
            if i + 1 == posts.len() {
                self.scaling = saved;
                let mut all = batches;
                all.extend(over);
                self.draw_batches(target, target_size, logical, [0.0, 0.0, 0.0, 1.0], &all, &lights, &[]);
                break;
            }
            at = 1 - at;
            self.draw_batches(&views[at], px, logical, [0.0, 0.0, 0.0, 1.0], &batches, &[], &[]);
        }
        self.end_posts();
        self.scaling = saved;
        problems
    }

    /// Answer `pick` effects against `view` drawn at `logical` size: which
    /// ids are under each point (see draw::pick_view). Needs no GPU work.
    pub fn pick<'v, N: crate::node::Node<'v>>(
        &mut self,
        view: impl IntoIterator<Item = N> + Clone,
        logical: (u32, u32),
        picks: &[serde_json::Value],
    ) -> serde_json::Value {
        let scale = self.last_scale;
        let hosted = self.hosted.clone();
        draw::pick_view_with(self, view, scale, logical, picks, &hosted)
    }

    /// Answer a hosted game's own `pick` effects against its view.
    pub fn pick_hosted(&mut self, id: &str, picks: &[serde_json::Value]) -> serde_json::Value {
        let Some(game) = self.hosted.get(id).cloned() else { return serde_json::json!({}) };
        let scale = self.last_scale;
        draw::pick_hosted(self, &game, id, scale, picks)
    }
}
