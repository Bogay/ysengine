//! Picking, viewports and hosted views, and answering mesh and particle questions.

use super::*;

/// The ids under `p`, topmost first, each once.
pub fn pick(shapes: &[IdShape], p: [f32; 2]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in shapes.iter().rev() {
        if !out.contains(&s.id) && hull_contains(&s.hull, p) && (s.tris.is_empty() || s.tris.iter().any(|t| tri_contains(t, p))) {
            out.push(s.id.clone());
        }
    }
    out
}

/// The tag a `pick` effect is answered under: its `tag`, or "pick".
pub(super) fn pick_tag(e: &Value) -> String {
    match e.get("tag") {
        None | Some(Value::Null) => "pick".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// Answer `pick` effects (`{"pick" [x y] "tag" t}`) against the shapes:
/// `{t: [id ...]}`, topmost first. A later effect with the same tag wins.
pub fn answer_picks(shapes: &[IdShape], picks: &[Value]) -> Value {
    let mut out = serde_json::Map::new();
    for e in picks {
        let ids = match nums(e.get("pick"))[..] {
            [x, y] => pick(shapes, [x, y]),
            _ => Vec::new(),
        };
        out.insert(pick_tag(e), Value::from(ids));
    }
    Value::Object(out)
}

/// Draw `view` without a GPU, only to see where its ids land, and answer
/// `picks` against it (see `answer_picks`). `scale` is the renderer's
/// physical pixels per logical pixel (TTF glyphs are cached per size).
/// A view with `viewport` commands uses `pick_view_with`.
pub fn pick_view<'v, N: Node<'v>>(
    textures: &mut dyn Textures,
    view: impl IntoIterator<Item = N> + Clone,
    scale: f32,
    logical: (u32, u32),
    picks: &[Value],
) -> Value {
    pick_view_with(textures, view, scale, logical, picks, &Hosted::new())
}

/// A hosted game as the renderer needs it (see crates/gay/src/host.rs): its last view,
/// the view of the update before it (None right after a cut: a start, a recall),
/// its canvas size, how it fits a rect (`scale` in its config: fit, integer
/// or stretch), its background, and its error if it has one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostedView {
    pub view: Arc<Vec<Value>>,
    pub before: Option<Arc<Vec<Value>>>,
    pub size: (u32, u32),
    pub scale: String,
    pub background: Value,
    pub error: Option<String>,
    /// The game's `config: filter` is `linear`.
    pub linear: bool,
}

/// Hosted games by id. Shared, so a frame takes a copy cheaply.
pub type Hosted = HashMap<String, std::sync::Arc<HostedView>>;

/// The largest `canvas` side in pixels (WebGL2 promises at least 2048;
/// the GPU's own limit is checked when it is drawn).
pub const MAX_CANVAS: f32 = 4096.0;

/// Feeds a view value into a hasher: what a `canvas` holds, to tell
/// whether it changed since it was drawn.
pub fn hash_node<'v, N: Node<'v>>(n: N, h: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    if let Some(s) = n.as_str() {
        (1u8, s).hash(h);
    } else if let Some(f) = n.as_f64() {
        (2u8, f.to_bits()).hash(h);
    } else if let Some(b) = n.as_bool() {
        (3u8, b).hash(h);
    } else if let Some(items) = n.items() {
        4u8.hash(h);
        for i in items {
            hash_node(i, h);
        }
        5u8.hash(h);
    } else if let Some(entries) = n.entries() {
        6u8.hash(h);
        for (k, v) in entries {
            k.hash(h);
            hash_node(v, h);
        }
        7u8.hash(h);
    } else {
        0u8.hash(h);
    }
}

/// What a hosted game's asset and shader names start with inside the
/// renderer, so `gpu::Mounts` reads them from the game's own folder.
pub fn scope_prefix(id: &str) -> String {
    format!("\u{1}{id}\u{1}")
}

/// How a message names asset `name`'s file: `assets/<name>.<ext>`, or a
/// package's address as it is (`pack://ui/blue.png`, crates/gay-core/src/packs.rs).
pub fn asset_file(name: &str, ext: &str) -> String {
    if name.starts_with("pack://") { format!("{name}.{ext}") } else { format!("assets/{name}.{ext}") }
}

/// Split a scoped name (`scope_prefix(id) + name`) into (id, name).
pub fn unscope(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix('\u{1}')?.split_once('\u{1}')
}

/// A viewport command's `camera3d`: a whole camera3d command, or just its
/// position [x y z] (None: the hosted game's own camera).
pub fn viewport_camera3d<'v, N: Node<'v>>(cmd: N) -> Result<Option<Value>, String> {
    match cmd.get("camera3d") {
        Some(c) if c.is_map() && c.get("camera3d").is_some() => Ok(Some(c.to_json())),
        Some(c) if c.is_list() => Ok(Some(serde_json::json!({"camera3d": c.to_json()}))),
        None => Ok(None),
        Some(c) if c.is_null() => Ok(None),
        Some(_) => Err("viewport camera3d needs a camera3d command or [x y z]".into()),
    }
}

/// A hosted game's view with its own camera3d commands swapped for `camera`
/// when there is one: in their place, so the 2D before the game's 3D still
/// draws behind it (first, when the game has none), in a group too. The
/// game's `sky` stays (an editor's camera shows the game's sky) unless
/// `camera` has its own.
pub(super) fn with_camera3d(view: &[Value], camera: Option<&Value>) -> Vec<Value> {
    let Some(c) = camera else { return view.to_vec() };
    let mut c = c.clone();
    if let Some(sky) = own_sky(view)
        && c.is_object() && c.get("sky").is_none() {
        c["sky"] = sky.clone();
    }
    let mut out = view.to_vec();
    if !swap_cameras(&mut out, &c) {
        out.insert(0, c);
    }
    out
}

/// The commands of a group drawn where it stands (not `into` an image, whose
/// scene is another one).
pub(super) fn shown_group(c: &Value) -> Option<&Vec<Value>> {
    c.get("group").filter(|_| c.get("into").is_none_or(Value::is_null)).and_then(Value::as_array)
}

fn own_sky(view: &[Value]) -> Option<&Value> {
    view.iter().rev().find_map(|v| if v.get("camera3d").is_some() { v.get("sky") } else { shown_group(v).and_then(|g| own_sky(g)) })
}

fn swap_cameras(view: &mut [Value], camera: &Value) -> bool {
    let mut any = false;
    for v in view {
        if v.get("camera3d").is_some() {
            *v = camera.clone();
            any = true;
        } else if shown_group(v).is_some()
            && let Some(inner) = v.get_mut("group").and_then(Value::as_array_mut) {
            any |= swap_cameras(inner, camera);
        }
    }
    any
}

/// The map from a hosted game's canvas to the rect [x y w h] that shows it:
/// fitted like a window (`scale`: fit, integer, stretch), then the 2D
/// camera `{x y zoom}` on top: the game point (x, y) pixels from the
/// canvas's centre sits at the rect's centre, `zoom` times as big. The
/// prelude's `host-to-game` / `host-from-game` (88-host.ys) do the same.
pub fn viewport_transform<'v, N: Node<'v>>(rect: [f32; 4], size: (u32, u32), scale: &str, camera: Option<N>) -> [f32; 6] {
    let [x, y, w, h] = rect;
    let (gw, gh) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let fit = (w / gw).min(h / gh);
    let (sx, sy) = match scale {
        "stretch" => (w / gw, h / gh),
        "integer" | "pixel" | "pixel-perfect" if fit >= 1.0 => (fit.floor(), fit.floor()),
        _ => (fit, fit),
    };
    let cam = |k: &str, d: f32| camera.and_then(|c| c.get(k)).and_then(N::as_f64).map_or(d, |v| v as f32);
    let zoom = Some(cam("zoom", 1.0)).filter(|z| *z > 0.0).unwrap_or(1.0);
    let (px, py) = (cam("x", 0.0), cam("y", 0.0));
    // canvas point p -> rect centre + zoom * s * (p - canvas centre - pan)
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let (a, d) = (zoom * sx, zoom * sy);
    [a, 0.0, 0.0, d, cx - a * (gw / 2.0 + px), cy - d * (gh / 2.0 + py)]
}

/// The lowest world y of the box (lo, hi) placed by `model`.
pub(super) fn world_min_y(model: &crate::mesh::Mat4, lo: [f32; 3], hi: [f32; 3]) -> f32 {
    (0..8)
        .map(|k| {
            let p = [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }];
            crate::mesh::transform_point(model, p)[1]
        })
        .fold(f32::MAX, f32::min)
}

