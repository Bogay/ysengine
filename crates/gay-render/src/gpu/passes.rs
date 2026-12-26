//! Render passes beyond the plain batches: bloom, depth copies, post shaders, layers and offscreen targets, and the bind groups they use.

use super::*;

/// `size` (up to 1) of a frame of `px` pixels a side: an `into`'s pixels.
fn share_of(px: (u32, u32), size: f32) -> (u32, u32) {
    let part = |n: u32| ((n as f32 * size).round() as u32).max(1);
    if size < 1.0 { (part(px.0), part(px.1)) } else { px }
}

/// `posts` as they run over a frame: the last one draws the frame, so when it
/// has an `into`, one that leaves the picture as it is follows.
pub(super) fn frame_posts(posts: &[draw::PostPass]) -> Vec<draw::PostPass> {
    let mut posts = posts.to_vec();
    if posts.last().is_some_and(|p| p.3.is_some()) {
        posts.push((0, [0.0; draw::MAX_PARAMS], [0; draw::IMAGE_SLOTS], None));
    }
    posts
}

impl Gpu {
    /// The built-in `post: bloom` step over frame `src` (a post target of
    /// `px` pixels): cut out what is brighter than the threshold at half
    /// size, halve it a few times and sum the levels back up (each pass
    /// its own render pass, at Stretch scaling, as post passes run). Returns
    /// what draws the result: the frame, then the glow added over it. In a
    /// layer (`layered`) the frame is copied as it is and the glow added
    /// without making the layer less see-through.
    pub(super) fn bloom_pass(&mut self, src: u32, px: (u32, u32), logical: (u32, u32), quad: &[Vertex], params: [f32; draw::MAX_PARAMS], layered: bool) -> Vec<Batch> {
        self.ensure_bloom(px);
        let views: Vec<wgpu::TextureView> =
            self.bloom_targets.iter().map(|t| t.texture.as_ref().unwrap().create_view(&Default::default())).collect();
        let sizes = self.bloom_sizes.clone();
        let n = sizes.len();
        let down = |k: usize| POST_TEXTURE + BLOOM_TEXTURE + 2 * k as u32;
        let up = |k: usize| down(k) + 1;
        let texel = |p: &mut [f32; draw::MAX_PARAMS], (w, h): (u32, u32)| {
            p[4] = 1.0 / w as f32;
            p[5] = 1.0 / h as f32;
        };
        let clear = [0.0, 0.0, 0.0, 0.0];
        let mut p = params;
        texel(&mut p, px);
        self.draw_batches(&views[0], sizes[0], logical, clear, &[quad_batch(src, BLOOM_SHADER, p, quad, draw::Blend::Alpha)], &[], &[]);
        for k in 1..n {
            texel(&mut p, sizes[k - 1]);
            let b = quad_batch(down(k - 1), BLOOM_SHADER + 1, p, quad, draw::Blend::Alpha);
            self.draw_batches(&views[2 * k], sizes[k], logical, clear, &[b], &[], &[]);
        }
        // up k = down k plus up k+1 (the smallest level's down) made twice as big.
        let mut glow = down(n - 1);
        for k in (0..n - 1).rev() {
            texel(&mut p, sizes[k + 1]);
            let copy = quad_batch(down(k), 0, [0.0; draw::MAX_PARAMS], quad, draw::Blend::Alpha);
            let wide = quad_batch(glow, BLOOM_SHADER + 2, p, quad, draw::Blend::Add);
            self.draw_batches(&views[2 * k + 1], sizes[k], logical, clear, &[copy, wide], &[], &[]);
            glow = up(k);
        }
        let mut add = params;
        add[1] = params[1] / n as f32;
        let (over, plus) = if layered { (draw::Blend::Copy, draw::Blend::Plus) } else { (draw::Blend::Alpha, draw::Blend::Add) };
        let frame = quad_batch(src, 0, [0.0; draw::MAX_PARAMS], quad, over);
        let glow = quad_batch(glow, BLOOM_SHADER + 3, add, quad, plus);
        vec![frame, glow]
    }

