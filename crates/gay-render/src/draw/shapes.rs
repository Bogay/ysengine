//! Viewports, 2D lights and occluders, normal maps, filters, shaders, sprites and shapes.

use super::*;

impl<'a> Builder<'a> {
    /// `{viewport: id, rect: [x y w h], camera: {x y zoom}, camera3d: {...}}`:
    /// the hosted game's last view, fitted into the rect (see
    /// `viewport_transform`). It is drawn as a `group` with `clip: rect`
    /// (its 3D projected into the fitted canvas, not the whole rect), the
    /// game's background behind it, its assets and shaders from its
    /// own folder, and its ids left out of the editor's picks. `between`, `hud`,
    /// `light3d` and `with` change what it shows (draw/shown.rs).
    pub(super) fn viewport<'v, N: Node<'v>>(&mut self, v: N, cmd: N) -> Result<(), String> {
        let Some(id) = v.as_str() else { return Err("viewport needs a game id".into()) };
        let Some([x, y, w, h]) = fixed(cmd.get("rect")) else { return Err("viewport needs rect: [x y w h]".into()) };
        if !self.scope.is_empty() {
            return Err("a hosted game can't draw a viewport".into());
        }
        // Not open yet (or closed): nothing to draw.
        let Some(game) = self.hosted.get(id).cloned() else { return Ok(()) };
        // Nor is one whose shaders are still being built.
        if !self.textures.hosted_ready(id, &game) {
            return Ok(());
        }
        let m = viewport_transform([x, y, w, h], game.size, &game.scale, cmd.get("camera"));
        let camera3d = viewport_camera3d(cmd)?;
        let view3d = View3d::of(cmd)?;
        let (shown, with) = shown::shown_view(&game, cmd, camera3d.as_ref())?;
        let mut children = Vec::with_capacity(shown.len() + 1);
        children.push(serde_json::json!({"rect": [0, 0, game.size.0, game.size.1], "color": game.background}));
        children.extend(shown);
        self.with = with;
        // Drawn like a `group` with `clip: rect`, except that its 3D projects
        // into the game's own (fitted) canvas, as in a window, and not over
        // the whole rect: the rect only cuts it.
        let clip_cmd = serde_json::json!({"group": [], "clip": [x, y, w, h]});
        let (_, clip) = self.group_clip(&clip_cmd)?.expect("a clip");
        // A view with posts or groups drawn into images gets a frame of its
        // own, laid over the fitted canvas (picking walks it in place).
        if self.logical.is_some() && self.ids.is_none() && game.view.iter().any(wants_frame) {
            let (k, r) = self.hosted_frame(&children, id, &game, &view3d);
            let (gw, gh) = (game.size.0.max(1) as f32, game.size.1.max(1) as f32);
            let at = compose(self.xf, m);
            let corner = |p: [f32; 2], uv: [f32; 2]| Vertex { pos: apply(at, p), uv, color: [1.0; 4] };
            let (a, b, c, d) = (corner([0.0, 0.0], [0.0, 0.0]), corner([gw, 0.0], [1.0, 0.0]), corner([gw, gh], [1.0, 1.0]), corner([0.0, gh], [0.0, 1.0]));
            self.cut = false;
            self.batches.push(Batch { texture: LAYER_TEXTURE + k, shader: 0, params: [0.0; MAX_PARAMS], verts: vec![a, b, c, a, c, d], clip: Some(clip), linear: true, blend: Blend::Over, particles: None, lit: None, normal: None, images: [0; IMAGE_SLOTS] });
            self.viewport_error(&game, [x, y, w]);
            return r;
        }
        let (outer, outer_clip, outer_rect, outer_pass) = (self.xf, self.clip, self.rect, self.pass);
        self.xf = compose(outer, m);
        let (gw, gh) = (game.size.0.max(1) as f32, game.size.1.max(1) as f32);
        let mut canvas = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for p in [[0.0, 0.0], [gw, 0.0], [gw, gh], [0.0, gh]].map(|p| apply(self.xf, p)) {
            canvas = [canvas[0].min(p[0]), canvas[1].min(p[1]), canvas[2].max(p[0]), canvas[3].max(p[1])];
        }
        (self.clip, self.rect, self.pass) = (Some(clip), Some(canvas), Some(None));
        let saved = (std::mem::replace(&mut self.scope, scope_prefix(id)), self.no_ids, self.linear, self.blend);
        (self.no_ids, self.linear, self.blend) = (true, game.linear, Blend::Alpha);
        // The host's lights don't reach into a hosted game's view.
        let saved_lit = (self.lit.take(), self.light_set.take());
        let mut r = Ok(());
        let (first_scene, first_set) = (self.clipped.len(), self.lights.len());
        for c in &children {
            if let Err(e) = self.command(c)
                && r.is_ok() {
                r = Err(e);
            }
        }
        // Its 3D went to scenes of its own (pass Some(None) above).
        if view3d != View3d::default() {
            for scene in &mut self.clipped[first_scene..] {
                view3d.apply(scene);
            }
            if view3d.full_bright {
                self.lights[first_set..].iter_mut().for_each(LightSet::full_bright);
            }
        }
        (self.scope, self.no_ids, self.linear, self.blend) = saved;
        (self.lit, self.light_set) = saved_lit;
        (self.xf, self.clip, self.rect, self.pass) = (outer, outer_clip, outer_rect, outer_pass);
        self.viewport_error(&game, [x, y, w]);
        r
    }

