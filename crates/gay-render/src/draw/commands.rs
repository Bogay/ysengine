//! Walking draw commands: one command, layers, images, canvases, group clips, 3D scenes.

use super::*;

/// Rewrite the asset names in a canvas's commands that a host takes from a
/// hosted game (`id:name`) to the names that game's own assets are kept
/// under, as [`Builder::sc`] does outside a canvas. Particles are left out:
/// a system's own sprites need the hosted game's scope too.
pub(super) fn scope_hosted_assets(cmds: &mut Value, hosted: &Hosted) {
    match cmds {
        Value::Array(list) => list.iter_mut().for_each(|c| scope_hosted_assets(c, hosted)),
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                match v {
                    Value::String(name) if matches!(k.as_str(), "sprite" | "sheet" | "texture" | "image" | "billboard" | "mesh" | "font" | "shader") => {
                        if let Some((id, bare)) = name.split_once(':')
                            && hosted.contains_key(id) {
                            *name = format!("{}{bare}", scope_prefix(id));
                        }
                    }
                    _ => scope_hosted_assets(v, hosted),
                }
            }
        }
        _ => {}
    }
}

impl<'a> Builder<'a> {
    /// Returns an error message for a malformed command (skipped, not fatal).
    pub fn command<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<(), String> {
        match self.light_set {
            Some(set) if cmd.get("occluder").and_then(N::as_bool) == Some(true) => {
                let mark = self.mark();
                let r = self.command_ids(cmd);
                let r2 = self.occluder(cmd, mark, set as usize);
                r.and(r2)
            }
            _ => self.command_ids(cmd),
        }
    }

    /// `command`, recording where a command with an `id` was drawn.
    pub(super) fn command_ids<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<(), String> {
        let id = match (&self.ids, cmd.get("id").and_then(N::as_str)) {
            (Some(_), Some(id)) if !self.no_ids => id.to_string(),
            _ => return self.draw_command(cmd),
        };
        if cmd.get("mesh").is_some() {
            // Its shape is known once the camera is (see take_ids).
            return self.draw_command(cmd);
        }
        let layer = self.stage;
        // What it draws is cut to the clip, a clipped group's own included.
        let clip = self.group_clip(cmd).ok().flatten().map(|(_, c)| c).or(self.clip);
        let ids = self.ids.as_mut().unwrap();
        // The slot is taken before drawing, so a group comes below its children.
        let slot = ids.len();
        ids.push(IdRecord { shape: IdShape { id, hull: Vec::new(), tris: Vec::new() }, layer, depth: 0.0 });
        let mark = self.mark();
        let r = self.draw_command(cmd);
        let hull = clip_hull(convex_hull(self.points_since(mark)), clip);
        let tris = self.pick_tris(cmd, mark);
        if let Some(ids) = &mut self.ids {
            ids[slot].shape.hull = hull;
            ids[slot].shape.tris = tris;
        }
        r
    }