/// The inverse of an affine map, None when it squashes the plane flat.
pub fn invert(m: [f32; 6]) -> Option<[f32; 6]> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

/// Where a `viewport` command of a view lands: its rect (in the
/// coordinates of the group around it), the map from those coordinates to
/// the canvas, and the map from the hosted game's canvas to the canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub id: String,
    pub rect: [f32; 4],
    pub outer: [f32; 6],
    pub game: [f32; 6],
    /// `input: true`: the hosted game gets the mouse, keys and text.
    pub input: bool,
    /// The viewport's `camera3d` (picks through it see what it shows).
    pub camera3d: Option<Value>,
    /// Its `cut-y` and `full-bright` (picks leave out what is cut away).
    pub view3d: View3d,
}

impl Placement {
    /// Is canvas point p inside the rect?
    pub fn contains(&self, p: [f32; 2]) -> bool {
        let Some(inv) = invert(self.outer) else { return false };
        let [x, y] = apply(inv, p);
        let [rx, ry, rw, rh] = self.rect;
        x >= rx && y >= ry && x < rx + rw && y < ry + rh
    }

    /// Canvas point p in the hosted game's canvas.
    pub fn to_game(&self, p: [f32; 2]) -> [f32; 2] {
        invert(self.game).map_or(p, |inv| apply(inv, p))
    }
}

