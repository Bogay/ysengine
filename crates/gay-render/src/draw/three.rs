//! 3D commands: meshes, billboards, ribbons, 3D textures and particles.

use super::*;

impl<'a> Builder<'a> {
    pub(super) fn command3d<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<(), String> {
        use crate::mesh;
        if cmd.get("camera3d").is_some() {
            let mut camera = mesh::Camera::parse(cmd)?;
            camera.sky = self.sky(cmd)?;
            camera.fog = parse_fog(cmd, camera.far, camera.sky.is_some())?;
            if self.no_sky {
                camera.sky = None;
            }
            self.scene3d().0.camera = camera;
        } else if let Some(dir) = cmd.get("light3d") {
            let d = mesh::Light::default();
            let lin3 = |v: Option<N>, d: [f32; 3]| match v {
                None => Ok(d),
                Some(v) => parse_color(v).map(|c| [c[0], c[1], c[2]]).ok_or(format!("light3d: bad color {}", v.to_json())),
            };
            if let Some(pos) = cmd.get("pos") {
                // A point light, or with a direction or a `cone` a spot light.
                if !(dir.is_null() || dir.as_bool() == Some(true) || dir.as_str().is_some() || fixed::<N, 3>(Some(dir)).is_some()) {
                    return Err("light3d with pos needs true (a point light) or a direction [x y z] (a spot light)".into());
                }
                let spot = crate::lamps::spot(cmd, self.xf3.as_ref())?;
                let Some(p) = fixed::<N, 3>(Some(pos)) else { return Err("light3d pos needs [x y z]".into()) };
                let p = match self.xf3 {
                    Some(g) => mesh::transform_point(&g, p),
                    None => p,
                };
                let positive = |k: &str, d: f32| match cmd.get(k) {
                    None => Ok(d),
                    Some(v) => match v.as_f64() {
                        Some(x) if x > 0.0 && x.is_finite() => Ok(x as f32),
                        _ => Err(format!("light3d {k} needs a number above 0, not {}", v.to_json())),
                    },
                };
                let range = positive("range", 5.0)?;
                let energy = match cmd.get("energy") {
                    None => 1.0,
                    Some(v) => match v.as_f64() {
                        Some(x) if x >= 0.0 && x.is_finite() => x as f32,
                        _ => return Err(format!("light3d energy needs a number, 0 or more, not {}", v.to_json())),
                    },
                };
                let color = lin3(cmd.get("color"), [1.0; 3])?.map(|c| c * energy);
                self.scene3d().0.points.push(mesh::PointLight { pos: p, color, range, spot });
                return Ok(());
            }
            let dir = match fixed(Some(dir)) {
                Some([x, y, z]) if x != 0.0 || y != 0.0 || z != 0.0 => mesh::normalize([x, y, z]),
                _ if dir.is_null() || dir.as_bool() == Some(true) => d.dir,
                _ => return Err("light3d needs a direction [x y z]".into()),
            };
            let shadows = match cmd.get("shadows") {
                None => None,
                Some(v) if v.as_bool() == Some(false) || v.is_null() => None,
                Some(v) if v.as_bool() == Some(true) => Some(mesh::Shadows::default()),
                Some(v) if v.get("size").is_some() || v.get("distance").is_some() || v.get("soft").is_some() || v.get("cascades").is_some() => {
                    let dflt = mesh::Shadows::default();
                    let num = |k: &str, d: f32, lo: f32, hi: f32| match v.get(k) {
                        None => Ok(d),
                        Some(x) => match x.as_f64() {
                            Some(x) if x >= lo as f64 && x <= hi as f64 => Ok(x as f32),
                            _ => Err(format!("light3d shadows {k} needs a number from {lo} to {hi}, not {}", x.to_json())),
                        },
                    };
                    Some(mesh::Shadows {
                        size: num("size", dflt.size as f32, 64.0, 8192.0)?.round() as u32,
                        distance: num("distance", dflt.distance, 0.01, 1e6)?,
                        soft: num("soft", dflt.soft, 0.0, 8.0)?,
                        cascades: num("cascades", dflt.cascades as f32, 1.0, mesh::MAX_CASCADES as f32)?.round() as usize,
                    })
                }
                Some(v) => return Err(format!("light3d shadows is true or {{size distance soft cascades}}, not {}", v.to_json())),
            };
            // `ambient: sky` or `{sky: k}`: from the camera's sky.
            let ambient = cmd.get("ambient");
            let ambient_sky = match ambient {
                Some(v) if v.as_str() == Some("sky") => Some(1.0),
                Some(v) if v.is_map() => match v.get("sky").and_then(N::as_f64) {
                    Some(k) if k >= 0.0 && k.is_finite() => Some(k as f32),
                    _ => return Err(format!("light3d ambient is a color, sky or {{sky: k}} (k 0 or more), not {}", v.to_json())),
                },
                _ => None,
            };
            let ambient = if ambient_sky.is_some() { d.ambient } else { lin3(ambient, d.ambient)? };
            let light = mesh::Light { dir, color: lin3(cmd.get("color"), d.color)?, ambient, ambient_sky, shadows };
            self.scene3d().0.light = light;
        } else if let Some(list) = cmd.get("meshes") {
            return self.meshes(cmd, list);
        } else if let Some(list) = cmd.get("billboards") {
            return self.billboards(cmd, list);
        } else if let Some(list) = cmd.get("ribbon") {
            return self.ribbon(cmd, list);
        } else if let Some(name) = cmd.get("mesh") {
            let Some(name) = name.as_str() else { return Err("mesh needs a name".into()) };
            let Some(bands) = lod_bands(cmd, name, "mesh")? else { return self.mesh_band(cmd, name, None, true) };
            let model = mesh::model_matrix(cmd)?;
            let model = self.xf3.map_or(model, |g| mesh::mul(&g, &model));
            let at = [model[12], model[13], model[14]];
            let mut problem = Ok(());
            for (k, (near, far, band)) in bands.iter().enumerate() {
                if let Some(band) = band {
                    problem = problem.and(self.mesh_band(cmd, band, Some(Lod { at, near: *near, far: *far }), k == 0));
                }
            }
            return problem;
        } else if cmd.get("billboard").is_some() {
            let t = self.texture3d(cmd, "billboard", "billboard")?;
            let (texture, mut uv_rect, [rw, rh]) = (t.texture, t.uv_rect, t.size);
            if texture == 1 {
                return Err("billboard needs an image name".into());
            }
            let w = num(cmd, "w", 1.0);
            let h = num(cmd, "h", if rw > 0.0 { w * rh / rw } else { w });
            let pos = match cmd.get("pos") {
                None => [0.0; 3],
                Some(p) => fixed(Some(p)).ok_or("billboard pos needs [x y z]")?,
            };
            let (pivot, lock_y, flip) = billboard_keys(cmd, "billboard")?;
            if flip {
                uv_rect[0] += uv_rect[2];
                uv_rect[2] = -uv_rect[2];
            }
            let tint = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
            let unlit = cmd.get("unlit").and_then(N::as_bool).unwrap_or(false);
            let id = self.textures.mesh("billboard")?;
            let (pos, size) = self.board_in_group(pos, [w, h]);
            let billboard = Some(Billboard { pos, size, pivot, lock_y });
            let (linear, repeat, uv_offset) = (t.linear, t.repeat, t.uv_offset);
            let model = crate::mesh::IDENTITY;
            let blend = self.blend3(cmd)?;
            let fog = self.fog3(cmd)?;
            let (shader, shader_problem) = self.shader3(cmd);
            self.scene3d().0.draws.push(Draw3d { mesh: id, model, tint, unlit, texture, linear, uv_rect, repeat, uv_offset, billboard, batch: 0, blend, ribbon: None, shader, each: None, range: None, cull: Cull::None, fog, solid: false, lod: None });
            return shader_problem.and(t.problem.map_or(Ok(()), Err));
        }
        Ok(())
    }