    /// The depth pack pass and its frame at `size` (`copy_depth`).
    pub(super) fn prepare_depth_copy(&mut self, size: (u32, u32)) {
        if self.depth_copy_pipe.is_none() {
            let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("depth copy"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            // A plain float texture: WebGL2 can't read a depth one in a shader.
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
                label: Some("depth copy"),
                bind_group_layouts: &[Some(&layout)],
                ..Default::default()
            });
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("depth copy"), source: wgpu::ShaderSource::Wgsl(DEPTH_COPY.into()) });
            let pipe = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("depth copy"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            });
            self.depth_copy_pipe = Some((pipe, layout));
        }
        if self.depth_copy.as_ref().is_some_and(|t| (t.w as u32, t.h as u32) == size) {
            return;
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth copy"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        self.depth_copy = Some(Tex {
            bind: self.bind_texture(&view),
            w: size.0 as f32,
            h: size.1 as f32,
            texture: Some(texture),
            name: None,
            smooth: None,
            view: Some(view),
            wrap: Default::default(),
            alpha: Alpha::Opaque,
        });
    }

    /// Pack the 3D depth buffer just drawn into `depth_copy`, 24 bits a
    /// pixel in r g b, where a post pass reads it (COMMON's `ys_depth_raw`).
    pub(super) fn copy_depth(&self, enc: &mut wgpu::CommandEncoder) {
        let (Some((pipe, layout)), Some(out), Some(three)) = (&self.depth_copy_pipe, &self.depth_copy, &self.three) else { return };
        let Some((depth, size)) = &three.depth else { return };
        if (out.w as u32, out.h as u32) != *size {
            return;
        }
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("depth copy"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("depth copy"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: out.view.as_ref().unwrap(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Before drawing a frame or layer whose `posts` run over it: the camera
    /// they see (`post_cam`), from the first of its `scenes3d` that draws
    /// anything, and whether that scene's depth is kept for them (only when
    /// one reads it). Returns the texture post passes bind as their depth.
    pub(super) fn begin_posts(&mut self, posts: &[draw::PostPass], scenes3d: &[draw::Scene3d], logical: (u32, u32)) -> u32 {
        let first = scenes3d.iter().position(|s| !s.draws.is_empty() || s.camera.sky.is_some());
        self.post_cam = match first {
            Some(k) => post_cam(&scenes3d[k].camera, &scenes3d[k].view_proj(logical)),
            None => default_post_cam(),
        };
        self.keep_depth = first.filter(|_| posts.iter().any(|p| self.depth_shaders.contains(&p.0)));
        if self.keep_depth.is_some() { POST_TEXTURE + DEPTH_TEXTURE } else { draw::WHITE_TEXTURE }
    }

    /// After the posts `begin_posts` set up ran.
    pub(super) fn end_posts(&mut self) {
        self.post_cam = default_post_cam();
        self.keep_depth = None;
    }

    /// Draw `layers` (a builder's, inner ones first) each into a frame of
    /// `px` pixels from `layer_pool`, and return those frames' texture ids
    /// in the same order (see `place_layers`). A layer nothing drawn reads
    /// (`read`, from `layers_read`) is left out and keeps its
    /// `LAYER_TEXTURE` id, which reads clear and counts as see-through, as
    /// its image would (a mesh out of view that wears it casts no shadow).
    pub(super) fn draw_layers(&mut self, layers: Vec<draw::Layer>, read: &[bool], px: (u32, u32), logical: (u32, u32)) -> Vec<u32> {
        let mut ids = Vec::new();
        for (k, mut l) in layers.into_iter().enumerate() {
            if l.by_post || !read.get(k).copied().unwrap_or(true) {
                ids.push(draw::LAYER_TEXTURE + k as u32);
                continue;
            }
            place_layers(&mut l.batches, &mut l.scenes3d, &ids);
            place_post_images(&mut l.posts, &ids);
            // A group drawn `into` a smaller image (`into: {size: 0.5}`).
            let px = share_of(px, l.size);
            let out = self.take_layer_target(px);
            let view = self.layer_view(out);
            // A hosted game's frame is laid out on that game's canvas.
            let logical = l.logical.unwrap_or(logical);
            // Its posts' own images take their places, for what comes after it.
            for (slot, id) in self.draw_offscreen(&view, px, logical, [0.0; 4], &l.batches, &l.lights, &l.scenes3d, &l.posts) {
                ids[slot as usize] = id;
            }
            ids.push(out);
        }
        ids
    }

    /// Draw a frame of its own (a layer or a canvas) into `out`, `px`
    /// pixels over a `logical` canvas cleared to `clear`, then run its post
    /// passes over it in turn, each one's result written as it comes out
    /// (`Blend::Copy`), the last into `out`. Returns the images its posts drew
    /// `into`: their slots and texture ids.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_offscreen(
        &mut self,
        out: &wgpu::TextureView,
        px: (u32, u32),
        logical: (u32, u32),
        clear: [f32; 4],
        batches: &[Batch],
        lights: &[draw::LightSet],
        scenes3d: &[draw::Scene3d],
        posts: &[draw::PostPass],
    ) -> Vec<(u32, u32)> {
        let mut made = Vec::new();
        let saved = (self.scaling, self.canvas_clear);
        (self.scaling, self.canvas_clear) = (Scaling::Stretch, Some(clear));
        if posts.is_empty() {
            self.draw_batches(out, px, logical, clear, batches, lights, scenes3d);
        } else {
            let quad = full_quad(logical);
            let mut posts = frame_posts(posts);
            let a = self.take_layer_target(px);
            let b = if posts.iter().filter(|p| p.3.is_none()).count() > 1 { self.take_layer_target(px) } else { a };
            let view = self.layer_view(a);
            let depth = self.begin_posts(&posts, scenes3d, logical);
            self.draw_batches(&view, px, logical, clear, batches, lights, scenes3d);
            self.keep_depth = None;
            let mut src = a;
            for i in 0..posts.len() {
                let (shader, params, images, into) = posts[i];
                if into.is_some() {
                    made.push(self.post_into(&mut posts[i..], src, depth, px, logical, &quad));
                    continue;
                }
                let passes = if shader == draw::BLOOM_POST {
                    self.bloom_pass(src, px, logical, &quad, params, true)
                } else {
                    vec![Batch { normal: Some(depth), images, ..quad_batch(src, self.post_shader(shader, draw::Blend::Copy), params, &quad, draw::Blend::Copy) }]
                };
                if i + 1 == posts.len() {
                    self.draw_batches(out, px, logical, clear, &passes, &[], &[]);
                    break;
                }
                let dst = if src == a { b } else { a };
                let view = self.layer_view(dst);
                self.draw_batches(&view, px, logical, clear, &passes, &[], &[]);
                src = dst;
            }
            self.end_posts();
        }
        (self.scaling, self.canvas_clear) = saved;
        made
    }

    /// Run the first of `posts`, which has an `into`, over frame `src` (`px`
    /// pixels, `depth` its depth) into an image of its own, and give the image
    /// to the posts after it that read it. Until its shader is built the image
    /// is clear. Returns the image's slot and texture id. At Stretch scaling.
    pub(super) fn post_into(&mut self, posts: &mut [draw::PostPass], src: u32, depth: u32, px: (u32, u32), logical: (u32, u32), quad: &[Vertex]) -> (u32, u32) {
        let (shader, params, images, into) = posts[0];
        let draw::PostInto { slot, size } = into.expect("a post with an into");
        let px = share_of(px, size);
        let out = self.take_layer_target(px);
        let view = self.layer_view(out);
        let shader = self.post_shader(shader, draw::Blend::Copy);
        let passes = if shader == 0 {
            Vec::new()
        } else {
            vec![Batch { normal: Some(depth), images, ..quad_batch(src, shader, params, quad, draw::Blend::Copy) }]
        };
        self.draw_batches(&view, px, logical, [0.0; 4], &passes, &[], &[]);
        for t in posts[1..].iter_mut().flat_map(|p| p.2.iter_mut()).filter(|t| **t == draw::LAYER_TEXTURE + slot) {
            *t = out;
        }
        (slot, out)
    }

    /// The next frame of `layer_pool`, made (again) at `size` if it isn't
    /// that size: its texture id.
    pub(super) fn take_layer_target(&mut self, size: (u32, u32)) -> u32 {
        let k = self.layer_next;
        self.layer_next += 1;
        if self.layer_pool.get(k).is_none_or(|t| (t.w as u32, t.h as u32) != size) {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("layer"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.draw_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            // Smooth: drawn by name with `filter: linear` (a group's `into`).
            let smooth = (self.bind_texture_with(&view, &self.linear_sampler), view.clone());
            let tex = Tex {
                bind: self.bind_texture(&view),
                w: size.0 as f32,
                h: size.1 as f32,
                texture: Some(texture),
                name: None,
                smooth: Some(Some(smooth)),
                view: Some(view),
                wrap: Default::default(),
                alpha: Alpha::Soft,
            };
            if k < self.layer_pool.len() {
                self.layer_pool[k] = tex;
            } else {
                self.layer_pool.push(tex);
            }
        }
        POST_TEXTURE + LAYER_POOL + k as u32
    }

    /// A view to draw into frame `id` of `layer_pool`.
    pub(super) fn layer_view(&self, id: u32) -> wgpu::TextureView {
        self.layer_pool[(id - POST_TEXTURE - LAYER_POOL) as usize].texture.as_ref().unwrap().create_view(&Default::default())
    }

    /// The shader a post pass runs, drawing with `blend`: a `defshader`'s
    /// own id, or for a built-in step other than bloom
    /// (`draw::TONEMAP_POST`) its pass. While a shader is being built for
    /// the first time, or when it can't be, the built-in one, which leaves
    /// the picture as it is.
    pub(super) fn post_shader(&mut self, shader: u32, blend: draw::Blend) -> u32 {
        if shader == draw::TONEMAP_POST {
            return TONEMAP_SHADER;
        }
        self.want_pipe(shader, Kind::flat(blend));
        if self.pipes.get(shader, Kind::flat(blend)).is_some() { shader } else { 0 }
    }

    /// Bloom's frames for a `px` post size: each level
    /// half the last, down to BLOOM_LEVELS or 2 pixels, bound to the
    /// linear sampler so the passes read between texels.
    pub(super) fn ensure_bloom(&mut self, px: (u32, u32)) {
        let mut sizes = Vec::new();
        let (mut w, mut h) = px;
        while sizes.len() < BLOOM_LEVELS && (sizes.is_empty() || w.min(h) >= 4) {
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
            sizes.push((w, h));
        }
        if sizes == self.bloom_sizes {
            return;
        }
        self.bloom_targets.clear();
        for &(w, h) in sizes.iter().flat_map(|s| [s, s]) {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("bloom"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.draw_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let bind = self.bind_texture_with(&view, &self.linear_sampler);
            self.bloom_targets.push(Tex {
                bind,
                w: w as f32,
                h: h as f32,
                texture: Some(texture),
                name: None,
                smooth: None,
                view: Some(view),
                wrap: Default::default(),
                alpha: Alpha::Soft,
            });
        }
        self.bloom_sizes = sizes;
    }

    /// Two offscreen frames of `size` pixels for post passes.
    pub(super) fn ensure_post_targets(&mut self, size: (u32, u32)) {
        if self.post_size == size && !self.post_targets.is_empty() {
            return;
        }
        self.post_targets.clear();
        for _ in 0..2 {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("post"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.draw_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let bind = self.bind_texture(&view);
            self.post_targets.push(Tex {
                bind,
                w: size.0 as f32,
                h: size.1 as f32,
                texture: Some(texture),
                name: None,
                smooth: None,
                view: Some(view),
                wrap: Default::default(),
                alpha: Alpha::Soft,
            });
        }
        self.post_size = size;
    }

    pub(super) fn bind_texture(&self, view: &wgpu::TextureView) -> wgpu::BindGroup {
        self.bind_texture_with(view, &self.sampler)
    }

    pub(super) fn bind_texture_with(&self, view: &wgpu::TextureView, sampler: &wgpu::Sampler) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.tex_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        })
    }

    pub(super) fn tex_bind(&self, id: u32, linear: bool) -> &wgpu::BindGroup {
        match id.checked_sub(POST_TEXTURE) {
            // A layer that was never drawn (a renderer without layers): nothing.
            Some(_) if id >= draw::LAYER_TEXTURE => &self.textures[0].bind,
            Some(i) if i >= LAYER_POOL => {
                let t = &self.layer_pool[(i - LAYER_POOL) as usize];
                match (linear, &t.smooth) {
                    (true, Some(Some((smooth, _)))) => smooth,
                    _ => &t.bind,
                }
            }
            Some(DEPTH_TEXTURE) => self.depth_copy.as_ref().map_or(&self.textures[draw::WHITE_TEXTURE as usize].bind, |t| &t.bind),
            Some(i) if i >= BLOOM_TEXTURE => &self.bloom_targets[(i - BLOOM_TEXTURE) as usize].bind,
            Some(i) => &self.post_targets[i as usize].bind,
            None => {
                let t = &self.textures[id as usize];
                match (linear, &t.smooth) {
                    (true, Some(Some((smooth, _)))) => smooth,
                    _ => &t.bind,
                }
            }
        }
    }

    /// Make the smooth copy of sprite `id` (see `Tex::smooth`): the image
    /// read again, its colour spread into transparent pixels so edges
    /// don't darken, with a mip chain, bound to the linear sampler.
    pub(super) fn ensure_smooth(&mut self, id: u32) {
        let Some(t) = self.textures.get(id as usize) else { return };
        if t.smooth.is_some() {
            return;
        }
        let Some(name) = t.name.clone() else {
            self.textures[id as usize].smooth = Some(None);
            return;
        };
        let file = format!("{name}.png");
        let img = match self.net_images.get(&name) {
            Some((img, _)) => Some((**img).clone()),
            None => match self.assets.read(&file) {
                Ok(Some(bytes)) => crate::load::load::<crate::load_media::Png>(&bytes).ok().map(|p| p.0),
                _ => None,
            },
        };
        match img {
            Some(img) => self.set_smooth(id, &mip_chain(img.width(), img.height(), img.into_raw())),
            None => self.textures[id as usize].smooth = Some(None),
        }
    }

    /// Upload the smooth copy of texture `id` from its `mip_chain`.
    pub(super) fn set_smooth(&mut self, id: u32, levels: &preload::Mips) {
        let mut data = Vec::with_capacity(levels.iter().map(|l| l.2.len()).sum());
        for l in levels {
            data.extend_from_slice(&l.2);
        }
        let texture = self.device.create_texture_with_data(
            &self.queue,
            &wgpu::TextureDescriptor {
                label: Some("smooth sprite"),
                size: wgpu::Extent3d { width: levels[0].0, height: levels[0].1, depth_or_array_layers: 1 },
                mip_level_count: levels.len() as u32,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &data,
        );
        let view = texture.create_view(&Default::default());
        let smooth = (self.bind_texture_with(&view, &self.linear_sampler), view);
        self.textures[id as usize].smooth = Some(Some(smooth));
    }

    /// The bind group a 3D draw samples its texture with: the sprite's own,
    /// or with `repeat`, the same image (its smooth copy when `linear`)
    /// with a sampler that repeats (made on first use, kept in `Tex::wrap`;
    /// `ensure_wrap` makes it before the frame is drawn).
    /// Group 3 for a batch whose shader reads images by name: its normal
    /// map (or a post's depth) and its images (`Batch::images`).
    /// A mesh's shader has no normal map there (`normal` None).
    /// One is kept for as long as frames ask for the same views.
    pub(super) fn image_bind(&self, normal: Option<u32>, images: &[u32; draw::IMAGE_SLOTS]) -> wgpu::BindGroup {
        let view = |id: u32| self.tex_view(id).unwrap_or_else(|| self.clear_view.clone());
        // An image a shader reads by name is sampled through its mip chain
        // when it has one (`ensure_smooth`).
        let mipped = |id: u32| match self.textures.get(id as usize).filter(|_| id < POST_TEXTURE).and_then(|t| t.smooth.as_ref()) {
            Some(Some((_, v))) => v.clone(),
            _ => view(id),
        };
        let views = std::array::from_fn(|k| match k {
            0 => view(normal.unwrap_or(0)),
            _ if images[k - 1] == 0 => self.clear_view.clone(),
            _ => mipped(images[k - 1]),
        });
        let mut kept = self.image_binds.borrow_mut();
        let now = kept.frame;
        if let Some((bind, used)) = kept.made.get_mut(&views) {
            *used = now;
            return bind.clone();
        }
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&views[0]) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::Sampler(&self.linear_sampler) },
            wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Sampler(&self.wrap_samplers[5]) },
        ];
        for (k, v) in views[1..].iter().enumerate() {
            entries.push(wgpu::BindGroupEntry { binding: 2 + k as u32, resource: wgpu::BindingResource::TextureView(v) });
        }
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("images"), layout: &self.image_layout, entries: &entries });
        kept.made.insert(views, (bind.clone(), now));
        bind
    }

    /// A view of texture `id` (any of `tex_bind`'s), if it has one.
    pub(super) fn tex_view(&self, id: u32) -> Option<wgpu::TextureView> {
        let t = match id.checked_sub(POST_TEXTURE) {
            Some(_) if id >= draw::LAYER_TEXTURE => None,
            Some(i) if i >= LAYER_POOL => self.layer_pool.get((i - LAYER_POOL) as usize),
            Some(DEPTH_TEXTURE) => self.depth_copy.as_ref(),
            Some(i) if i >= BLOOM_TEXTURE => self.bloom_targets.get((i - BLOOM_TEXTURE) as usize),
            Some(i) => self.post_targets.get(i as usize),
            None => self.textures.get(id as usize),
        }?;
        t.view.clone().or_else(|| Some(t.texture.as_ref()?.create_view(&Default::default())))
    }

    pub(super) fn tex_bind3d(&self, d: &draw::Draw3d) -> &wgpu::BindGroup {
        let wrapped = wrap_index(d.linear, d.repeat).and_then(|i| self.textures.get(d.texture as usize)?.wrap[i].as_ref());
        wrapped.unwrap_or_else(|| self.tex_bind(d.texture, d.linear))
    }

    /// Does a 3D draw of `d`'s mesh and image blend with what is behind it?
    /// An image with texels between clear and opaque does, and so does one
    /// with clear texels drawn smoothly (its edges blend).
    pub(super) fn see_through(&self, d: &draw::Draw3d) -> bool {
        let mesh = self.meshes.get(d.mesh as usize).is_some_and(|m| m.see_through);
        let image = self.textures.get(d.texture as usize).map_or(Alpha::Soft, |t| t.alpha);
        mesh || (!d.solid && (image == Alpha::Soft || (image == Alpha::Cutout && d.linear)))
    }

    pub(super) fn ensure_wrap(&mut self, d: &draw::Draw3d) {
        let Some(i) = wrap_index(d.linear, d.repeat) else { return };
        let Some(t) = self.textures.get(d.texture as usize) else { return };
        if t.wrap[i].is_some() {
            return;
        }
        let view = match (&t.smooth, &t.view) {
            (Some(Some((_, smooth))), _) if d.linear => smooth,
            (_, Some(own)) => own,
            _ => return,
        };
        let bind = self.bind_texture_with(view, &self.wrap_samplers[i]);
        self.textures[d.texture as usize].wrap[i] = Some(bind);
    }
}