/// The `viewport` commands of a view (inside groups too), in draw order,
/// for the hosted games in `hosted`.
pub fn viewports<'v, N: Node<'v>>(view: impl IntoIterator<Item = N>, hosted: &Hosted) -> Vec<Placement> {
    fn walk<'v, N: Node<'v>>(cmds: impl IntoIterator<Item = N>, xf: [f32; 6], hosted: &Hosted, out: &mut Vec<Placement>) {
        for c in cmds {
            if let Some(children) = c.get("group").and_then(N::items) {
                walk(children, compose(xf, group_transform(c)), hosted, out);
            } else if let Some(id) = c.get("viewport").and_then(N::as_str) {
                let Some(game) = hosted.get(id) else { continue };
                let Some([x, y, w, h]) = fixed(c.get("rect")) else { continue };
                let m = viewport_transform([x, y, w, h], game.size, &game.scale, c.get("camera"));
                out.push(Placement {
                    id: id.to_string(),
                    rect: [x, y, w, h],
                    outer: xf,
                    game: compose(xf, m),
                    input: c.get("input").and_then(N::as_bool).unwrap_or(false),
                    camera3d: viewport_camera3d(c).ok().flatten(),
                    view3d: View3d::of(c).unwrap_or_default(),
                });
            }
        }
    }
    let mut out = Vec::new();
    walk(view, IDENTITY, hosted, &mut out);
    out
}