    /// A `mesh` command's draws of mesh `name`: all of it, or one band of
    /// its `lod` list (`first`: the command's own mesh, which alone takes
    /// `id` and `attach`).
    fn mesh_band<'v, N: Node<'v>>(&mut self, cmd: N, name: &str, lod: Option<Lod>, first: bool) -> Result<(), String> {
        use crate::mesh;
        let model = mesh::model_matrix(cmd)?;
        let model = self.xf3.map_or(model, |g| mesh::mul(&g, &model));
        let tint = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
        let unlit = cmd.get("unlit").and_then(N::as_bool).unwrap_or(false);
        let base = self.textures.mesh(&self.sc(name))?;
        let mut id = base;
        let looping = mesh_looping(cmd)?;
        let layers = cmd.get("anim").map(|a| anim_layers(cmd, a)).transpose()?;
        let morph_named = mesh_morph(cmd)?;
        let morph: Vec<(&str, f32)> = morph_named.iter().map(|(k, w)| (k.as_ref(), *w)).collect();
        let mut pose = mesh_pose(cmd)?;
        // Another file's clips: they pose this mesh's nodes, and it
        // plays no clips of its own.
        // A `lod` band's mesh with no clips or nodes (a far card) draws
        // still: the command's anim, morph, pose and retarget are for the
        // meshes that have them.
        let still = !first && !self.textures.mesh_rigged(base);
        let layers = match mesh_retarget(cmd)? {
            _ if still => None,
            Some(how) => {
                let how = RetargetAsk { mesh: self.sc(&how.mesh), ..how };
                let mut set = self.textures.retarget_pose(base, &how, layers.as_deref().unwrap_or(&[]), looping)?;
                set.extend(pose.into_iter().map(|p| BonePose { node: p.node.to_string().into(), ..p }));
                pose = set;
                None
            }
            None => layers,
        };
        if !still && (layers.is_some() || !morph.is_empty() || !pose.is_empty()) {
            let smooth = self.reads_smooth(cmd);
            id = self.textures.posed_mesh(id, layers.as_deref().unwrap_or(&[]), looping, &morph, &pose, smooth)?;
        }
        let t = self.mesh_texture3d(cmd, "mesh", base)?;
        let blend = self.blend3(cmd)?;
        let cull = Cull::of(cmd)?;
        let fog = self.fog3(cmd)?;
        let (shader, shader_problem) = self.shader3(cmd);
        let draw = Draw3d {
            mesh: id,
            model,
            tint,
            unlit,
            texture: t.texture,
            linear: t.linear,
            uv_rect: t.uv_rect,
            repeat: t.repeat,
            uv_offset: t.uv_offset,
            billboard: None,
            batch: 0,
            blend,
            ribbon: None,
            each: None,
            shader: shader.clone(),
            range: None,
            cull,
            fog,
            solid: false,
            lod: None,
        };
        let (draws, parts_problem) = match cmd.get("parts") {
            Some(parts) => self.mesh_parts(cmd, parts, draw),
            None => (vec![draw], Ok(())),
        };
        let draws = match cmd.get("texture").is_some_and(|v| !v.is_null()) {
            true => draws,
            false => self.solid_parts(base, draws),
        };
        let (scene, pass) = self.scene3d();
        let before = scene.draws.len();
        scene.draws.extend(draws);
        let layer = scene.order;
        if let (true, Some(ids), Some(name), false) = (first, &mut self.ids, cmd.get("id").and_then(N::as_str), self.no_ids) {
            self.id_meshes.push((ids.len(), id, model, pass));
            let shape = IdShape { id: name.to_string(), hull: Vec::new(), tris: Vec::new() };
            ids.push(IdRecord { shape, layer, depth: 0.0 });
        }
        let attached = match cmd.get("attach") {
            Some(attach) if first => self.attach(attach, base, layers.as_deref(), looping, &pose, model),
            _ => Ok(()),
        };
        // The band's draws, and what is attached to it, show in its band.
        if let Some(l) = lod {
            for d in &mut self.scene3d().0.draws[before..] {
                d.lod.get_or_insert(l);
            }
        }
        attached?;
        shader_problem.and(parts_problem).and(t.problem.map_or(Ok(()), Err))
    }

    /// Does the shader of a `mesh` command, or of one of its `parts`, read
    /// `smooth-normal`? A posed mesh needs its outline normals only then.
    fn reads_smooth<'v, N: Node<'v>>(&mut self, cmd: N) -> bool {
        let mut names: Vec<&str> = cmd.get("shader").and_then(N::as_str).into_iter().collect();
        if let Some(parts) = cmd.get("parts").and_then(N::entries) {
            names.extend(parts.into_iter().filter_map(|(_, p)| p.get("shader").and_then(N::as_str)));
        }
        names.into_iter().any(|n| {
            let name = self.sc(n);
            self.textures.shader(&name).is_some_and(|(id, _)| self.textures.shader_reads_smooth(id))
        })
    }

