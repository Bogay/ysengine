//! Drawing `canvas` images (`draw::Builder::canvas`), and the ones that read
//! their own last picture (`feedback: true`).

use super::*;

impl Gpu {
    /// An empty image for a canvas of `size` pixels over `background`.
    fn canvas_tex(&self, size: (u32, u32), background: [f32; 4]) -> Tex {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("canvas"),
            // COPY_SRC: an fs write of the canvas reads it back (canvas_copy).
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.draw_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        // Drawn smoothly it is sampled bilinearly (no mip levels:
        // they would have to be made again at every change).
        let smooth = (self.bind_texture_with(&view, &self.linear_sampler), view.clone());
        Tex {
            bind: self.bind_texture(&view),
            w: size.0 as f32,
            h: size.1 as f32,
            texture: Some(texture),
            name: None,
            smooth: Some(Some(smooth)),
            view: Some(view),
            wrap: Default::default(),
            // An opaque background stays opaque under what is drawn over it.
            alpha: if background[3] >= 1.0 { Alpha::Opaque } else { Alpha::Soft },
        }
    }

    /// Count the canvases drawn inside canvas `name` as used this frame, when
    /// it is shown again without being drawn.
    pub(super) fn keep_inner_canvases(&mut self, name: &str) {
        let mut names = self.canvases.get(name).map(|c| c.inner.clone()).unwrap_or_default();
        while let Some(n) = names.pop() {
            if let Some(c) = self.canvases.get_mut(&n).filter(|c| !c.seen) {
                c.seen = true;
                names.extend(c.inner.iter().cloned());
            }
        }
    }

    /// Let the canvas `name` and its images go.
    pub(super) fn drop_canvas(&mut self, name: &str) {
        if let Some(c) = self.canvases.remove(name) {
            c.slots().for_each(|id| self.free_slot(id));
        }
    }

    /// Draw `feedback` canvas `name` once for each tick since it was last
    /// drawn (at most `MAX_FEEDBACK_STEPS`), its own name reading the
    /// picture before. A new one reads its background, and so does one
    /// whose size changed or whose game went back in time.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn feed_canvas(&mut self, name: &str, size: (u32, u32), background: [f32; 4], cmds: &serde_json::Value, scope: &str, linear: bool, key: u64) -> Vec<String> {
        let (tick, time) = (self.tick, self.time);
        let last = self.canvases.get(name).filter(|c| c.size == size).and_then(|c| c.feedback).filter(|f| f.tick <= tick);
        let (steps, dt) = match last {
            Some(f) => {
                let ticks = tick - f.tick;
                (ticks.min(MAX_FEEDBACK_STEPS), (time - f.time) / ticks.max(1) as f32)
            }
            None => {
                self.drop_canvas(name);
                let [id, prev] = [(); 2].map(|()| {
                    let tex = self.canvas_tex(size, background);
                    let view = tex.view.clone().unwrap();
                    self.draw_offscreen(&view, size, size, background, &[], &[], &[], &[]);
                    self.put_texture(tex)
                });
                let feedback = Some(Feedback { prev, tick, time });
                self.canvases.insert(name.to_string(), Canvas { id, size, key: 0, seen: true, version: 0, deps: Vec::new(), inner: Vec::new(), feedback });
                (1, 0.0)
            }
        };
        let mut problems = Vec::new();
        for left in (0..steps).rev() {
            let c = self.canvases.get_mut(name).unwrap();
            let f = c.feedback.as_mut().unwrap();
            (f.tick, f.time) = (tick, time);
            // The slots stay, their images change places: `id` is always the newest.
            let (id, prev) = (c.id, f.prev);
            self.textures.swap(id as usize, prev as usize);
            self.time = time - dt * left as f32;
            problems = self.paint_canvas(name, size, background, cmds, scope, linear, key);
        }
        self.time = time;
        problems
    }

    /// Put `tex` in a spare slot of `textures`, or a new one.
    pub(super) fn put_texture(&mut self, tex: Tex) -> u32 {
        match self.spare_slots.pop() {
            Some(id) => {
                self.textures[id as usize] = tex;
                id
            }
            None => {
                self.textures.push(tex);
                (self.textures.len() - 1) as u32
            }
        }
    }

    /// Draw `cmds` into canvas `name`'s image, made (again) when it has none
    /// of that size (`Textures::canvas_draw`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_canvas(&mut self, name: &str, size: (u32, u32), background: [f32; 4], cmds: &serde_json::Value, scope: &str, linear: bool, key: u64) -> Vec<String> {
        let old = self.canvases.get(name).map(|c| (c.id, c.size));
        let id = match old {
            Some((id, s)) if s == size => id,
            _ => {
                let tex = self.canvas_tex(size, background);
                match old {
                    Some((id, _)) => {
                        self.textures[id as usize] = tex;
                        id
                    }
                    None => self.put_texture(tex),
                }
            }
        };
        // Known (at its new size) before it is drawn, so what it draws sees it.
        self.canvas_draws += 1;
        let feedback = self.canvases.get(name).and_then(|c| c.feedback);
        self.canvases.insert(name.to_string(), Canvas { id, size, key: 0, seen: true, version: self.canvas_draws, deps: Vec::new(), inner: Vec::new(), feedback });
        let missing = std::mem::take(&mut self.pipes.missing);
        self.drawing_canvases.push(Drawing { name: name.to_string(), deps: Vec::new(), inner: Vec::new() });
        let mut problems = Vec::new();
        let (mut batches, mut scenes3d, lights, mut posts, layers) = {
            let mut b = draw::Builder::new(self);
            b.linear = linear;
            b.scope = scope.to_string();
            b.logical = Some(size);
            // A hosted game's canvas is a frame of that game's own.
            b.frame_of_its_own();
            for cmd in cmds.as_array().into_iter().flatten() {
                if let Err(e) = b.command(cmd) {
                    problems.push(e);
                }
            }
            let mut scenes3d = vec![b.scene];
            scenes3d.append(&mut b.clipped);
            (b.batches, scenes3d, b.lights, b.posts, b.layers)
        };
        if !self.in_frame && self.drawing_canvases.len() == 1 {
            // Drawn outside a frame (`render` takes the pool back otherwise).
            self.layer_next = 0;
        }
        let read = self.layers_read(&layers, &batches, &scenes3d, &posts, size);
        let ids = self.draw_layers(layers, &read, size, size);
        place_layers(&mut batches, &mut scenes3d, &ids);
        place_post_images(&mut posts, &ids);
        let view = self.textures[id as usize].view.clone().unwrap();
        // Its posts cover the canvas.
        self.draw_offscreen(&view, size, size, background, &batches, &lights, &scenes3d, &posts);
        if let (Some(d), Some(c)) = (self.drawing_canvases.pop(), self.canvases.get_mut(name)) {
            // Drawn again next frame when something was left out.
            c.key = if self.pipes.missing { 0 } else { key };
            (c.deps, c.inner) = (d.deps, d.inner);
        }
        self.pipes.missing |= missing;
        problems
    }
}