/// `pick_view` for a view that may show hosted games: a pick effect with
/// `"viewport" id` picks among that game's own ids, at a point of this
/// canvas (outside the rect: nothing). The topmost viewport with the id
/// is the one picked through.
pub fn pick_view_with<'v, N: Node<'v>>(
    textures: &mut dyn Textures,
    view: impl IntoIterator<Item = N> + Clone,
    scale: f32,
    logical: (u32, u32),
    picks: &[Value],
    hosted: &Hosted,
) -> Value {
    let (asks, picks): (Vec<&Value>, Vec<&Value>) = picks.iter().partition(|e| is_particle_ask(e) || is_mesh_ask(e) || is_preload_ask(e));
    let mut asked = serde_json::Map::new();
    for e in asks {
        let answer = match e {
            e if is_mesh_ask(e) => mesh_answer(textures, e, hosted),
            e if is_preload_ask(e) => preload_answer(textures, e, ""),
            e => particle_answer(textures, e, hosted),
        };
        asked.insert(pick_tag(e), answer);
    }
    let (through, plain): (Vec<&Value>, Vec<&Value>) =
        picks.into_iter().partition(|e| e.get("viewport").is_some_and(|v| !v.is_null()));
    let plain: Vec<Value> = plain.into_iter().cloned().collect();
    let mut out = if plain.is_empty() {
        serde_json::Map::new()
    } else {
        let mut b = Builder::new(textures);
        b.scale = scale;
        b.hosted = hosted.clone();
        b.record_ids();
        for cmd in view.clone() {
            let _ = b.command(cmd);
        }
        let shapes = b.take_ids(logical);
        match answer_picks(&shapes, &plain) {
            Value::Object(m) => m,
            _ => serde_json::Map::new(),
        }
    };
    out.extend(asked);
    if through.is_empty() {
        return Value::Object(out);
    }
    let places = viewports(view, hosted);
    for e in through {
        let id = e.get("viewport").and_then(Value::as_str).unwrap_or("");
        let at = match nums(e.get("pick"))[..] {
            [x, y] => Some([x, y]),
            _ => None,
        };
        let ids = match (places.iter().rev().find(|p| p.id == id), hosted.get(id), at) {
            (Some(place), Some(game), Some(p)) if place.contains(p) => {
                let q = place.to_game(p);
                let k = (place.game[0] * place.game[3] - place.game[1] * place.game[2]).abs().sqrt();
                let one = [serde_json::json!({"pick": [q[0], q[1]]})];
                let shown;
                let game = match &place.camera3d {
                    None => game.as_ref(),
                    Some(c) => {
                        shown = HostedView { view: Arc::new(with_camera3d(&game.view, Some(c))), ..game.as_ref().clone() };
                        &shown
                    }
                };
                pick_hosted_in(textures, game, id, scale * k, &one, place.view3d).get("pick").cloned().unwrap_or(Value::Null)
            }
            _ => Value::from(Vec::<String>::new()),
        };
        out.insert(pick_tag(e), ids);
    }
    Value::Object(out)
}

/// Answer picks (points in the hosted game's own canvas) against a hosted
/// game's view, with its own assets: for the game's own `pick` effects, and
/// for picks through a viewport.
pub fn pick_hosted(textures: &mut dyn Textures, game: &HostedView, id: &str, scale: f32, picks: &[Value]) -> Value {
    pick_hosted_in(textures, game, id, scale, picks, View3d::default())
}

/// `pick_hosted` as a viewport with `view3d` shows the game: what its
/// `cut-y` cuts away is not picked.
pub fn pick_hosted_in(textures: &mut dyn Textures, game: &HostedView, id: &str, scale: f32, picks: &[Value], view3d: View3d) -> Value {
    let mut b = Builder::new(textures);
    b.scale = scale;
    b.scope = scope_prefix(id);
    b.record_ids();
    for cmd in game.view.iter() {
        let _ = b.command(cmd);
    }
    view3d.apply(&mut b.scene);
    for scene in &mut b.clipped {
        view3d.apply(scene);
    }
    let shapes = b.take_ids(game.size);
    let (loads, points): (Vec<Value>, Vec<Value>) = picks.iter().cloned().partition(is_preload_ask);
    // Its questions about its own meshes (a VRM's file, a model's clips) and
    // particle systems.
    let (asks, points): (Vec<Value>, Vec<Value>) = points.into_iter().partition(|e| is_mesh_ask(e) || is_particle_ask(e));
    let mut out = answer_picks(&shapes, &points);
    for e in &loads {
        out[pick_tag(e)] = preload_answer(textures, e, &scope_prefix(id));
    }
    for e in &asks {
        out[pick_tag(e)] = own_answer(textures, e, id);
    }
    out
}