    /// A 3D draw's `shader:` with its `params:` (None: the built-in), and
    /// what was wrong with them (drawn with the built-in shader then).
    pub(super) fn shader3<'v, N: Node<'v>>(&mut self, cmd: N) -> (Option<Box<Post>>, Result<(), String>) {
        let Some(name) = cmd.get("shader").filter(|v| !v.is_null()) else { return (None, Ok(())) };
        let Some(name) = name.as_str() else { return (None, Err(format!("shader needs a name, not {}", name.to_json()))) };
        let saved = (self.shader, self.params);
        (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
        let r = self.use_shader(name, cmd, true);
        let out = (self.shader != 0).then(|| Box::new((self.shader, self.params, self.shader_images())));
        (self.shader, self.params) = saved;
        (out, r)
    }

    /// Each of a batch's `n` items' own values of its shader's `each`
    /// params, when `params:` lists any (None: all shared), and what was
    /// wrong with them (0 then). Call after `shader3`.
    pub(super) fn each3<'v, N: Node<'v>>(&mut self, cmd: N, n: usize, what: &str, shaded: bool) -> (Option<Vec<[f32; MAX_EACH]>>, Result<(), String>) {
        let none = (None, Ok(()));
        let (Some(name), Some(given), true) = (cmd.get("shader").and_then(N::as_str), cmd.get("params"), shaded) else { return none };
        let Some((_, params)) = self.textures.shader(&self.sc(name)) else { return none };
        let lists: Vec<_> = params.iter().filter_map(|p| given.get(&p.name).filter(|v| p.per_item(*v)).map(|v| (p, v))).collect();
        if lists.is_empty() {
            return none;
        }
        // What is not listed is the same for every item.
        let mut shared = [0.0; MAX_PARAMS];
        for p in params.iter().filter(|p| p.each.is_some() && !lists.iter().any(|(q, _)| q.name == p.name)) {
            if let Some(v) = given.get(&p.name) {
                // A bad value is `use_shader`'s to report.
                let _ = p.fill(v, &mut shared);
            }
        }
        let mut out = vec![ShaderParam::shared_each(&params, &shared); n];
        let mut problem = Ok(());
        for (p, v) in lists {
            problem = problem.and(p.fill_each(v, &mut out, what));
        }
        (Some(out), problem)
    }

    /// A mesh's `parts: {material: {shader params color unlit hide}}`: `draw`
    /// split into one draw per run of the mesh's indices by material
    /// (`MeshData::parts`), each named part drawn its own way and the rest
    /// as the command says. `shader: null` draws a part with the built-in
    /// shader; `params` alone keeps the command's shader with new params.
    /// Problems (a name the mesh has no material for, a bad shader) are
    /// reported and the rest still drawn.
    fn mesh_parts<'v, N: Node<'v>>(&mut self, cmd: N, parts: N, draw: Draw3d) -> (Vec<Draw3d>, Result<(), String>) {
        let Some(entries) = parts.entries() else {
            return (vec![draw], Err(format!("mesh parts is a map of material name to {{shader params color unlit hide}}, not {}", parts.to_json())));
        };
        // Without a GPU there are no meshes to split: drawn whole.
        let Some(runs) = self.textures.mesh_parts(draw.mesh) else { return (vec![draw], Ok(())) };
        if runs.is_empty() {
            return (vec![draw], Err("mesh parts: the mesh has no materials to name (parts come from a glTF file's materials)".to_string()));
        }
        let mut problems = Vec::new();
        let mut looks: Vec<(String, Option<Draw3d>)> = Vec::new();
        for (name, part) in entries {
            if !runs.iter().any(|r| r.name == name) {
                let mut names: Vec<&str> = runs.iter().map(|r| r.name.as_str()).filter(|n| !n.is_empty()).collect();
                names.sort_unstable();
                names.dedup();
                problems.push(match names.is_empty() {
                    true => format!("mesh parts: the mesh has no named materials, so no part {name:?}"),
                    false => format!("mesh parts: no material {name:?} (it has {})", names.join(", ")),
                });
                continue;
            }
            if !part.is_map() {
                problems.push(format!("mesh parts {name}: give {{shader params color unlit hide}}, not {}", part.to_json()));
                continue;
            }
            if part.get("hide").and_then(N::as_bool) == Some(true) {
                looks.push((name.to_string(), None));
                continue;
            }
            let mut d = draw.clone();
            if let Some(c) = part.get("color") {
                match parse_color(c) {
                    Some(c) => d.tint = c,
                    None => problems.push(format!("mesh parts {name}: color needs a colour, not {}", c.to_json())),
                }
            }
            if let Some(u) = part.get("unlit").and_then(N::as_bool) {
                d.unlit = u;
            }
            match part.get("shader") {
                Some(s) if s.is_null() => d.shader = None,
                Some(_) => {
                    let (sh, r) = self.shader3(part);
                    d.shader = sh;
                    if let Err(e) = r {
                        problems.push(format!("mesh parts {name}: {e}"));
                    }
                }
                None if part.get("params").is_some() => match cmd.get("shader").and_then(N::as_str) {
                    Some(s) => {
                        let saved = (self.shader, self.params);
                        (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
                        let r = self.use_shader(s, part, true);
                        d.shader = (self.shader != 0).then(|| Box::new((self.shader, self.params, self.shader_images())));
                        (self.shader, self.params) = saved;
                        if let Err(e) = r {
                            problems.push(format!("mesh parts {name}: {e}"));
                        }
                    }
                    None => problems.push(format!("mesh parts {name}: params without a shader (give the part or the mesh one)")),
                },
                None => {}
            }
            looks.push((name.to_string(), Some(d)));
        }
        let mut out = Vec::new();
        for r in runs.iter() {
            let range = Some([r.first, r.count]);
            match looks.iter().find(|(n, _)| *n == r.name) {
                Some((_, None)) => {}
                Some((_, Some(d))) => out.push(Draw3d { range, ..d.clone() }),
                None => out.push(Draw3d { range, ..draw.clone() }),
            }
        }
        (out, if problems.is_empty() { Ok(()) } else { Err(problems.join("\n")) })
    }

    /// `draws` of mesh `mesh` in its own image, marked `solid` where their
    /// materials don't blend (glTF `alphaMode` `OPAQUE` or `MASK`). A whole
    /// mesh with both kinds is split in two runs or more, so the opaque
    /// materials draw (and cast shadows) with the opaque meshes and only
    /// the blending ones are sorted with the see-through draws.
    fn solid_parts(&mut self, mesh: u32, draws: Vec<Draw3d>) -> Vec<Draw3d> {
        let Some(runs) = self.textures.mesh_parts(mesh).filter(|r| !r.is_empty()) else { return draws };
        let mut out = Vec::with_capacity(draws.len());
        for d in draws {
            match d.range {
                Some([first, _]) => {
                    let blend = runs.iter().find(|r| r.first == first).is_some_and(|r| r.blend);
                    out.push(Draw3d { solid: !blend, ..d });
                }
                None if runs.iter().all(|r| !r.blend) => out.push(Draw3d { solid: true, ..d }),
                None if runs.iter().all(|r| r.blend) => out.push(d),
                None => {
                    // Runs next to each other that blend alike are one draw.
                    let mut spans: Vec<(u32, u32, bool)> = Vec::new();
                    for r in runs.iter() {
                        match spans.last_mut() {
                            Some(s) if s.2 == r.blend && s.0 + s.1 == r.first => s.1 += r.count,
                            _ => spans.push((r.first, r.count, r.blend)),
                        }
                    }
                    out.extend(spans.into_iter().map(|(first, count, blend)| Draw3d { range: Some([first, count]), solid: !blend, ..d.clone() }));
                }
            }
        }
        out
    }

    /// Whether a 3D draw is fogged: its own `fog: false` or `fog: true`,
    /// else its group's.
    pub(super) fn fog3<'v, N: Node<'v>>(&self, cmd: N) -> Result<bool, String> {
        match cmd.get("fog") {
            None => Ok(self.fog),
            Some(v) if v.is_null() => Ok(self.fog),
            Some(v) => v.as_bool().ok_or(format!("fog on a mesh or group is true or false, not {}", v.to_json())),
        }
    }

    /// A 3D draw's blend: its own `blend:`, else its group's.
    pub(super) fn blend3<'v, N: Node<'v>>(&self, cmd: N) -> Result<Blend, String> {
        Ok(Blend::of(cmd)?.unwrap_or(self.blend))
    }

    /// A mesh's `attach` {node [commands]}: each node's commands drawn as
    /// in a 3D group whose matrix is where that node of the posed mesh is
    /// (`model` times the node's matrix), so a sword follows a hand.
    pub(super) fn attach<'v, N: Node<'v>>(&mut self, attach: N, mesh: u32, layers: Option<&[AnimLayer]>, looping: bool, pose: &[BonePose], model: crate::mesh::Mat4) -> Result<(), String> {
        let shape = "mesh attach wants a map of node name to a list of commands";
        let entries: Vec<(std::borrow::Cow<'v, str>, N)> = attach.entries().ok_or(shape)?.collect();
        let names: Vec<&str> = entries.iter().map(|(k, _)| k.as_ref()).collect();
        let at = self.textures.mesh_nodes(mesh, layers, looping, pose, &names)?;
        let outer = self.xf3;
        let mut problem = Ok(());
        for ((_, cmds), m) in entries.iter().zip(at) {
            let Some(cmds) = cmds.items() else {
                problem = problem.and(Err(shape.to_string()));
                continue;
            };
            self.xf3 = Some(crate::mesh::mul(&model, &m));
            for c in cmds {
                if let Err(e) = self.command(c)
                    && problem.is_ok() {
                    problem = Err(e);
                }
            }
        }
        self.xf3 = outer;
        problem
    }

    /// A billboard at `pos`, `size` big, inside the enclosing 3D groups: its
    /// position moves with them, and its width and height scale by their x
    /// and y scale (the lengths of the first two columns); it still faces the
    /// camera, so their rotation doesn't turn it.
    pub(super) fn board_in_group(&self, pos: [f32; 3], [w, h]: [f32; 2]) -> ([f32; 3], [f32; 2]) {
        let Some(g) = self.xf3 else { return (pos, [w, h]) };
        let sx = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
        let sy = (g[4] * g[4] + g[5] * g[5] + g[6] * g[6]).sqrt();
        (crate::mesh::transform_point(&g, pos), [w * sx, h * sy])
    }

    /// `{meshes: [x y z ...], mesh: name}`: many copies of one mesh in one
    /// command, each at its own position, with its own `rots` (a yaw,
    /// `[x y z]` or `[x y z w]` each), `scales` (a number or `[x y z]` each)
    /// and `colors` when given, else the command's `rot`, `scale` and `color`.
    /// `texture`, `region`, `filter`, `repeat`, `offset`, `unlit` and `id`
    /// are shared. The renderer draws the batch as one instanced call.
    pub(super) fn meshes<'v, N: Node<'v>>(&mut self, cmd: N, list: N) -> Result<(), String> {
        use crate::mesh;
        let a = batch_nums(list, 3, "meshes")?;
        let n = a.len() / 3;
        let Some(name) = cmd.get("mesh").and_then(N::as_str) else { return Err("meshes needs mesh: name".into()) };
        for k in ["pos", "matrix"] {
            if cmd.get(k).is_some_and(|v| !v.is_null()) {
                return Err(format!("meshes: no {k}; the list holds the positions, and a 3D group moves the whole batch"));
            }
        }
        let rot = match cmd.get("rot").filter(|v| !v.is_null()) {
            None => mesh::IDENTITY,
            Some(r) => mesh::parse_rot(r, "meshes")?,
        };
        let scale = match cmd.get("scale").filter(|v| !v.is_null()) {
            None => [1.0; 3],
            Some(v) => mesh::parse_scale(v, "meshes")?,
        };
        let rots = batch_spread(cmd, "rots", n, &[1, 3, 4], "meshes")?.map(|(r, per)| {
            r.chunks_exact(per)
                .map(|q| match *q {
                    [y] => mesh::euler_matrix([0.0, y, 0.0]),
                    [x, y, z] => mesh::euler_matrix([x, y, z]),
                    _ => mesh::quat_matrix([q[0], q[1], q[2], q[3]]),
                })
                .collect::<Vec<_>>()
        });
        let scales = batch_spread(cmd, "scales", n, &[1, 3], "meshes")?;
        let colors = batch_colors(cmd, "meshes")?;
        let tint = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
        let unlit = unlit(cmd);
        let blend = self.blend3(cmd)?;
        let fog = self.fog3(cmd)?;
        let cull = Cull::of(cmd)?;
        let (shader, shader_problem) = self.shader3(cmd);
        let (each, each_problem) = self.each3(cmd, n, "meshes", shader.is_some());
        let xf3 = self.xf3;
        let models: Vec<mesh::Mat4> = a
            .chunks_exact(3)
            .enumerate()
            .map(|(i, p)| {
                let s = match &scales {
                    None => scale,
                    Some((v, 1)) => [v[i]; 3],
                    Some((v, _)) => [v[3 * i], v[3 * i + 1], v[3 * i + 2]],
                };
                let model = mesh::compose([p[0], p[1], p[2]], rots.as_ref().map_or(&rot, |r| &r[i]), s);
                xf3.map_or(model, |g| mesh::mul(&g, &model))
            })
            .collect();
        let bands = lod_bands(cmd, name, "meshes")?.unwrap_or_else(|| vec![(0.0, f32::INFINITY, Some(name.to_string()))]);
        let lod = bands.len() > 1;
        let mut problem = shader_problem.and(each_problem);
        for (k, (near, far, band)) in bands.into_iter().enumerate() {
            let Some(band) = band else { continue };
            let id = self.textures.mesh(&self.sc(&band))?;
            let t = self.mesh_texture3d(cmd, "meshes", id)?;
            // Each band is a batch of its own: one instanced call per mesh.
            self.batch3d += 1;
            let batch = self.batch3d;
            let pick = cmd.get("id").and_then(N::as_str).filter(|_| k == 0 && self.ids.is_some() && !self.no_ids).map(str::to_string);
            let (scene, pass) = self.scene3d();
            let layer = scene.order;
            scene.draws.reserve(n);
            for (i, model) in models.iter().enumerate() {
                scene.draws.push(Draw3d {
                    mesh: id,
                    model: *model,
                    tint: colors.as_ref().map_or(tint, |c| c[i]),
                    unlit,
                    texture: t.texture,
                    linear: t.linear,
                    uv_rect: t.uv_rect,
                    repeat: t.repeat,
                    uv_offset: t.uv_offset,
                    billboard: None,
                    batch,
                    blend,
                    ribbon: None,
                    shader: shader.clone(),
                    each: each.as_ref().map(|e| e[i]),
                    range: None,
                    cull,
                    fog,
                    solid: false,
                    lod: lod.then(|| Lod { at: [model[12], model[13], model[14]], near, far }),
                });
            }
            if let (Some(name), Some(ids)) = (pick, &mut self.ids) {
                // Every item is picked as the batch's id, where it is drawn.
                for model in &models {
                    self.id_meshes.push((ids.len(), id, *model, pass));
                    ids.push(IdRecord { shape: IdShape { id: name.clone(), hull: Vec::new(), tris: Vec::new() }, layer, depth: 0.0 });
                }
            }
            problem = problem.and(t.problem.map_or(Ok(()), Err));
        }
        problem
    }

    /// `{billboards: [x y z ...], billboard: image}`: many billboards of one
    /// image in one command, each at its own position, with its own `ws`,
    /// `hs`, `colors` and `regions` when given, else the command's `w`, `h`,
    /// `color` and `region`. `pivot`, `lock`, `flip-x`, `filter`, `repeat`,
    /// `offset` and `unlit` are shared. Each still sorts far to near with
    /// the other billboards; the renderer draws runs of them as one call.
    pub(super) fn billboards<'v, N: Node<'v>>(&mut self, cmd: N, list: N) -> Result<(), String> {
        let a = batch_nums(list, 3, "billboards")?;
        let n = a.len() / 3;
        let Some(name) = cmd.get("billboard").and_then(N::as_str) else { return Err("billboards needs billboard: image".into()) };
        let mut t = self.texture3d(cmd, "billboards", "billboard")?;
        let colors = batch_colors(cmd, "billboards")?;
        let ws = batch_each(cmd, "ws", n, "billboards")?;
        let hs = batch_each(cmd, "hs", n, "billboards")?;
        let (pivot, lock_y, flip) = billboard_keys(cmd, "billboards")?;
        // Per-item regions: (uv rect, uv offset, size in pixels) each.
        type Part = ([f32; 4], [f32; 2], [f32; 2]);
        let regions: Option<Vec<Part>> = match cmd.get("regions").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => {
                let (Some(len), Some(items)) = (v.len(), v.items()) else { return Err("billboards: regions needs a list".into()) };
                if len != n {
                    return Err(format!("billboards: {n} items but {len} regions"));
                }
                if t.repeat != [false, false] {
                    t.problem = Some(format!("billboards {name}: an atlas region can't repeat (repeat ignored); give the image a file of its own"));
                    t.repeat = [false, false];
                }
                let sheet = self.sc(name).into_owned();
                let mut seen: HashMap<String, Part> = HashMap::new();
                let mut out = Vec::with_capacity(n);
                for r in items {
                    let Some(r) = r.as_str() else { return Err(format!("billboards {name}: region {} is not a name", r.to_json())) };
                    if let Some(&u) = seen.get(r) {
                        out.push(u);
                        continue;
                    }
                    let rect = self.textures.region(&sheet, r).map_err(|e| format!("billboards {name}: {e}"))?.rect;
                    let (uv, off) = region_uv(t.sheet, rect, t.offset);
                    seen.insert(r.to_string(), (uv, off, [rect[2], rect[3]]));
                    out.push((uv, off, [rect[2], rect[3]]));
                }
                Some(out)
            }
        };
        let tint = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
        let unlit = unlit(cmd);
        let id = self.textures.mesh("billboard")?;
        let blend = self.blend3(cmd)?;
        let fog = self.fog3(cmd)?;
        let (shader, shader_problem) = self.shader3(cmd);
        let (each, each_problem) = self.each3(cmd, n, "billboards", shader.is_some());
        self.batch3d += 1;
        let batch = self.batch3d;
        let (w0, h0) = (cmd.get("w").and_then(N::as_f64).map(|x| x as f32), cmd.get("h").and_then(N::as_f64).map(|x| x as f32));
        let mut items = Vec::with_capacity(n);
        for (i, p) in a.chunks_exact(3).enumerate() {
            let (mut uv_rect, uv_offset, [rw, rh]) = regions.as_ref().map_or((t.uv_rect, t.uv_offset, t.size), |r| r[i]);
            if flip {
                uv_rect[0] += uv_rect[2];
                uv_rect[2] = -uv_rect[2];
            }
            let w = ws.as_ref().map_or(w0.unwrap_or(1.0), |v| v[i]);
            let h = match (&hs, h0) {
                (Some(v), _) => v[i],
                (None, Some(h)) => h,
                (None, None) if rw > 0.0 => w * rh / rw,
                _ => w,
            };
            let (pos, size) = self.board_in_group([p[0], p[1], p[2]], [w, h]);
            items.push(Draw3d {
                mesh: id,
                model: crate::mesh::IDENTITY,
                tint: colors.as_ref().map_or(tint, |c| c[i]),
                unlit,
                texture: t.texture,
                linear: t.linear,
                uv_rect,
                repeat: t.repeat,
                uv_offset,
                billboard: Some(Billboard { pos, size, pivot, lock_y }),
                batch,
                blend,
                ribbon: None,
                shader: shader.clone(),
                each: each.as_ref().map(|e| e[i]),
                range: None,
                cull: Cull::None,
                fog,
                solid: false,
                lod: None,
            });
        }
        self.scene3d().0.draws.extend(items);
        shader_problem.and(each_problem).and(t.problem.map_or(Ok(()), Err))
    }

    /// `{ribbon: [x y z ...]}`: a strip through two or more points, turned
    /// to the camera as it bends (or lying across `facing: [x y z]`):
    /// `width` (default 0.2) or `widths` (one per point), `color` or
    /// `colors` (one per point, multiplied by `color`), `texture` (u along
    /// the strip, 0..1 or one image every `uv-length` units; v across) with
    /// `region`, `filter`, `repeat` and `offset`, and `blend`. Not lit; fog
    /// applies. 3D groups move its points and scale its width.
    pub(super) fn ribbon<'v, N: Node<'v>>(&mut self, cmd: N, list: N) -> Result<(), String> {
        use crate::mesh;
        let a = batch_nums(list, 3, "ribbon")?;
        let n = a.len() / 3;
        if n < 2 {
            return Err(format!("ribbon needs two or more points [x y z ...], got {n}"));
        }
        let width = match cmd.get("width").filter(|v| !v.is_null()) {
            None => 0.2,
            Some(v) => v.as_f64().filter(|w| w.is_finite()).ok_or(format!("ribbon width needs a number, not {}", v.to_json()))? as f32,
        };
        let mut widths = batch_each(cmd, "widths", n, "ribbon")?.unwrap_or_else(|| vec![width; n]);
        let colors = match cmd.get("colors").filter(|c| !c.is_null()) {
            None => vec![[1.0; 4]; n],
            Some(cs) => {
                let (Some(len), Some(items)) = (cs.len(), cs.items()) else { return Err("ribbon: colors needs a list".into()) };
                if len != n {
                    return Err(format!("ribbon: {n} points but {len} colors"));
                }
                items.map(|c| parse_color(c).ok_or_else(|| format!("ribbon: bad color {}", c.to_json()))).collect::<Result<_, _>>()?
            }
        };
        let facing = match cmd.get("facing").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => match fixed::<N, 3>(Some(v)) {
                Some(f) if f != [0.0; 3] => Some(f),
                _ => return Err(format!("ribbon facing needs [x y z], not {}", v.to_json())),
            },
        };
        let uv_length = match cmd.get("uv-length").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(v.as_f64().filter(|l| *l > 0.0 && l.is_finite()).ok_or(format!("ribbon uv-length needs a number over 0, not {}", v.to_json()))? as f32),
        };
        let mut points: Vec<[f32; 3]> = a.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
        let mut facing = facing;
        if let Some(g) = self.xf3 {
            points = points.into_iter().map(|p| mesh::transform_point(&g, p)).collect();
            let sx = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
            widths.iter_mut().for_each(|w| *w *= sx);
            // A direction: the matrix's turn only (no translation).
            facing = facing.map(|f| mesh::normalize([0, 1, 2].map(|r| g[r] * f[0] + g[4 + r] * f[1] + g[8 + r] * f[2])));
        }
        let t = self.texture3d(cmd, "ribbon", "texture")?;
        let tint = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
        let blend = self.blend3(cmd)?;
        let fog = self.fog3(cmd)?;
        let (shader, shader_problem) = self.shader3(cmd);
        let ribbon = Some(Box::new(mesh::Ribbon { points, widths, colors, facing, uv_length }));
        self.scene3d().0.draws.push(Draw3d {
            mesh: RIBBON_MESH,
            model: mesh::IDENTITY,
            tint,
            unlit: true,
            texture: t.texture,
            linear: t.linear,
            uv_rect: t.uv_rect,
            repeat: t.repeat,
            uv_offset: t.uv_offset,
            billboard: None,
            batch: 0,
            blend,
            ribbon,
            shader,
            each: None,
            range: None,
            cull: Cull::None,
            fog,
            solid: false,
            lod: None,
        });
        shader_problem.and(t.problem.map_or(Ok(()), Err))
    }

