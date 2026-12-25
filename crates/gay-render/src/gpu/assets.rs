//! Assets on the GPU: textures, meshes, shaders, particles and fonts, and reloading them.

use super::*;

/// What a `defshader` shader's pipelines are made from, besides the frame's
/// format: shaders with equal ones share them, whatever their names.
#[derive(PartialEq, Eq, Hash)]
struct BuiltFrom {
    /// Its 2D and mesh modules; None where it can't draw.
    wgsl: Option<String>,
    wgsl3d: Option<String>,
    images: bool,
    each: bool,
}

/// A shader's pipelines, kept over a change of the shader table (see the
/// tables of the same names in `Gpu` and `Three`).
struct Built {
    two: [wgpu::RenderPipeline; draw::Blend::ALL.len()],
    extra: Vec<(draw::Blend, wgpu::RenderPipeline)>,
    three: Option<([wgpu::RenderPipeline; 2], (wgpu::ShaderModule, bool, bool))>,
    culled: Vec<(usize, draw::Cull, wgpu::RenderPipeline)>,
}

impl Gpu {
    pub(super) fn add_texture(&mut self, w: u32, h: u32, rgba: &[u8]) -> u32 {
        self.make_texture(w, h, rgba, wgpu::TextureUsages::empty()).0
    }

    pub(super) fn make_texture(&mut self, w: u32, h: u32, rgba: &[u8], usage: wgpu::TextureUsages) -> (u32, wgpu::Texture) {
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let texture = self.device.create_texture_with_data(
            &self.queue,
            &wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | usage,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            rgba,
        );
        let view = texture.create_view(&Default::default());
        let bind = self.bind_texture(&view);
        let alpha = Alpha::of(rgba);
        self.textures.push(Tex { bind, w: w as f32, h: h as f32, texture: None, name: None, smooth: None, view: Some(view), wrap: Default::default(), alpha });
        ((self.textures.len() - 1) as u32, texture)
    }

    /// (Re)build pipelines when the game's `defshader` table changed. A
    /// shader that is as it was keeps its pipelines, so a hosted game that
    /// opens or closes costs its own shaders only, not every open game's.
    /// Returns one message per shader that failed to compile; those draw
    /// with the built-in shader instead.
    pub fn set_shaders(&mut self, shaders: &serde_json::Value) -> Vec<String> {
        if *shaders == self.shader_source {
            return Vec::new();
        }
        let mut old = std::mem::take(&mut self.shader_results);
        for (name, info) in shaders.as_object().into_iter().flatten() {
            let same = self.shader_source.get(name) == Some(info);
            let result = old.remove(name).filter(|_| same).unwrap_or_else(|| compile_shader(name, info));
            self.shader_results.insert(name.clone(), result);
        }
        self.shader_source = shaders.clone();
        let built = self.take_built();
        self.depth_shaders.clear();
        self.sun_shaders.clear();
        self.shader_names.clear();
        self.shader_images.clear();
        self.each_shaders.clear();
        self.shaders3d.clear();
        self.warping.clear();
        self.smoothing.clear();
        let mut problems = Vec::new();
        for name in shaders.as_object().into_iter().flatten().map(|(name, _)| name) {
            let sh = match &self.shader_results[name] {
                Ok(sh) => sh.clone(),
                Err(e) => {
                    problems.push(e.clone());
                    continue;
                }
            };
            let id = self.pipelines.len() as u32;
            let each = sh.params.iter().any(|p| p.each.is_some());
            let key = BuiltFrom { wgsl: sh.wgsl.clone().ok(), wgsl3d: sh.wgsl3d.clone().ok(), images: !sh.images.is_empty(), each };
            let kept = built.get(&key);
            let layout = if key.images { &self.image_pipeline_layout } else { &self.pipeline_layout };
            // A mesh-only shader keeps a slot: 2D draws with it are refused (`shader_works`).
            let (pipeline, wgsl) = match (&key.wgsl, kept) {
                (Some(src), Some(b)) => (b.two.clone(), src.clone()),
                (Some(src), None) => (make_pipelines(&self.device, layout, self.draw_format, src), src.clone()),
                (None, _) => (self.pipelines[0].clone(), self.pipeline_wgsl[0].clone()),
            };
            self.pipelines.push(pipeline);
            self.pipeline_wgsl.push(wgsl);
            if let Some(b) = kept {
                self.extra_pipelines.extend(b.extra.iter().map(|(blend, p)| ((id, *blend), p.clone())));
                if let (Some(t), Some((pipes, module))) = (&mut self.three, &b.three) {
                    t.shaders.insert(id, pipes.clone());
                    t.modules.insert(id, module.clone());
                    t.culled.extend(b.culled.iter().map(|(blend, cull, p)| ((Some(id), *blend, *cull), p.clone())));
                }
            }
            if sh.reads_depth {
                self.depth_shaders.insert(id);
            }
            if sh.reads_sun {
                self.sun_shaders.insert(id);
            }
            if key.images {
                self.shader_images.insert(id, sh.images);
            }
            if each {
                self.each_shaders.insert(id, sh.params.clone());
            }
            if sh.warps {
                self.warping.insert(id);
            }
            if sh.reads_smooth {
                self.smoothing.insert(id);
            }
            self.shaders3d.insert(id, (sh.wgsl.err(), sh.wgsl3d));
            self.shader_names.insert(sh.name, (id, sh.params));
        }
        problems
    }