/// A `{"pick" "particles" "tag" t "particles" name ...}` effect: not a
/// point to pick but a question about a particle system (`host-particles`).
pub fn is_particle_ask(e: &Value) -> bool {
    e.get("pick").and_then(Value::as_str) == Some("particles")
}

/// A `{"pick" "mesh" "mesh" name "tag" t}` effect: a question about a 3D
/// mesh, its animation clips and bounds (`Textures::mesh_info`).
pub fn is_mesh_ask(e: &Value) -> bool {
    e.get("pick").and_then(Value::as_str) == Some("mesh")
}

/// A `{"pick" "preload" "meshes" [...] "images" [...] "tag" t}` effect: load
/// these before the view draws them (`Textures::preload`).
pub fn is_preload_ask(e: &Value) -> bool {
    e.get("pick").and_then(Value::as_str) == Some("preload")
}

/// What a `preload` pick wants loaded, by the names draws use.
#[derive(Debug, Default)]
pub struct PreloadAsk {
    pub meshes: Vec<String>,
    pub images: Vec<String>,
    /// Whether the images are drawn smoothly (`filter`); None: as the
    /// game's config says.
    pub linear: Option<bool>,
}

/// How far a `preload` is: `done` of `total` are loaded or have failed.
#[derive(Debug, Default)]
pub struct PreloadState {
    pub done: usize,
    pub total: usize,
    /// The names that can't be loaded, and why.
    pub failed: Vec<(String, String)>,
}

/// Why an image could not be preloaded (the details are on the console).
pub fn no_image(name: &str) -> String {
    format!("no image assets/{}.png, or it can't be read", unscope(name).map_or(name, |(_, bare)| bare))
}

fn preload_ask(e: &Value, scope: &str) -> Result<PreloadAsk, String> {
    let names = |key: &str| -> Result<Vec<String>, String> {
        let wrong = || format!("pick preload: {key} wants a list of names");
        match e.get(key) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(a)) => a.iter().map(|n| n.as_str().map(|n| format!("{scope}{n}")).ok_or_else(wrong)).collect(),
            Some(_) => Err(wrong()),
        }
    };
    let linear = match e.get("filter").map(|f| f.as_str()) {
        None => None,
        Some(Some("linear")) => Some(true),
        Some(Some("nearest")) => Some(false),
        Some(_) => return Err("pick preload: filter is linear or nearest".into()),
    };
    Ok(PreloadAsk { meshes: names("meshes")?, images: names("images")?, linear })
}

/// The answer to a `preload` pick, for the game whose names have the prefix
/// `scope`: `{"ready" "done" "total" "failed"}`, or `{"error" why}`.
fn preload_answer(textures: &mut dyn Textures, e: &Value, scope: &str) -> Value {
    match preload_ask(e, scope) {
        Ok(ask) => {
            let s = textures.preload(&ask);
            let failed: serde_json::Map<String, Value> =
                s.failed.into_iter().map(|(n, why)| (n[scope.len()..].to_string(), Value::String(why))).collect();
            serde_json::json!({"ready": s.done == s.total, "done": s.done, "total": s.total, "failed": failed})
        }
        Err(why) => serde_json::json!({"error": why}),
    }
}

/// The answer to a mesh question, or `{"error" why}` (also while the file
/// is still loading in the browser: ask again). `"id:name"` names hosted
/// game id's mesh, as `host-asset` does (the editor asks about the edited
/// game's meshes that way): it becomes the scoped name the textures know,
/// exactly as a particle question's name does.
pub(super) fn mesh_answer(textures: &mut dyn Textures, e: &Value, hosted: &Hosted) -> Value {
    let mut ask = e.clone();
    if let Some(name) = ask.get("mesh").and_then(Value::as_str).map(str::to_string)
        && let Some((id, bare)) = name.split_once(':')
        && hosted.contains_key(id) {
        ask["mesh"] = Value::String(format!("{}{bare}", scope_prefix(id)));
    }
    let r = match ask.get("mesh").and_then(Value::as_str) {
        Some(_) => textures.mesh_info(&ask),
        None => Err("pick mesh needs mesh: name".into()),
    };
    r.unwrap_or_else(|why| serde_json::json!({"error": why}))
}