    /// A `camera3d` command's `sky`: `{top horizon bottom}` colours (a
    /// gradient), `{image turn}` (an equirectangular image, `turn` degrees
    /// around the y axis) or an image's name. Absent, nil or false: none.
    pub(super) fn sky<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<Option<crate::mesh::Sky>, String> {
        let Some(v) = cmd.get("sky").filter(|v| !v.is_null() && v.as_bool() != Some(false)) else { return Ok(None) };
        // A colour key, else its default (sRGB 0-255).
        let color = |k: &str, d: [u8; 3]| -> Result<[f32; 3], String> {
            let lin = |c: u8| {
                let c = c as f32 / 255.0;
                if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
            };
            match v.get(k).filter(|_| v.is_map()) {
                Some(c) => parse_color(c).map(|c| [c[0], c[1], c[2]]).ok_or(format!("camera3d sky {k}: bad color {}", c.to_json())),
                None => Ok(d.map(lin)),
            }
        };
        let name = match v.as_str() {
            Some(n) => Some(n),
            None if v.is_map() => match v.get("image") {
                None => None,
                Some(n) => Some(n.as_str().ok_or(format!("camera3d sky image needs an image name, not {}", n.to_json()))?),
            },
            None => return Err(format!("camera3d sky is {{top horizon bottom}}, {{image turn}} or an image name, not {}", v.to_json())),
        };
        let image = match name {
            None => None,
            Some(n) => match self.image(&self.sc(n)) {
                Some((id, _, _)) => Some(id),
                None => return Err(format!("no sprite {}", asset_file(n, "png"))),
            },
        };
        let turn = match v.get("turn").filter(|_| v.is_map()) {
            None => 0.0,
            Some(t) => t.as_f64().filter(|x| x.is_finite()).ok_or(format!("camera3d sky turn needs degrees, not {}", t.to_json()))? as f32,
        };
        Ok(Some(crate::mesh::Sky {
            top: color("top", [0x3d, 0x6f, 0xbf])?,
            horizon: color("horizon", [0xbc, 0xd3, 0xe8])?,
            bottom: color("bottom", [0x4d, 0x4f, 0x55])?,
            image,
            turn: turn.to_radians(),
        }))
    }