    /// Take the `defshader` shaders' pipelines out of the tables that hold
    /// them by id, by what they were made from. The built-in ones stay.
    fn take_built(&mut self) -> HashMap<BuiltFrom, Built> {
        let mut built = HashMap::new();
        for (i, two) in self.pipelines.drain(1..).enumerate() {
            let id = i as u32 + 1;
            let Some((two_error, three)) = self.shaders3d.get(&id) else { continue };
            let key = BuiltFrom {
                wgsl: two_error.is_none().then(|| self.pipeline_wgsl[id as usize].clone()),
                wgsl3d: three.clone().ok(),
                images: self.shader_images.contains_key(&id),
                each: self.each_shaders.contains_key(&id),
            };
            let extra = self.extra_pipelines.iter().filter(|(k, _)| k.0 == id).map(|(k, p)| (k.1, p.clone())).collect();
            let three = self.three.as_ref().and_then(|t| Some((t.shaders.get(&id)?.clone(), t.modules.get(&id)?.clone())));
            let culled = self.three.iter().flat_map(|t| &t.culled).filter(|(k, _)| k.0 == Some(id)).map(|(k, p)| (k.1, k.2, p.clone())).collect();
            built.insert(key, Built { two, extra, three, culled });
        }
        self.pipeline_wgsl.truncate(1);
        self.extra_pipelines.retain(|k, _| k.0 == 0 || k.0 >= BLOOM_SHADER);
        if let Some(t) = &mut self.three {
            t.shaders.clear();
            t.modules.clear();
            t.culled.retain(|k, _| k.0.is_none());
        }
        built
    }

    /// Take the game's particle systems (crates/gay-core/prelude/56-particle-file.ys
    /// `particle-registry`: `{name system-or-{"error" why}}`).
    pub fn set_particles(&mut self, systems: &serde_json::Value) {
        self.particles.set(systems);
    }

    /// Read hosted game `id`'s assets (sprites, fonts, atlases, meshes) from
    /// `assets`, for its `viewport`. Mounting again (a game reopened from
    /// another folder) forgets what was loaded.
    pub fn mount(&mut self, id: &str, assets: impl Assets + 'static) {
        let again = self.assets.hosted.insert(id.to_string(), Box::new(assets)).is_some();
        if again {
            self.reload_assets();
        }
    }