/// The answer to hosted game `id`'s question about a mesh or particle
/// system of its own: asked by its scoped name. It hosts no games, so a
/// `:` in the name is part of it.
fn own_answer(textures: &mut dyn Textures, e: &Value, id: &str) -> Value {
    let mut ask = e.clone();
    let key = if is_mesh_ask(e) { "mesh" } else { "particles" };
    let scope = |name: &mut Value| {
        if let Some(n) = name.as_str() {
            *name = Value::String(format!("{}{n}", scope_prefix(id)));
        }
    };
    ask.get_mut(key).map(scope);
    // A `retarget` names the mesh that has the clips.
    ask.get_mut("retarget").and_then(|r| r.get_mut("mesh")).map(scope);
    let none = Hosted::default();
    if key == "mesh" { mesh_answer(textures, &ask, &none) } else { particle_answer(textures, &ask, &none) }
}

/// The answer to a particle question: `Textures::particle_info` for the
/// command it carries (`"id:name"` names hosted game id's system, as
/// `host-asset` does), or `{"error" why}`.
pub(super) fn particle_answer(textures: &mut dyn Textures, e: &Value, hosted: &Hosted) -> Value {
    let mut cmd = e.clone();
    if let Some(o) = cmd.as_object_mut() {
        for k in ["pick", "tag", "times"] {
            o.remove(k);
        }
    }
    let name = cmd.get("particles").and_then(Value::as_str).unwrap_or("").to_string();
    if let Some((id, bare)) = name.split_once(':')
        && hosted.contains_key(id) {
        cmd["particles"] = Value::String(format!("{}{bare}", scope_prefix(id)));
    }
    let times: Vec<f64> = e.get("times").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).take(256).collect()).unwrap_or_default();
    match textures.particle_info(&cmd, &times) {
        Ok(v) => v,
        Err(why) => serde_json::json!({"error": why}),
    }
}

/// `Textures::particle_info` from a particle library: its counts, and on
/// the desktop what one evaluation at the command's t costs.
pub fn particle_info_with(lib: &gay_particles::Library, cmd: &Value, times: &[f64]) -> Result<Value, String> {
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut, reason = "the browser's wasm has no clock, so adds nothing to it"))]
    let mut v = lib.info(cmd, times)?;
    // Timed where there is a clock (not in the browser's wasm).
    #[cfg(not(target_arch = "wasm32"))]
    {
        let start = std::time::Instant::now();
        let mut n = 0u32;
        while n < 50 && (n == 0 || start.elapsed().as_secs_f64() < 0.002) {
            lib.expand(cmd, 1.0)?;
            n += 1;
        }
        v["ms"] = serde_json::json!(start.elapsed().as_secs_f64() * 1000.0 / f64::from(n));
    }
    Ok(v)
}

/// Textures that know only particle systems: for answering particle
/// questions (`host-particles`) without a renderer (the editor's `--cmd`
/// runs before its first shot).
pub struct ParticlesOnly(pub gay_particles::Library);

impl Textures for ParticlesOnly {
    fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
        None
    }

    fn particle_info(&mut self, cmd: &Value, times: &[f64]) -> Result<Value, String> {
        let mut v = particle_info_with(&self.0, cmd, times)?;
        v["gpu-used"] = Value::Bool(false);
        Ok(v)
    }
}

/// Is this effect a `pick` (answered by the engine in the next input)?
pub fn is_pick(e: &Value) -> bool {
    // A sound's "pick" list is fx's to choose from (00-core.ys); one that
    // got past it is a sound, not a picking request.
    e.get("pick").is_some() && e.get("sound").is_none()
}