    /// The image a 3D draw names under `key` (with the command's `region` and
    /// `filter`, `repeat` and `offset`). No image is the white texture, so a
    /// mesh keeps its own colours.
    pub(super) fn texture3d<'v, N: Node<'v>>(&mut self, cmd: N, what: &str, key: &str) -> Result<Tex3d, String> {
        let Some(name) = cmd.get(key).filter(|v| !v.is_null() && v.as_bool() != Some(false)) else {
            return Ok(Tex3d {
                texture: 1,
                linear: false,
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                size: [1.0, 1.0],
                repeat: [false; 2],
                uv_offset: [0.0; 2],
                sheet: [1.0, 1.0],
                offset: [0.0; 2],
                problem: None,
            });
        };
        let Some(name) = name.as_str() else { return Err(format!("{what} {key} needs an image name")) };
        let linear = self.filter(cmd, what)?;
        let sheet = self.sc(name);
        let Some((tex, tw, th)) = self.image(&sheet) else {
            return Err(format!("no sprite {}", asset_file(name, "png")));
        };
        let region = match cmd.get("region").and_then(N::as_str) {
            Some(r) => Some(self.textures.region(&sheet, r).map_err(|e| format!("{what} {name}: {e}"))?),
            None => None,
        };
        let [rx, ry, rw, rh] = region.map_or([0.0, 0.0, tw, th], |r| r.rect);
        let mut repeat = parse_repeat(cmd, what)?;
        let mut problem = None;
        if repeat != [false, false] && region.is_some() {
            // Wrapping happens on the whole sheet, so a region would repeat
            // its neighbours: drawn without repeat, and said.
            problem = Some(format!("{what} {name}: an atlas region can't repeat (repeat ignored); give the image a file of its own"));
            repeat = [false, false];
        }
        let [ox, oy] = parse_offset(cmd, what)?;
        if !(ox.is_finite() && oy.is_finite()) {
            return Err(format!("{what} offset needs [u v]"));
        }
        let (uv_rect, uv_offset) = region_uv([tw, th], [rx, ry, rw, rh], [ox, oy]);
        Ok(Tex3d { texture: tex, linear, uv_rect, size: [rw, rh], repeat, uv_offset, sheet: [tw, th], offset: [ox, oy], problem })
    }