    /// Say that what this builder draws has a frame of its own (a canvas):
    /// a hosted game's posts and groups `into` images run in it.
    pub fn frame_of_its_own(&mut self) {
        self.own_frame = true;
    }

    /// The hosted game's error, on a red bar along the top of its viewport's rect.
    fn viewport_error(&mut self, game: &HostedView, [x, y, w]: [f32; 3]) {
        if let Some(e) = &game.error {
            let line = e.lines().next().unwrap_or("");
            let size = 1.0;
            let fit = ((w - 8.0) / (8.0 * size)).max(0.0) as usize;
            let shown: String = line.chars().take(fit).collect();
            self.solid_quad([[x, y], [x + w, y], [x + w, y + 14.0], [x, y + 14.0]], [0.6, 0.02, 0.02, 0.9]);
            self.text(&shown, x + 4.0, y + 3.0, size, [1.0; 4]);
        }
    }

    /// Hosted game `id`'s view (`children`: its background and commands)
    /// drawn by a builder of its own over the game's own canvas, with its
    /// posts and its groups `into` images: the `Layer`'s index in `layers`,
    /// and the first problem. Its images are named in the game's scope, so
    /// they never meet the hosting game's.
    fn hosted_frame(&mut self, children: &[Value], id: &str, game: &HostedView, view3d: &View3d) -> (u32, Result<(), String>) {
        let (layers, targets) = (std::mem::take(&mut self.layers), std::mem::take(&mut self.targets));
        let (scale, batch3d) = (self.scale, self.batch3d);
        let mut problem = Ok(());
        let mut b = Builder::new(&mut *self.textures);
        (b.scale, b.layers, b.targets, b.logical, b.batch3d) = (scale, layers, targets, Some(game.size), batch3d);
        (b.scope, b.no_ids, b.linear, b.own_frame) = (scope_prefix(id), true, game.linear, true);
        // For the host's own commands in it.
        (b.hosted, b.with) = (self.hosted.clone(), std::mem::take(&mut self.with));
        for c in children {
            if let Err(e) = b.command(c)
                && problem.is_ok() {
                problem = Err(e);
            }
        }
        let mut scenes3d = vec![b.scene];
        scenes3d.append(&mut b.clipped);
        let mut lights = b.lights;
        if *view3d != View3d::default() {
            scenes3d.iter_mut().for_each(|s| view3d.apply(s));
            if view3d.full_bright {
                lights.iter_mut().for_each(LightSet::full_bright);
            }
        }
        let layer = Layer { batches: b.batches, scenes3d, lights, posts: b.posts, size: 1.0, logical: Some(game.size), by_post: false };
        (self.layers, self.targets, self.batch3d) = (b.layers, b.targets, b.batch3d);
        let k = self.layers.len() as u32;
        self.layers.push(layer);
        (k, problem)
    }