    /// Forget loaded sprites and fonts so changed asset files are picked up
    /// (a code reload, a hosted game mounted again). Meshes the game made
    /// (`mesh-make`) stay: no file can bring them back, and the game's state
    /// outlives a reload, so it would not make them again.
    pub fn reload_assets(&mut self) {
        self.forget_loading();
        let made: Vec<(String, GpuMesh)> = self
            .made_meshes
            .iter()
            .filter_map(|n| match self.mesh_names.get(n) {
                Some(Ok(id)) => {
                    Some((n.clone(), std::mem::replace(&mut self.meshes[*id as usize], GpuMesh::empty())))
                }
                _ => None,
            })
            .collect();
        self.textures.truncate(GLYPH_TEXTURE as usize + 1);
        self.glyphs.pages.truncate(1);
        self.by_name.clear();
        self.canvases.clear();
        self.spare_slots.clear();
        self.atlases.clear();
        self.fonts.clear();
        self.stacks.clear();
        self.glyphs.clear();
        self.meshes.clear();
        self.mesh_names.clear();
        self.rigs.clear();
        self.mesh_textures.clear();
        self.posed.clear();
        self.outlined = Default::default();
        self.stale_meshes.clear();
        self.made_meshes.clear();
        self.stale_sprites.clear();
        for (name, gm) in made {
            self.meshes.push(gm);
            self.mesh_names.insert(name.clone(), Ok((self.meshes.len() - 1) as u32));
            self.made_meshes.insert(name);
        }
    }