    /// A mesh draw's image: the `texture` it names, else the image its file
    /// brings (a glTF file's base colour textures), else none (`texture:
    /// false` too). A file's image is drawn smooth unless `filter` says
    /// otherwise, and repeats only when it is the file's one image.
    pub(super) fn mesh_texture3d<'v, N: Node<'v>>(&mut self, cmd: N, what: &str, mesh: u32) -> Result<Tex3d, String> {
        if cmd.get("texture").is_some_and(|v| !v.is_null()) {
            return self.texture3d(cmd, what, "texture");
        }
        let Some((name, repeat)) = self.textures.mesh_texture(mesh) else {
            return self.texture3d(cmd, what, "texture");
        };
        let Some((texture, tw, th)) = self.textures.sprite(&name) else {
            return self.texture3d(cmd, what, "texture");
        };
        let linear = match cmd.get("filter").filter(|f| !f.is_null()) {
            Some(_) => self.filter(cmd, what)?,
            None => true,
        };
        let (uv_rect, uv_offset) = region_uv([tw, th], [0.0, 0.0, tw, th], [0.0, 0.0]);
        Ok(Tex3d {
            texture,
            linear,
            uv_rect,
            size: [tw, th],
            repeat: [repeat; 2],
            uv_offset,
            sheet: [tw, th],
            offset: [0.0; 2],
            problem: None,
        })
    }