    /// `occluder: true` on a command in a lit group: its outline, placed by
    /// the group transforms, blocks its group's lights (`LightSet::edges`).
    /// Polys, polylines and lines use their own points (a poly may be
    /// concave; an open polyline or line blocks from both sides), rects and
    /// circles their shapes, and sprites, tilemaps and anything else the
    /// boxes they drew: each quad of a `sprites` or `tilemap` its own box,
    /// with the edges two touching boxes share left out, so a wall of
    /// tiles is one outline.
    pub(super) fn occluder<'v, N: Node<'v>>(&mut self, cmd: N, mark: (usize, usize, usize), set: usize) -> Result<(), String> {
        let m = self.xf;
        let at = |ps: &[[f32; 2]]| ps.iter().map(|&p| apply(m, p)).collect::<Vec<_>>();
        let rot = num(cmd, "rot", 0.0);
        // The same polygon circle_shape draws, so the outline hugs the body.
        let k = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
        let ring = |[x, y, r]: [f32; 3]| {
            let n = ((r * k * 0.8) as usize).clamp(12, 64);
            (0..n).map(|i| {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                [x + r * a.cos(), y + r * a.sin()]
            }).collect::<Vec<_>>()
        };
        let mut edges = Vec::new();
        if let Some(r) = cmd.get("rect").filter(|r| r.is_list()) {
            if let Some(r) = fixed(Some(r)) {
                closed_edges(&at(&rotated(r, rot)), &mut edges);
            }
        } else if let Some(c) = cmd.get("circle").filter(|c| c.is_list()) {
            if let Some(c) = fixed(Some(c)) {
                closed_edges(&at(&ring(c)), &mut edges);
            }
        } else if let Some(r) = cmd.get("rects") {
            let a = batch_nums(r, 4, "rects")?;
            let rots = batch_rots(cmd, a.len() / 4, "rects")?;
            let mut boxes = Vec::new();
            for (i, q) in a.chunks_exact(4).enumerate() {
                closed_edges(&at(&rotated([q[0], q[1], q[2], q[3]], rots.as_ref().map_or(rot, |r| r[i]))), &mut boxes);
            }
            edges.extend(without_shared(boxes));
        } else if let Some(c) = cmd.get("circles") {
            for q in batch_nums(c, 3, "circles")?.chunks_exact(3) {
                closed_edges(&at(&ring([q[0], q[1], q[2]])), &mut edges);
            }
        } else if let Some(l) = cmd.get("line").filter(|l| l.is_list()) {
            if let Some([x1, y1, x2, y2]) = fixed(Some(l)) {
                open_edges(&at(&[[x1, y1], [x2, y2]]), &mut edges);
            }
        } else if let Some(p) = cmd.get("poly").filter(|p| p.is_list()) {
            closed_edges(&at(&poly_points(p)?), &mut edges);
        } else if let Some(p) = cmd.get("polyline") {
            let pts = at(&line_points(p, "polyline")?);
            if cmd.get("closed").and_then(N::as_bool).unwrap_or(false) {
                closed_edges(&pts, &mut edges);
            } else {
                open_edges(&pts, &mut edges);
            }
        } else if ["sprites", "riders", "tilemap"].iter().any(|k| cmd.get(k).is_some()) {
            // Every quad drawn (6 vertices each, already transformed).
            let mut boxes = Vec::new();
            for q in self.verts_since(mark).chunks_exact(6) {
                closed_edges(&convex_hull(q.to_vec()), &mut boxes);
            }
            edges.extend(without_shared(boxes));
        } else if cmd.get("group").is_some() {
            return Err("occluder: true works on shapes, sprites and tilemaps, not a group: put it on its children".into());
        } else {
            closed_edges(&convex_hull(self.verts_since(mark)), &mut edges);
        }
        let total: usize = self.lights.iter().map(|s| s.edges.len()).sum();
        let room = MAX_EDGES.saturating_sub(total);
        let over = edges.len() > room;
        edges.truncate(room);
        self.lights[set].edges.extend(edges);
        if over {
            return Err(format!("more than {MAX_EDGES} occluder edges in one frame: the rest cast no shadow"));
        }
        Ok(())
    }