    pub(super) fn draw_command<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<(), String> {
        if !self.with.is_empty() && cmd.get(shown::WITH_MARK).is_some() {
            return self.host_commands();
        }
        if let Some(v) = cmd.get("viewport") {
            return self.viewport(v, cmd);
        }
        if let Some(g) = cmd.get("group") {
            let Some(children) = g.items() else { return Err("group needs a list of commands".into()) };
            let children = y_sorted(cmd, children)?;
            let own = self.group_clip(cmd)?;
            // A group's blend is its children's, unless they name their own.
            let blend = Blend::of(cmd)?;
            let ambient = match cmd.get("ambient").filter(|a| !a.is_null()) {
                None => None,
                Some(a) => Some(parse_color(a).ok_or_else(|| format!("group ambient: bad color {}", a.to_json()))?),
            };
            let own3 = if group_is_3d(cmd) { Some(group_matrix(cmd)?) } else { None };
            // `fog: false` and `sky: false`: its 3D draws skip the fog, its cameras draw no sky.
            let fog = self.fog3(cmd)?;
            let no_sky = match cmd.get("sky") {
                None => self.no_sky,
                Some(v) if v.is_null() => self.no_sky,
                Some(v) if v.as_bool() == Some(false) => true,
                Some(v) => return Err(format!("group sky is false (no sky), not {}", v.to_json())),
            };
            let (outer_fog, outer_no_sky) = (self.fog, self.no_sky);
            (self.fog, self.no_sky) = (fog, no_sky);
            let (outer, outer_clip, outer_rect, outer_pass, outer_blend) = (self.xf, self.clip, self.rect, self.pass, self.blend);
            let (outer_lit, outer_set, outer3) = (self.lit, self.light_set, self.xf3);
            self.blend = blend.unwrap_or(outer_blend);
            self.xf = compose(outer, group_transform(cmd));
            if let Some(m) = own3 {
                self.xf3 = Some(outer3.map_or(m, |o| crate::mesh::mul(&o, &m)));
            }
            if let Some((rect, clip)) = own {
                (self.clip, self.rect, self.pass) = (Some(clip), Some(rect), Some(None));
            }
            if let Some([r, g, b, _]) = ambient {
                // A lit group: its own lights, the outer group's don't reach in.
                self.lights.push(LightSet { ambient: [r, g, b], lights: Vec::new(), edges: Vec::new() });
                let k = (self.lights.len() - 1) as u32;
                (self.lit, self.light_set) = (Some(k), Some(k));
            }
            if unlit(cmd) {
                self.lit = None;
            }
            let into = match cmd.get("into").filter(|v| !v.is_null()) {
                None => None,
                Some(v) => Some(into_target("group", v)?),
            };
            // An `into` group ignores `alpha` (even a bad one).
            let alpha = if into.is_some() { 1.0 } else { group_alpha(cmd)? };
            // Fully see-through: nothing of it is drawn. Picking still walks it,
            // so its `id` hit areas stay (as a hidden shape's do).
            let hidden = alpha <= 0.0 && self.ids.is_none();
            // Picking and hosted games draw it in place (their posts don't run).
            // A group with `alpha` below 1 is one too, unless a frame of its own
            // would be wrong: inside a lit group (its lights don't reach into a
            // layer), holding 3D of this scene (the layer has no depth or sky of
            // it), or a single plain shape (nothing to overlap).
            let can_layer = self.logical.is_some() && self.ids.is_none() && (self.scope.is_empty() || self.own_frame);
            let fading = alpha < 1.0 && self.ids.is_none() && into.is_none();
            let lit_here = self.lit.is_some() || self.light_set.is_some();
            let layered = can_layer
                && (g.items().is_some_and(|mut cs| cs.any(|c| c.get("post").is_some()))
                    || (fading && !lit_here && !holds_3d(&children) && !is_one_plain_shape(&children)));
            // No layers here (or a lit group): the alpha goes into the colours.
            let mark = (fading && !layered && !hidden).then(|| self.fade_mark());
            let mut problem = Ok(());
            if hidden {
                // Nothing to draw.
            } else if let Some((name, size)) = into {
                // Drawn into an image, not here: nothing of it is on screen to pick.
                if self.ids.is_none() {
                    problem = if self.logical.is_none() || !(self.scope.is_empty() || self.own_frame) {
                        Err(format!("group into {name}: a hosted game's view can't draw into an image here"))
                    } else {
                        let (k, problem) = self.layer_frame(children.iter().copied(), size);
                        // Under the name its readers look it up by (a hosted game's is scoped).
                        self.targets.insert(self.sc(&name).into_owned(), LAYER_TEXTURE + k);
                        problem
                    };
                }
            } else if layered {
                problem = self.layer(children.iter().copied(), alpha);
            } else {
                for c in children {
                    if let Err(e) = self.command(c)
                        && problem.is_ok() {
                        problem = Err(e);
                    }
                }
            }
            if let Some(m) = mark {
                self.fade_since(&m, alpha);
            }
            (self.xf, self.clip, self.rect, self.pass, self.blend) = (outer, outer_clip, outer_rect, outer_pass, outer_blend);
            (self.lit, self.light_set, self.xf3) = (outer_lit, outer_set, outer3);
            (self.fog, self.no_sky) = (outer_fog, outer_no_sky);
            return problem;
        }
        if let Some(p) = cmd.get("light2d") {
            return self.light2d(p, cmd);
        }
        if let Some(c) = cmd.get("canvas") {
            return self.canvas(c, cmd);
        }
        if cmd.get("particles").is_some() {
            return self.particles(cmd);
        }
        if ["camera3d", "light3d", "mesh", "billboard", "meshes", "billboards", "ribbon"].iter().any(|k| cmd.get(k).is_some()) {
            return self.command3d(cmd);
        }
        if let Some(post) = cmd.get("post") {
            // A post-process pass over the whole frame: {post: name, params: {...}}.
            let Some(name) = post.as_str() else { return Err("post needs a shader name".into()) };
            if !self.scope.is_empty() && !self.own_frame {
                // A hosted game's post passes would cover the whole frame:
                // they run when its view has a frame of its own.
                return Ok(());
            }
            (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
            let into = cmd.get("into").filter(|v| !v.is_null()).map(|v| into_target("post", v)).transpose()?;
            // A game's own defshader named bloom or tonemap wins over the built-in step.
            if let Some(&(_, id, keys)) = BUILTIN_POSTS.iter().find(|b| b.0 == name)
                && self.textures.shader(&self.sc(name)).is_none()
            {
                if into.is_some() {
                    return Err(format!("post {name} can't draw into an image: only a defshader's post can"));
                }
                let (params, problem) = builtin_params(cmd, name, keys);
                self.posts.push((id, params, [0; IMAGE_SLOTS], None));
                return problem;
            }
            let problem = self.use_shader(name, cmd, false);
            if self.shader != 0 {
                let images = self.shader_images();
                // Named only now: the shader's own reads of the name mean the image before it.
                let into = into.map(|(name, size)| {
                    let slot = self.layers.len() as u32;
                    self.layers.push(Layer::by_post());
                    self.targets.insert(self.sc(&name).into_owned(), LAYER_TEXTURE + slot);
                    PostInto { slot, size }
                });
                self.posts.push((self.shader, self.params, images, into));
            }
            (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
            return problem;
        }
        (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
        let mut problem = Ok(());
        if let Some(name) = cmd.get("shader").and_then(N::as_str) {
            problem = self.use_shader(name, cmd, false);
        }
        let (outer_blend, outer_lit, outer_normal) = (self.blend, self.lit, self.normal);
        if unlit(cmd) {
            self.lit = None;
        }
        // A normal map that can't be read: drawn flat, and said.
        let (normal, bad_normal) = match self.normal_map(cmd) {
            Ok(n) => (n, Ok(())),
            Err(e) => (None, Err(e)),
        };
        let r = match Blend::of(cmd) {
            Ok(b) => {
                self.blend = b.unwrap_or(outer_blend);
                self.normal = normal;
                self.shape(cmd).and(bad_normal)
            }
            Err(e) => Err(e),
        };
        (self.blend, self.lit, self.normal) = (outer_blend, outer_lit, outer_normal);
        (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
        r.and(problem)
    }

    /// A group holding a `post` (`Layer`): `children` drawn by a builder of
    /// their own, as this one would draw them here (transform, clip, blend,
    /// the 3D camera and lights so far), then the layer's frame drawn over
    /// the whole canvas, blended as the group is. A lit group's lights don't
    /// reach into it. `alpha` is how much of it shows (a group's `alpha`).
    pub(super) fn layer<'v, N: Node<'v>>(&mut self, children: impl Iterator<Item = N>, alpha: f32) -> Result<(), String> {
        let (k, problem) = self.layer_frame(children, 1.0);
        let logical = self.logical.unwrap_or((1, 1));
        let (clip, blend) = (self.clip, self.blend);
        let (w, h) = (logical.0 as f32, logical.1 as f32);
        let verts = [([0.0, 0.0], [0.0, 0.0]), ([w, 0.0], [1.0, 0.0]), ([w, h], [1.0, 1.0]), ([0.0, 0.0], [0.0, 0.0]), ([w, h], [1.0, 1.0]), ([0.0, h], [0.0, 1.0])]
            .map(|(pos, uv)| Vertex { pos, uv, color: [1.0, 1.0, 1.0, alpha] })
            .to_vec();
        let blend = if blend == Blend::Add { Blend::Plus } else { Blend::Over };
        self.cut = false;
        // A clipped group's posts stay inside its clip, as its draws do.
        self.batches.push(Batch { texture: LAYER_TEXTURE + k, shader: 0, params: [0.0; MAX_PARAMS], verts, clip, linear: false, blend, particles: None, lit: None, normal: None, images: [0; IMAGE_SLOTS] });
        problem
    }

    /// The `Layer` of a group's `children`, drawn by a builder of their own
    /// as this one would draw them here, at `size` times the canvas on
    /// screen: its index in `layers`, and the first problem.
    pub(super) fn layer_frame<'v, N: Node<'v>>(&mut self, children: impl Iterator<Item = N>, size: f32) -> (u32, Result<(), String>) {
        let logical = self.logical.unwrap_or((1, 1));
        let mut scene = Scene3d {
            camera: self.scene.camera.clone(),
            light: self.scene.light.clone(),
            points: self.scene.points.clone(),
            ..Default::default()
        };
        if self.no_sky {
            scene.camera.sky = None;
        }
        let (scale, xf, xf3, clip, rect, linear, blend, batch3d) = (self.scale, self.xf, self.xf3, self.clip, self.rect, self.linear, self.blend, self.batch3d);
        // In a clipped group its 3D gets a clipped scene of its own.
        let pass = self.pass.map(|_| None);
        let (hosted, layers, targets) = (self.hosted.clone(), std::mem::take(&mut self.layers), std::mem::take(&mut self.targets));
        let mut problem = Ok(());
        let mut b = Builder::new(&mut *self.textures);
        (b.scale, b.xf, b.xf3, b.clip, b.rect, b.pass, b.linear, b.blend) = (scale, xf, xf3, clip, rect, pass, linear, blend);
        (b.fog, b.no_sky) = (self.fog, self.no_sky);
        (b.hosted, b.layers, b.targets, b.logical, b.batch3d, b.scene) = (hosted, layers, targets, Some(logical), batch3d, scene);
        (b.scope, b.no_ids, b.own_frame) = (self.scope.clone(), self.no_ids, self.own_frame);
        (b.with, b.kept) = (std::mem::take(&mut self.with), std::mem::take(&mut self.kept));
        for c in children {
            if let Err(e) = b.command(c)
                && problem.is_ok() {
                problem = Err(e);
            }
        }
        let mut scenes3d = vec![b.scene];
        scenes3d.append(&mut b.clipped);
        let layer = Layer { batches: b.batches, scenes3d, lights: b.lights, posts: b.posts, size, logical: self.own_frame.then_some(logical), by_post: false };
        (self.layers, self.targets, self.batch3d, self.with, self.kept) = (b.layers, b.targets, b.batch3d, b.with, b.kept);
        let k = self.layers.len() as u32;
        self.layers.push(layer);
        (k, problem)
    }

    /// The images the current shader reads (`shader_imgs`).
    pub(super) fn shader_images(&self) -> [u32; IMAGE_SLOTS] {
        if self.shader == 0 { [0; IMAGE_SLOTS] } else { self.shader_imgs.get(&self.shader).copied().unwrap_or_default() }
    }

    /// An image by name: one a group was drawn `into` this frame (the
    /// canvas's size), else a canvas or `assets/<name>.png`.
    pub(super) fn image(&mut self, name: &str) -> Option<(u32, f32, f32)> {
        if let Some(&id) = self.targets.get(name) {
            let (w, h) = self.logical.unwrap_or((1, 1));
            return Some((id, w as f32, h as f32));
        }
        self.textures.sprite(name)
    }

    /// `{canvas: name, size: [w h], draw: [cmd ...], background: color}`:
    /// draws its commands into an image of `size` pixels that `sprite`,
    /// `sprites`, a tilemap `sheet`, a mesh `texture` or a `billboard` can
    /// name, from here on in this frame. It draws nothing where it stands.
    /// The image is drawn again only when what it holds changes (its
    /// commands, size or background): the GPU copy is a cache of the view,
    /// so a canvas missing from a frame's view is gone.
    /// With `feedback: true` its commands read the picture it had a tick
    /// before by its own name, and it is drawn once per game tick.
    pub(super) fn canvas<'v, N: Node<'v>>(&mut self, name: N, cmd: N) -> Result<(), String> {
        let Some(name) = name.as_str().filter(|n| !n.is_empty()) else {
            return Err(format!("canvas needs a name, not {}", name.to_json()));
        };
        let size = match fixed::<N, 2>(cmd.get("size")) {
            Some([w, h]) if (1.0..=MAX_CANVAS).contains(&w) && (1.0..=MAX_CANVAS).contains(&h) => (w.round() as u32, h.round() as u32),
            _ => return Err(format!("canvas {name} needs size: [w h], 1 to {MAX_CANVAS} pixels each")),
        };
        let draw = match cmd.get("draw").filter(|d| !d.is_null()) {
            None => None,
            Some(d) if d.is_list() => Some(d),
            Some(d) => return Err(format!("canvas {name}: draw needs a list of commands, not {}", d.to_json())),
        };
        let background = match cmd.get("background").filter(|c| !c.is_null()) {
            None => [0.0; 4],
            Some(c) => parse_color(c).ok_or_else(|| format!("canvas {name}: bad background {}", c.to_json()))?,
        };
        let feedback = match cmd.get("feedback").filter(|f| !f.is_null()) {
            None => false,
            Some(f) => f.as_bool().ok_or_else(|| format!("canvas {name}: feedback is true or false, not {}", f.to_json()))?,
        };
        if self.ids.is_some() {
            // Picking draws nothing: the frame's canvases are already there.
            return Ok(());
        }
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (size, background.map(f32::to_bits), self.linear, feedback).hash(&mut h);
        if let Some(d) = draw {
            hash_node(d, &mut h);
        }
        let key = h.finish();
        let scoped = self.sc(name).into_owned();
        if self.textures.canvas_fresh(&scoped, size, key, feedback) {
            return Ok(());
        }
        let mut cmds = draw.map_or(Value::Array(Vec::new()), N::to_json);
        if self.scope.is_empty() && !self.hosted.is_empty() {
            // The canvas's commands are drawn without this builder, so the
            // assets they take from a hosted game (`id:name`) are scoped here.
            scope_hosted_assets(&mut cmds, &self.hosted);
        }
        let scope = self.scope.clone();
        match self.textures.canvas_draw(&scoped, size, background, &cmds, &scope, self.linear, key, feedback).first() {
            None => Ok(()),
            Some(e) => Err(format!("canvas {name}: {e}")),
        }
    }

    /// The boxes (x0 y0 x1 y1, logical pixels) of a `group` with `clip`: the
    /// screen box of its rect, and that box within any enclosing clip. None
    /// without one.
    ///
    /// With `scissor` instead, the first box is the one its 3D projects into,
    /// as outside it (the enclosing rect, else the whole canvas): only the
    /// pixels are cut, so a camera's view keeps its place and shape and only
    /// the part inside the box is drawn (a portal's view, drawn `into` an
    /// image the size of the screen, costs only the portal's share of it).
    pub(super) fn group_clip<'v, N: Node<'v>>(&self, cmd: N) -> Result<Option<([f32; 4], [f32; 4])>, String> {
        if cmd.get("group").is_none() {
            return Ok(None);
        }
        let (c, scissor) = match (cmd.get("clip").filter(|c| !c.is_null()), cmd.get("scissor").filter(|c| !c.is_null())) {
            (None, None) => return Ok(None),
            (Some(_), Some(_)) => return Err("group has both clip and scissor: give one".into()),
            (Some(c), None) => (c, false),
            (None, Some(c)) => (c, true),
        };
        let what = if scissor { "scissor" } else { "clip" };
        let Some([x, y, w, h]) = fixed(Some(c)) else { return Err(format!("group {what} needs [x y w h]")) };
        let pts = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(|p| apply(self.xf, p));
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for [px, py] in pts {
            b = [b[0].min(px), b[1].min(py), b[2].max(px), b[3].max(py)];
        }
        let (lw, lh) = self.logical.map_or((1.0, 1.0), |(w, h)| (w as f32, h as f32));
        let rect = if scissor { self.rect.unwrap_or([0.0, 0.0, lw, lh]) } else { b };
        if let Some(o) = self.clip {
            b = [b[0].max(o[0]), b[1].max(o[1]), b[2].min(o[2]), b[3].min(o[3])];
        }
        // An empty clip keeps its corner, so nothing draws.
        Ok(Some((rect, [b[0], b[1], b[2].max(b[0]), b[3].max(b[1])])))
    }

    /// The scene 3D commands go to now (started here if it is new), and its
    /// index in `clipped` (None: the view's own).
    pub(super) fn scene3d(&mut self) -> (&mut Scene3d, Option<usize>) {
        let start = |b: &mut Self| {
            b.cut = true;
            b.stage += 2;
            Scene3d { split: Some(b.batches.len()), clip: b.clip, rect: b.rect, order: b.stage - 1, draws: b.kept.spare_draws(), ..Default::default() }
        };
        match self.pass {
            None => {
                if self.scene.split.is_none() {
                    let s = start(self);
                    (self.scene.split, self.scene.order, self.scene.draws) = (s.split, s.order, s.draws);
                }
                (&mut self.scene, None)
            }
            Some(Some(k)) => (&mut self.clipped[k], Some(k)),
            Some(None) => {
                let s = start(self);
                self.clipped.push(s);
                let k = self.clipped.len() - 1;
                self.pass = Some(Some(k));
                (&mut self.clipped[k], Some(k))
            }
        }
    }
}

/// A group's children in draw order: as listed, or with `y-sort: true`
/// sorted by their feet, lowest on screen last, so what stands nearer the
/// viewer covers what stands behind. A child's feet are its `feet` (a y),
/// else its `y` (a sprite with `pivot: [0.5, 1]` has its feet there, and a
/// group its origin); children without either count as y 0. Children with
/// the same feet keep their order.
pub(super) fn y_sorted<'v, N: Node<'v>>(cmd: N, children: impl Iterator<Item = N>) -> Result<Vec<N>, String> {
    let mut out: Vec<N> = children.collect();
    match cmd.get("y-sort").filter(|v| !v.is_null()) {
        None => {}
        Some(v) => match v.as_bool() {
            Some(false) => {}
            Some(true) => {
                let feet = |c: N| c.get("feet").or_else(|| c.get("y")).and_then(N::as_f64).unwrap_or(0.0);
                out.sort_by(|a, b| feet(*a).total_cmp(&feet(*b)));
            }
            None => return Err(format!("group y-sort: {} is not true or false", v.to_json())),
        },
    }
    Ok(out)
}

/// Does `cmd` hold a canvas with `feedback: true`, itself or in a group or
/// another canvas? A headless run then draws the canvases of every tick
/// (`Gpu::advance_canvases`), not only of those it saves.
pub fn has_feedback<'v, N: Node<'v>>(cmd: N) -> bool {
    if cmd.get("canvas").is_some() {
        return cmd.get("feedback").and_then(N::as_bool) == Some(true) || cmd.get("draw").and_then(N::items).is_some_and(|mut cs| cs.any(has_feedback));
    }
    cmd.get("group").and_then(N::items).is_some_and(|mut cs| cs.any(has_feedback))
}

/// Can `cmd` hold a `feedback` canvas? As `has_feedback`, but a `viewport`
/// counts too: its game's own view isn't in the command.
pub fn may_feed<'v, N: Node<'v>>(cmd: N) -> bool {
    cmd.get("viewport").is_some() || has_feedback(cmd) || cmd.get("group").and_then(N::items).is_some_and(|mut cs| cs.any(may_feed))
}