    /// `{particles: name, t, seed, x, y, rot, scale, with, path}`: a
    /// particle system's live particles, worked out by the renderer
    /// (crates/gay-particles) and drawn as ordinary batches, one per output
    /// block. The command's `blend` is its outputs' unless they name one.
    pub(super) fn particles<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<(), String> {
        let mut v = cmd.to_json();
        let Some(name) = v.get("particles").and_then(Value::as_str) else { return Err("particles needs a system name".into()) };
        let scoped = self.sc(name).into_owned();
        // A hosted game's system drawn by its host ("id:name", host-asset):
        // its sprites are that game's assets too.
        let hosted_scope = match name.split_once(':') {
            Some((id, _)) if self.scope.is_empty() && self.hosted.contains_key(id) => Some(scope_prefix(id)),
            _ => None,
        };
        v["particles"] = Value::String(scoped);
        let (outer, outer_lit) = (self.blend, self.lit);
        self.blend = Blend::of(cmd)?.unwrap_or(outer);
        if unlit(cmd) {
            self.lit = None;
        }
        // Swapped only past the last early return, so it is always put back.
        let saved_scope = hosted_scope.map(|p| std::mem::replace(&mut self.scope, p));
        // Picking needs the particles' vertices: a command with an id is
        // worked out on the CPU.
        let picked = self.ids.is_some() && !self.no_ids && cmd.get("id").is_some();
        // The GPU particle shader has no lights: lit particles are worked
        // out on the CPU too.
        let lit = self.lit.is_some();
        let r = match self.textures.particle_plan(&v).filter(|_| !picked && !lit) {
            Some(Err(e)) => Err(e),
            Some(Ok(plan)) => match self.gpu_particles(&plan) {
                Some(r) => r,
                None => self.cpu_particles(&v),
            },
            None => self.cpu_particles(&v),
        };
        (self.blend, self.lit) = (outer, outer_lit);
        if let Some(sc) = saved_scope {
            self.scope = sc;
        }
        r
    }