    /// `{light2d: [x y], radius, color, energy, cone, rot, soft}`: a light
    /// for the lit group it is in, placed by the group transforms.
    pub(super) fn light2d<'v, N: Node<'v>>(&mut self, p: N, cmd: N) -> Result<(), String> {
        let Some([x, y]) = fixed(Some(p)) else { return Err("light2d needs [x y]".into()) };
        let Some(set) = self.light_set else {
            return Err("light2d outside a lit group does nothing: put it in a group with ambient".into());
        };
        let color = match cmd.get("color").filter(|c| !c.is_null()) {
            None => [1.0; 4],
            Some(c) => parse_color(c).ok_or_else(|| format!("light2d: bad color {}", c.to_json()))?,
        };
        let energy = num(cmd, "energy", 1.0).max(0.0);
        let radius = num(cmd, "radius", 100.0);
        if !(radius > 0.0) {
            return Err(format!("light2d radius must be above 0, not {radius}"));
        }
        let cone = num(cmd, "cone", 0.0);
        let soft = num(cmd, "soft", 0.2).clamp(0.0, 1.0);
        let rot = num(cmd, "rot", 0.0);
        let total: usize = self.lights.iter().map(|s| s.lights.len()).sum();
        if total >= MAX_LIGHTS {
            return Err(format!("more than {MAX_LIGHTS} light2d lights in one frame: the rest are left out"));
        }
        let m = self.xf;
        // The radius grows with the group's scale (its average, when the
        // two axes differ); the direction turns and flips with it.
        let k = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
        let (s, c) = rot.sin_cos();
        let d = [m[0] * c + m[2] * s, m[1] * c + m[3] * s];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        let dir = if len > 1e-9 { [d[0] / len, d[1] / len] } else { [1.0, 0.0] };
        let half = cone / 2.0;
        let cone = if cone > 0.0 && half < std::f32::consts::PI {
            [half.cos(), (half * (1.0 - soft)).cos().max(half.cos() + 1e-4)]
        } else {
            [-2.0, -1.0]
        };
        self.lights[set as usize].lights.push(Light2d {
            pos: apply(m, [x, y]),
            radius: radius * k,
            color: [color[0] * energy, color[1] * energy, color[2] * energy],
            dir,
            cone,
            height: num(cmd, "height", radius / 4.0).max(0.0) * k,
            shadows: cmd.get("shadows").and_then(N::as_bool).unwrap_or(true),
            penumbra: num(cmd, "penumbra", 0.0).max(0.0) * k,
        });
        Ok(())
    }

    /// `normal: name` on a sprite, sprites, riders or tilemap: assets/name.png, laid
    /// out like the command's image (same regions, same tiles), whose
    /// colours are the surface's directions for the lit group's lights
    /// (OpenGL style: red right, green up, blue out of the screen). Outside
    /// a lit group it changes nothing.
    pub(super) fn normal_map<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<Option<u32>, String> {
        let Some(v) = cmd.get("normal").filter(|v| !v.is_null()) else { return Ok(None) };
        let Some(name) = v.as_str() else { return Err(format!("normal needs an image name, not {}", v.to_json())) };
        if !["sprite", "sprites", "riders", "tilemap"].iter().any(|k| cmd.get(k).is_some()) {
            return Err(format!("normal: {name} only works on sprite, sprites, riders and tilemap"));
        }
        let scoped = self.sc(name);
        match self.image(&scoped) {
            Some((tex, _, _)) => Ok(Some(tex)),
            None => Err(format!("no normal map {}", asset_file(name, "png"))),
        }
    }

    /// A sprite or tilemap's `filter:` (`nearest` or `linear`), else the
    /// game's default (`config: filter`): true for smooth sampling.
    pub(super) fn filter<'v, N: Node<'v>>(&self, cmd: N, what: &str) -> Result<bool, String> {
        match cmd.get("filter") {
            None => Ok(self.linear),
            Some(f) if f.is_null() => Ok(self.linear),
            Some(f) => match f.as_str() {
                Some("nearest") => Ok(false),
                Some("linear") => Ok(true),
                _ => Err(format!("{what} filter needs nearest or linear, not {}", f.to_json())),
            },
        }
    }