    /// Drop what a thread is still reading (preload.rs): it may be the old
    /// files. The next ask reads them again.
    fn forget_loading(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.loader = Default::default();
        }
    }

    /// Forget every asset and every made mesh: another game takes over.
    pub fn clear_assets(&mut self) {
        self.made_meshes.clear();
        self.net_images.clear();
        self.live.clear();
        self.live_versions.clear();
        self.reload_assets();
    }

    /// A `mesh-make` or `mesh-free` effect (crates/gay-formats/src/load.rs `MeshVerts`): upload
    /// the mesh under its name, replacing any mesh of that name, or drop it.
    /// Draw commands find it by name like an asset mesh. Bad data is
    /// reported and changes nothing.
    pub fn mesh_effect(&mut self, e: &serde_json::Value) {
        if let Some(name) = e.get("mesh-free") {
            match name.as_str() {
                Some(n) => self.free_mesh(n),
                None => gay_formats::note!("mesh-free wants a name, not {name}"),
            }
            return;
        }
        match crate::load::load::<crate::load::MeshVerts>(e) {
            Ok(v) => self.make_mesh(&v.name, crate::mesh::MeshData::from_verts(&v)),
            Err(err) => gay_formats::note!("{err}"),
        }
    }

    pub(super) fn upload_mesh(&self, m: &crate::mesh::MeshData) -> GpuMesh {
        self.upload_mesh_verts(m, &crate::mesh::gpu_verts(&m.verts))
    }

    /// [`Gpu::upload_mesh`] with `m`'s vertices already made (`gpu_verts`).
    pub(super) fn upload_mesh_verts(&self, m: &crate::mesh::MeshData, verts: &[crate::mesh::GpuVertex3]) -> GpuMesh {
        let buffers = (!m.indices.is_empty()).then(|| {
            (
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh"),
                    contents: bytemuck::cast_slice(verts),
                    // COPY_DST: a posed mesh's slot is written in place.
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                }),
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh"),
                    contents: bytemuck::cast_slice(&m.indices),
                    usage: wgpu::BufferUsages::INDEX,
                }),
            )
        });
        let see_through = m.verts.iter().any(|v| v.color[3] < 1.0);
        GpuMesh { buffers, count: m.indices.len() as u32, bounds: m.bounds(), see_through, parts: m.parts.clone().into() }
    }

    /// Keep the mesh file loaded for draws of `name` (scoped or not), or why
    /// it could not be: its triangles, rig and own image.
    pub(super) fn put_mesh(&mut self, name: &str, loaded: Result<preload::LoadedMesh, String>) -> Result<u32, String> {
        let r = loaded.map(|m| {
            let gm = self.upload_mesh(&m.mesh);
            self.meshes.push(gm);
            let mut id = (self.meshes.len() - 1) as u32;
            if let Some(old) = self.stale_meshes.remove(name) {
                self.meshes.swap(old as usize, id as usize);
                self.meshes.pop();
                id = old;
            }
            match m.rig {
                Some(rig) => self.rigs.insert(id, Arc::new(rig)),
                None => self.rigs.remove(&id),
            };
            match m.image {
                Some((img, levels, repeat)) => {
                    let image = format!("{name}#texture");
                    self.add_image(&image, img);
                    if let Some(levels) = levels
                        && let Some((tex, ..)) = self.sprite(&image)
                    {
                        self.set_smooth(tex, &levels);
                    }
                    self.mesh_textures.insert(id, (image, repeat));
                }
                None => {
                    self.mesh_textures.remove(&id);
                }
            }
            self.forget_poses(id);
            id
        });
        if let Err(e) = &r {
            gay_formats::note!("mesh {e}");
        }
        self.mesh_names.insert(name.to_string(), r.clone());
        r
    }

    /// Keep the image file loaded for draws of `name`, or that it has none.
    pub(super) fn put_sprite(&mut self, name: &str, img: Result<image::RgbaImage, String>) -> Option<u32> {
        let id = match img {
            Ok(img) => {
                let mut id = self.add_texture(img.width(), img.height(), &img);
                if let Some(old) = self.stale_sprites.remove(name) {
                    self.textures.swap(old as usize, id as usize);
                    self.textures.pop();
                    id = old;
                }
                self.textures[id as usize].name = Some(name.to_string());
                Some(id)
            }
            Err(e) => {
                gay_formats::note!("sprite {e}");
                None
            }
        };
        self.by_name.insert(name.to_string(), id);
        id
    }

    /// Put `m` under `name`: in the slot the name already has (its draws
    /// keep their id), else in a freed one or a new one.
    pub fn make_mesh(&mut self, name: &str, m: crate::mesh::MeshData) {
        let gm = self.upload_mesh(&m);
        let slot = match self.mesh_names.get(name) {
            Some(Ok(id)) => Some(*id),
            _ => self.stale_meshes.remove(name),
        };
        let id = match slot {
            Some(id) => {
                self.meshes[id as usize] = gm;
                self.rigs.remove(&id);
                self.mesh_textures.remove(&id);
                self.forget_poses(id);
                id
            }
            None => {
                self.meshes.push(gm);
                (self.meshes.len() - 1) as u32
            }
        };
        self.mesh_names.insert(name.to_string(), Ok(id));
        self.made_meshes.insert(name.to_string());
    }

    /// Forget the mesh `name` (any mesh): its buffers and its file's own
    /// image go, and a draw of the name looks for an asset again.
    pub fn free_mesh(&mut self, name: &str) {
        self.made_meshes.remove(name);
        #[cfg(not(target_arch = "wasm32"))]
        self.loader.cancel_mesh(name);
        if let Some(Ok(id)) = self.mesh_names.remove(name) {
            self.meshes[id as usize] = GpuMesh::empty();
            self.rigs.remove(&id);
            if let Some((image, _)) = self.mesh_textures.remove(&id) {
                self.drop_image(&image);
            }
            self.forget_poses(id);
            self.stale_meshes.insert(name.to_string(), id);
        }
    }

    /// Free the posed copies of mesh `id`: its file or rig changed (a reload
    /// keeps the id), so a pose with the same clip and time is stale.
    pub(super) fn forget_poses(&mut self, id: u32) {
        for p in &mut self.posed {
            if p.base == Some(id) {
                p.base = None;
                p.key.clear();
                self.meshes[p.id as usize] = GpuMesh::empty();
            }
        }
    }

    /// Forget only what these files (`assets/...`, as a game wrote them) could
    /// have loaded: a sprite, a sheet's atlas, a font (and every glyph drawn
    /// with one), a mesh. Any other path (a mesh's .bin or .mtl, a renamed
    /// folder) drops every mesh and whatever was loaded from inside it as a
    /// folder. Everything else stays loaded.
    pub fn invalidate_assets(&mut self, paths: &[String]) {
        self.forget_loading();
        for p in paths {
            let Some(file) = p.strip_prefix("assets/") else { continue };
            let lower = file.to_ascii_lowercase();
            let stem = |ext: &str| file.get(..file.len() - ext.len()).map(str::to_string);
            if lower.ends_with(".png") {
                if let Some(name) = stem(".png")
                    && let Some(Some(id)) = self.by_name.remove(&name)
                {
                    self.stale_sprites.insert(name, id);
                }
            } else if lower.ends_with(".atlas.json") {
                if let Some(name) = stem(".atlas.json") {
                    self.atlases.remove(&name);
                }
            } else if lower.ends_with(".ttf") || lower.ends_with(".otf") {
                if let Some(name) = stem(".ttf") {
                    self.fonts.remove(&name);
                }
                self.stacks.clear();
                self.glyphs.clear();
            } else if [".obj", ".glb", ".gltf"].iter().any(|e| lower.ends_with(e)) {
                let ext = file.rfind('.').map_or("", |i| &file[i..]);
                let bare = &file[..file.len() - ext.len()];
                let hit: Vec<String> = self
                    .mesh_names
                    .keys()
                    .filter(|k| !self.made_meshes.contains(*k))
                    .filter(|k| {
                        let k = draw::unscope(k).map_or(k.as_str(), |(_, b)| b);
                        k == file || k == bare
                    })
                    .cloned()
                    .collect();
                for k in hit {
                    if let Some(Ok(id)) = self.mesh_names.remove(&k) {
                        self.stale_meshes.insert(k, id);
                    }
                }
            } else {
                // A folder (renamed or deleted): what was loaded from inside it.
                let inside = format!("{file}/");
                let sprites: Vec<String> = self.by_name.keys().filter(|k| k.starts_with(&inside)).cloned().collect();
                for name in sprites {
                    if let Some(Some(id)) = self.by_name.remove(&name) {
                        self.stale_sprites.insert(name, id);
                    }
                }
                self.atlases.retain(|k, _| !k.starts_with(&inside));
                if self.fonts.keys().any(|k| k.starts_with(&inside)) {
                    self.fonts.retain(|k, _| !k.starts_with(&inside));
                    self.stacks.clear();
                    self.glyphs.clear();
                }
                let made = &self.made_meshes;
                let (keep, drop): (Vec<_>, Vec<_>) = self.mesh_names.drain().partition(|(k, _)| made.contains(k));
                self.mesh_names.extend(keep);
                for (k, r) in drop {
                    if let Ok(id) = r {
                        self.stale_meshes.insert(k, id);
                    }
                }
            }
        }
    }

    /// Draw the CJK characters a font lacks with `f` (the `font-fallback`
    /// effect), or as the font's missing glyph (None). Either way they take
    /// their cell's width (`fonts::cell_advance`), as text-width measures them.
    pub fn set_font_fallback(&mut self, f: Option<FontFallback>) {
        self.fallback = f;
        self.glyphs.clear();
    }

    /// Draw what a font lacks with the first of its fallback fonts that has
    /// it (the config's `fonts`, crates/gay-render/src/fonts.rs fallbacks), as text-width
    /// measures it. The same lists again change nothing.
    pub fn set_font_fallbacks(&mut self, f: &fonts::Fallbacks) {
        if *f != self.font_fallbacks {
            self.font_fallbacks = f.clone();
            self.stacks.clear();
            self.glyphs.clear();
        }
    }

    pub(super) fn load_font(&mut self, name: &str) -> Option<FontArc> {
        if let Some(f) = self.fonts.get(name) {
            return f.clone();
        }
        // assets/<name>.ttf, else .otf; neither is no font (and no message).
        let mut found = None;
        for file in [format!("{name}.ttf"), format!("{name}.otf")] {
            match self.assets.read(&file) {
                Ok(None) => return None,
                Ok(Some(bytes)) => {
                    // The same bytes again for shaping; a font HarfRust
                    // can't read is drawn a character at a time.
                    let shaper = crate::shaping::register(bytes.clone()).ok();
                    self.shapers.insert(name.to_string(), shaper);
                    found = Some(crate::load::load::<crate::load_media::Font>(bytes).map(|f| f.0).map_err(|e| format!("{file}: {e}")));
                    break;
                }
                Err(_) => {}
            }
        }
        let f = match found {
            Some(Ok(f)) => Some(f),
            Some(Err(e)) => {
                gay_formats::note!("font {e}");
                None
            }
            None => None,
        };
        self.fonts.insert(name.to_string(), f.clone());
        f
    }
}