    /// The particles of command `v`, worked out on the CPU and drawn as
    /// ordinary batches, one per output block.
    pub(super) fn cpu_particles(&mut self, v: &Value) -> Result<(), String> {
        let cmds = self.textures.particles(v)?;
        let mut problem = Ok(());
        for c in &cmds {
            if let Err(e) = self.draw_command(c)
                && problem.is_ok() {
                problem = Err(e);
            }
        }
        problem
    }

    /// One GPU batch per output block of a planned `{particles ...}`
    /// command, or None when it has to be drawn on the CPU after all (draw
    /// order would show, a sprite isn't loaded, or the pipeline isn't built).
    pub(super) fn gpu_particles(&mut self, plan: &ParticlePlan) -> Option<Result<(), String>> {
        use gay_particles::system::Look;
        let sys = &plan.sys;
        let mut draws = Vec::new();
        for (i, o) in sys.outputs.iter().enumerate() {
            let blend = match o.blend.as_deref() {
                Some("add") => Blend::Add,
                Some("alpha") => Blend::Alpha,
                _ => self.blend,
            };
            // Several spawn blocks interleave by spawn time on the CPU,
            // block by block on the GPU: only additive blending hides that.
            if blend == Blend::Alpha && gay_particles::gpu::order_differs(sys) {
                return None;
            }
            if !self.textures.particles_ready(blend) {
                return None;
            }
            let (texture, linear, uvs) = match &o.look {
                Look::Sprite { image, region, clip, .. } => {
                    let sheet = self.sc(image).into_owned();
                    let (tex, tw, th) = self.image(&sheet)?;
                    let uv = |b: &mut Self, r: Option<&str>| -> Option<[f32; 4]> {
                        let [x, y, w, h] = match r {
                            Some(r) => b.textures.region(&sheet, r).ok()?.rect,
                            None => [0.0, 0.0, tw, th],
                        };
                        Some([x / tw, y / th, (x + w) / tw, (y + h) / th])
                    };
                    let uvs: Option<Vec<[f32; 4]>> = match clip.as_ref().filter(|c| !c.frames.is_empty()) {
                        Some(c) => c.frames.iter().map(|f| uv(self, Some(f))).collect(),
                        None => uv(self, region.as_deref()).map(|u| vec![u]),
                    };
                    (tex, self.linear, uvs?)
                }
                _ => (WHITE_TEXTURE, false, Vec::new()),
            };
            let p = gay_particles::gpu::program(sys, &plan.runs, &plan.inst, plan.quality, self.xf, i, &uvs).ok()?;
            draws.push((texture, linear, blend, p));
        }
        for (texture, linear, blend, p) in draws {
            if p.count == 0 {
                continue;
            }
            self.cut = false;
            self.batches.push(Batch {
                texture,
                shader: 0,
                params: [0.0; MAX_PARAMS],
                verts: Vec::new(),
                clip: self.clip,
                linear,
                blend,
                particles: Some(Box::new(ParticleDraw { words: p.words, count: p.count })),
                lit: self.lit,
                normal: None,
                images: [0; IMAGE_SLOTS],
            });
        }
        Some(Ok(()))
    }

    /// An asset or shader name as the textures know it: inside a viewport,
    /// with the hosted game's prefix. Outside one, "id:name" names hosted
    /// game id's asset (the prelude's `host-asset`, for an editor's palette).
    pub(super) fn sc<'n>(&self, name: &'n str) -> std::borrow::Cow<'n, str> {
        if self.scope.is_empty() {
            match name.split_once(':') {
                Some((id, bare)) if self.hosted.contains_key(id) => {
                    std::borrow::Cow::Owned(format!("{}{bare}", scope_prefix(id)))
                }
                _ => std::borrow::Cow::Borrowed(name),
            }
        } else {
            std::borrow::Cow::Owned(format!("{}{name}", self.scope))
        }
    }
}

/// One band of a `lod` list: the squared distances it shows between (near
/// in, far out) and its mesh (None: nothing drawn).
type LodBand = (f32, f32, Option<String>);

/// Most bands a `lod` list may have.
const MAX_LOD_BANDS: usize = 8;

/// A `mesh` or `meshes` command's `lod`: `[[distance mesh] ...]`, nearest
/// first, each distance above 0 and the one before it, `mesh` a name or nil
/// (nothing drawn from there on). The bands, as (near, far) squared
/// distances and the mesh drawn there, start with the command's own `mesh`
/// from 0; None without `lod`.
pub(super) fn lod_bands<'v, N: Node<'v>>(cmd: N, name: &str, what: &str) -> Result<Option<Vec<LodBand>>, String> {
    let Some(list) = cmd.get("lod").filter(|v| !v.is_null()) else { return Ok(None) };
    let shape = || format!("{what} lod is a list of [distance mesh], nearest first (mesh nil: not drawn from there on), not {}", list.to_json());
    let items: Vec<N> = list.items().ok_or_else(shape)?.collect();
    if items.is_empty() || items.len() >= MAX_LOD_BANDS {
        return Err(format!("{what} lod needs 1 to {} bands, not {}", MAX_LOD_BANDS - 1, items.len()));
    }
    let mut bands = vec![(0.0, f32::INFINITY, Some(name.to_string()))];
    for item in items {
        let pair: Vec<N> = item.items().ok_or_else(shape)?.collect();
        let [d, m] = pair[..] else { return Err(shape()) };
        let Some(d) = d.as_f64().filter(|d| d.is_finite() && *d > 0.0).map(|d| d as f32) else { return Err(shape()) };
        let last = bands.last_mut().unwrap();
        if d * d <= last.0 {
            return Err(format!("{what} lod distances must grow: {d} after {}", last.0.sqrt()));
        }
        last.1 = d * d;
        let m = match (m.is_null(), m.as_str()) {
            (true, _) => None,
            (false, Some(m)) => Some(m.to_string()),
            (false, None) => return Err(shape()),
        };
        bands.push((d * d, f32::INFINITY, m));
    }
    Ok(Some(bands))
}