    /// Select shader `name` for the next shape, with params from `cmd`.
    pub(super) fn use_shader<'v, N: Node<'v>>(&mut self, name: &str, cmd: N, three: bool) -> Result<(), String> {
        let Some((id, params)) = self.textures.shader(&self.sc(name)) else {
            return Err(format!("unknown or broken shader {name:?}"));
        };
        if let Err(e) = self.textures.shader_works(id, three) {
            return Err(format!("shader {name}: {e}"));
        }
        self.shader = id;
        self.params = [0.0; MAX_PARAMS];
        let mut images = [0; IMAGE_SLOTS];
        let mut unseen = Vec::new();
        for (slot, img) in self.textures.shader_images(id).iter().enumerate().take(IMAGE_SLOTS) {
            match self.image(&self.sc(img)) {
                Some((t, _, _)) => images[slot] = t,
                None => unseen.push(img.clone()),
            }
        }
        self.shader_imgs.insert(id, images);
        let given = cmd.get("params").filter(|g| g.is_map());
        // A batch's list with a value for each item is `each3`'s.
        let batch = three && ["meshes", "billboards"].iter().any(|k| cmd.get(k).is_some());
        let (mut missing, mut bad) = (Vec::new(), Vec::new());
        for p in params.iter() {
            match given.and_then(|g| g.get(&p.name)) {
                Some(v) if batch && p.per_item(v) => {}
                Some(v) => {
                    if let Err(e) = p.fill(v, &mut self.params) {
                        bad.push(e);
                    }
                }
                None => missing.push(p.name.as_str()),
            }
        }
        // Free names in a shader become parameters, so a typo shows
        // up here as a missing or unknown parameter.
        let unknown: Vec<String> = given
            .and_then(N::entries)
            .into_iter()
            .flatten()
            .map(|(k, _)| k.into_owned())
            .filter(|k| !params.iter().any(|p| &p.name == k))
            .collect();
        if !unseen.is_empty() {
            Err(format!("shader {name}: no image {} (draw a group into it first, or a canvas, or add assets/<name>.png); it reads clear", unseen.join(", ")))
        } else if !missing.is_empty() {
            Err(format!("shader {name}: missing params {} (using 0)", missing.join(", ")))
        } else if !unknown.is_empty() {
            Err(format!("shader {name}: unknown params {}", unknown.join(", ")))
        } else if !bad.is_empty() {
            Err(format!("shader {name}: {}", bad.join("; ")))
        } else {
            Ok(())
        }
    }

    pub(super) fn rect_shape(&mut self, r: [f32; 4], rot: f32, fill: bool, lw: f32, color: [f32; 4]) {
        let pts = rotated(r, rot);
        if fill {
            return self.solid_quad(pts, color);
        }
        let (lw, color) = self.line_look(lw, color);
        // Drawn between two rects, half the outline's width to each side.
        let (hw, [x, y, w, h]) = (lw.abs() / 2.0, r);
        let (x, y, w, h) = (x.min(x + w), y.min(y + h), w.abs(), h.abs());
        let (ix, iy) = (hw.min(w / 2.0), hw.min(h / 2.0));
        let outer = rotated([x - hw, y - hw, w + lw.abs(), h + lw.abs()], rot);
        let inner = rotated([x + ix, y + iy, w - 2.0 * ix, h - 2.0 * iy], rot);
        self.bbox = Some(bbox_of(pts.into_iter()));
        for i in 0..4 {
            let j = (i + 1) % 4;
            self.solid_quad([outer[i], outer[j], inner[j], inner[i]], color);
        }
        self.bbox = None;
    }

    pub(super) fn circle_shape(&mut self, [x, y, r]: [f32; 3], fill: bool, lw: f32, color: [f32; 4]) {
        // More segments when a group scales the circle up. An outline is
        // drawn between two circles, half its width to each side of `r`.
        let k = self.zoom();
        let (lw, color) = if fill { (lw, color) } else { self.line_look(lw, color) };
        let (r, hw) = (r.abs(), lw.abs() / 2.0);
        let edge = if fill { r } else { r + hw };
        let n = ((edge * k * 0.8) as usize).clamp(12, 64);
        let turn = |i: usize| (i as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
        let on = |r: f32, (s, c): (f32, f32)| [x + r * c, y + r * s];
        if fill {
            let pts: Vec<[f32; 2]> = (0..n).map(|i| on(r, turn(i))).collect();
            return self.polygon(&pts, true, lw, color);
        }
        self.bbox = Some([x - r, y - r, x + r, y + r]);
        let inner = (r - hw).max(0.0);
        let mut last = turn(0);
        for i in 1..=n {
            let next = turn(i % n);
            self.solid_quad([on(edge, last), on(edge, next), on(inner, next), on(inner, last)], color);
            last = next;
        }
        self.bbox = None;
    }

    pub(super) fn shape<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<(), String> {
        let color = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
        let fill = cmd.get("fill").and_then(N::as_bool).unwrap_or(true);
        let lw = num(cmd, "line", 2.0);
        let rot = num(cmd, "rot", 0.0);
        if let Some(r) = cmd.get("rect") {
            let Some([x, y, w, h]) = fixed(Some(r)) else { return Err("rect needs [x y w h]".into()) };
            self.rect_shape([x, y, w, h], rot, fill, lw, color);
        } else if let Some(c) = cmd.get("circle") {
            let Some([x, y, r]) = fixed(Some(c)) else { return Err("circle needs [x y r]".into()) };
            self.circle_shape([x, y, r], fill, lw, color);
        } else if let Some(r) = cmd.get("rects") {
            // Many rects in one command: [x y w h x y w h ...], each in its
            // own `colors` entry if given. Far cheaper for a game to build
            // (and to send as JSON) than one map per rect.
            let mut kept = std::mem::take(&mut self.kept);
            let read = kept.rects();
            read.read(cmd, r)?;
            let (a, colors) = (&read.nums, &read.colors);
            let rots = batch_rots(cmd, a.len() / 4, "rects")?;
            let of = |i: usize| colors.as_ref().map_or(color, |cs| cs[i]);
            if fill && self.shader == 0 && !a.is_empty() {
                // All in one batch, so it is looked up once.
                let xf = self.xf;
                let v = self.out(0);
                v.reserve(a.len() / 4 * 6);
                for (i, q) in a.as_chunks::<4>().0.iter().enumerate() {
                    let p = rotated(*q, rots.as_ref().map_or(rot, |r| r[i]));
                    push_quad(v, xf, p, [WHITE_UV; 4], of(i));
                }
                self.kept = kept;
                return Ok(());
            }
            for (i, q) in a.chunks_exact(4).enumerate() {
                let c = of(i);
                self.rect_shape([q[0], q[1], q[2], q[3]], rots.as_ref().map_or(rot, |r| r[i]), fill, lw, c);
            }
            self.kept = kept;
        } else if let Some(r) = cmd.get("circles") {
            let colors = batch_colors(cmd, "circles")?;
            for (i, q) in batch_nums(r, 3, "circles")?.chunks_exact(3).enumerate() {
                let c = colors.as_ref().map_or(color, |cs| cs[i]);
                self.circle_shape([q[0], q[1], q[2]], fill, lw, c);
            }
        } else if let Some(list) = cmd.get("sprites") {
            self.sprites(cmd, list, color, rot)?;
        } else if let Some(list) = cmd.get("riders") {
            self.riders(cmd, list, color, rot)?;
        } else if let Some(l) = cmd.get("line").filter(|l| l.is_list()) {
            // (A number is the outline width of a `poly`, below.)
            let Some([x1, y1, x2, y2]) = fixed(Some(l)) else { return Err("line needs [x1 y1 x2 y2]".into()) };
            self.line([x1, y1], [x2, y2], num(cmd, "width", 2.0), color);
        } else if let Some(p) = cmd.get("poly").filter(|p| p.is_list()) {
            let pts = poly_points(p)?;
            self.polygon(&pts, fill, lw, color);
        } else if let Some(p) = cmd.get("polyline") {
            let pts = line_points(p, "polyline")?;
            let colors = match cmd.get("colors").filter(|c| !c.is_null()) {
                None => vec![color; pts.len()],
                Some(cs) => {
                    let (Some(len), Some(cs)) = (cs.len(), cs.items()) else { return Err("polyline: colors needs a list".into()) };
                    if len != pts.len() {
                        return Err(format!("polyline: {} points but {len} colors", pts.len()));
                    }
                    cs.map(|c| parse_color(c).ok_or_else(|| format!("polyline: bad color {}", c.to_json()))).collect::<Result<_, _>>()?
                }
            };
            let style = line_style(cmd, "polyline")?;
            self.polyline(&pts, &colors, num(cmd, "width", 2.0), style);
        } else if let Some(ls) = cmd.get("polylines") {
            // Many lines of one style in one command, each its own list of
            // points (flat or pairs), each in its own `colors` entry if given.
            let Some(items) = ls.items() else { return Err("polylines needs a list of point lists".into()) };
            let lines = items.map(|l| line_points(l, "polylines")).collect::<Result<Vec<_>, _>>()?;
            let colors = match cmd.get("colors").filter(|c| !c.is_null()) {
                None => None,
                Some(cs) => {
                    let (Some(len), Some(cs)) = (cs.len(), cs.items()) else { return Err("polylines: colors needs a list".into()) };
                    if len != lines.len() {
                        return Err(format!("polylines: {} lines but {len} colors", lines.len()));
                    }
                    Some(cs.map(|c| parse_color(c).ok_or_else(|| format!("polylines: bad color {}", c.to_json()))).collect::<Result<Vec<_>, _>>()?)
                }
            };
            let style = line_style(cmd, "polylines")?;
            let width = num(cmd, "width", 2.0);
            for (i, pts) in lines.iter().enumerate() {
                let c = colors.as_ref().map_or(color, |cs| cs[i]);
                self.polyline(pts, &vec![c; pts.len()], width, style);
            }
        } else if let Some(t) = cmd.get("text") {
            let s = match t.as_str() {
                Some(s) => s.to_string(),
                None => t.to_json().to_string(),
            };
            let align = cmd.get("align").and_then(N::as_str);
            let fx = text_fx(cmd)?;
            if let Some(font) = cmd.get("font").and_then(N::as_str) {
                let size = num(cmd, "size", 16.0);
                let features = text_features(cmd)?;
                return self.font_text(&s, font, num(cmd, "x", 0.0), num(cmd, "y", 0.0), size, align, color, fx, &features);
            }
            let size = num(cmd, "size", 2.0);
            let width = s.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f32 * 8.0 * size;
            let mut x = num(cmd, "x", 0.0);
            match align {
                Some("center") => x -= width / 2.0,
                Some("right") => x -= width,
                _ => {}
            }
            let y = num(cmd, "y", 0.0);
            let rows = s.split('\n').count() as f32;
            self.measured([x, y, width, 8.0 * size * (1.0 + 1.25 * (rows - 1.0))]);
            // The bitmap font has no outline shape of its own, so outlines
            // and shadows are copies of the text, offset around it.
            let ring = fx.outline.map(|(w, _)| bitmap_ring(w, size)).unwrap_or_default();
            if let Some(([dx, dy], c)) = fx.shadow {
                for [ox, oy] in ring.iter().copied().chain([[0.0, 0.0]]) {
                    self.styled_text(&s, x + dx + ox, y + dy + oy, size, c, fx.bold, fx.italic);
                }
            }
            if let Some((_, c)) = fx.outline {
                for &[ox, oy] in &ring {
                    self.styled_text(&s, x + ox, y + oy, size, c, fx.bold, fx.italic);
                }
            }
            self.styled_text(&s, x, y, size, color, fx.bold, fx.italic);
        } else if let Some(grid) = cmd.get("tilemap") {
            self.tilemap(cmd, grid, color)?;
        } else if let Some(name) = cmd.get("sprite").and_then(N::as_str) {
            let linear = self.filter(cmd, "sprite")?;
            let sheet = self.sc(name);
            let Some((tex, tw, th)) = self.image(&sheet) else {
                return Err(format!("no sprite {}", asset_file(name, "png")));
            };
            let region = match cmd.get("region").and_then(N::as_str) {
                Some(r) => Some(self.textures.region(&sheet, r).map_err(|e| format!("sprite {name}: {e}"))?),
                None => None,
            };
            let [rx, ry, rw, rh] = region.map_or([0.0, 0.0, tw, th], |r| r.rect);
            let (mut w, mut h) = (num(cmd, "w", rw), num(cmd, "h", rh));
            let flip = |k: &str| cmd.get(k).and_then(N::as_bool).unwrap_or(false);
            let (fx, fy) = (flip("flip-x"), flip("flip-y"));
            let (mut x, mut y) = (num(cmd, "x", 0.0), num(cmd, "y", 0.0));
            // fit: the image keeps its shape inside the w x h box, centred
            // (x y is the box's top left; the pivot doesn't apply).
            let fit = flip("fit") && rw > 0.0 && rh > 0.0;
            if fit {
                let k = (w / rw).min(h / rh);
                (x, y) = (x + (w - rw * k) / 2.0, y + (h - rh * k) / 2.0);
                (w, h) = (rw * k, rh * k);
            }
            let pivot = match cmd.get("pivot").filter(|p| !p.is_null() && !fit) {
                Some(p) => match fixed(Some(p)) {
                    Some([px, py]) => Some([px, py]),
                    _ => return Err("sprite pivot needs [px py]".into()),
                },
                None => region.and_then(|r| r.pivot).filter(|_| !fit),
            };
            let pts = sprite_corners([x, y, w, h], pivot, fx, fy, rot);
            let slice = match cmd.get("slice").filter(|v| !v.is_null()) {
                Some(v) => match fixed(Some(v)) {
                    Some(b) => Some(b),
                    None => return Err("sprite slice needs [left top right bottom]".into()),
                },
                None => region.and_then(|r| r.slice),
            };
            let repeat = parse_repeat(cmd, "sprite")?;
            if slice.is_none() && repeat == [false, false] {
                self.quad_filtered(tex, pts, region_uvs([rx, ry, rw, rh], [tw, th], fx, fy), color, linear);
                return Ok(());
            }
            let offset = parse_offset(cmd, "sprite")?;
            let tile = match cmd.get("slice-mode").filter(|v| !v.is_null()).map(|v| v.as_str()) {
                None | Some(Some("stretch")) => false,
                Some(Some("tile")) => true,
                Some(m) => return Err(format!("sprite slice-mode {}: use stretch or tile", m.map_or("(not a string)".into(), |m| format!("{m:?}")))),
            };
            let pieces = sprite_pieces([rx, ry, rw, rh], [w, h], slice, tile, repeat, offset).map_err(|e| format!("sprite {name}: {e}"))?;
            // Each piece is a part of the w x h box in the art's own
            // orientation; flips mirror where it lands (as the uvs do above).
            let at = |s: f32, t: f32| {
                let [a, b, _, d] = pts;
                [a[0] + s * (b[0] - a[0]) + t * (d[0] - a[0]), a[1] + s * (b[1] - a[1]) + t * (d[1] - a[1])]
            };
            for ([dx, dy, dw, dh], [sx, sy, sw, sh]) in pieces {
                let (mut s0, mut s1, mut u0, mut u1) = (dx / w, (dx + dw) / w, sx / tw, (sx + sw) / tw);
                let (mut t0, mut t1, mut v0, mut v1) = (dy / h, (dy + dh) / h, sy / th, (sy + sh) / th);
                if fx {
                    (s0, s1, u0, u1) = (1.0 - s1, 1.0 - s0, u1, u0);
                }
                if fy {
                    (t0, t1, v0, v1) = (1.0 - t1, 1.0 - t0, v1, v0);
                }
                self.quad_filtered(tex, [at(s0, t0), at(s1, t0), at(s1, t1), at(s0, t1)], [[u0, v0], [u1, v0], [u1, v1], [u0, v1]], color, linear);
            }
        } else {
            return Err(format!("unknown draw command: {}", cmd.to_json()));
        }
        Ok(())
    }
}

/// Whether a hosted game's command needs a frame of its own to draw as the
/// game means it: a `post`, or a group drawn `into` an image, at any depth.
fn wants_frame(c: &Value) -> bool {
    c.get("post").is_some()
        || c.get("into").is_some_and(|v| !v.is_null())
        || c.get("group").and_then(Value::as_array).is_some_and(|g| g.iter().any(wants_frame))
}
