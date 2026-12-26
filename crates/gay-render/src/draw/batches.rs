//! Many copies of one image in one command: `sprites` at given places and
//! `riders` moving along paths.

use super::*;

/// What the copies in a `sprites` or `riders` command share.
struct Copies<'v> {
    what: &'static str,
    name: &'v str,
    sheet: String,
    texture: u32,
    size: [f32; 2],
    linear: bool,
    flip: [bool; 2],
    pivot: Option<[f32; 2]>,
    /// Regions looked up so far, and the last one: copies next to each other
    /// often show the same.
    regions: HashMap<&'v str, Look>,
    last: Option<(&'v str, Look)>,
    /// What a copy without a region of its own shows.
    shared: Look,
    /// The quads so far. They go to the frame together, since finding their
    /// batch costs more than a quad.
    verts: Vec<Vertex>,
}

/// The part of the image a copy shows.
#[derive(Clone, Copy)]
struct Look {
    size: [f32; 2],
    uv: [[f32; 2]; 4],
    pivot: Option<[f32; 2]>,
}

impl<'v> Copies<'v> {
    fn region_of<N: Node<'v>>(&mut self, b: &mut Builder, r: N) -> Result<Look, String> {
        let (what, name) = (self.what, self.name);
        let Some(r) = r.as_str() else { return Err(format!("{what} {name}: region {} is not a name", r.to_json())) };
        if let Some((_, look)) = self.last.filter(|l| l.0 == r) {
            return Ok(look);
        }
        let look = match self.regions.get(r) {
            Some(&look) => look,
            None => self.look(b.textures.region(&self.sheet, r).map_err(|e| format!("{what} {name}: {e}"))?),
        };
        self.regions.insert(r, look);
        self.last = Some((r, look));
        Ok(look)
    }

    fn look(&self, r: Region) -> Look {
        let [_, _, w, h] = r.rect;
        Look { size: [w, h], uv: region_uvs(r.rect, self.size, self.flip[0], self.flip[1]), pivot: self.pivot.or(r.pivot) }
    }
}

/// One path of a `riders` command, measured: each straight part's start
/// along the path, first point, direction (a unit vector) and turn.
#[derive(Default)]
struct Path {
    parts: Vec<(f64, [f32; 2], [f32; 2], f32)>,
    len: f64,
}

impl Path {
    /// Measure `path` here in place of the last one. The turns cost an
    /// arctangent each, so they are 0 unless asked for.
    fn read<'v, N: Node<'v>>(&mut self, path: N, turns: bool) -> Result<(), String> {
        let pts = line_points(path, "riders path")?;
        if pts.len() < 2 {
            return Err(format!("a riders path needs two points or more, got {}", pts.len()));
        }
        self.parts.clear();
        self.len = 0.0;
        for w in pts.windows(2) {
            let (dx, dy) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
            let d = (dx * dx + dy * dy).sqrt();
            if d > 0.0 {
                self.parts.push((self.len, w[0], [dx / d, dy / d], if turns { dy.atan2(dx) } else { 0.0 }));
                self.len += d as f64;
            }
        }
        if self.parts.is_empty() {
            // Every point the same: all stand there.
            self.parts.push((0.0, pts[0], [0.0, 0.0], 0.0));
        }
        Ok(())
    }

    /// The point `at` along the path and the turn there.
    fn point(&self, at: f64) -> ([f32; 2], f32) {
        let (from, [x, y], [dx, dy], turn) = self.parts[self.parts.iter().rposition(|p| p.0 <= at).unwrap_or(0)];
        let d = (at - from) as f32;
        ([x + dx * d, y + dy * d], turn)
    }
}

/// A list under `key` with one entry for each of `n` paths, or None.
fn each_path<'v, N: Node<'v>>(cmd: N, key: &str, n: usize) -> Result<Option<Vec<N>>, String> {
    let Some(v) = cmd.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    let items: Vec<N> = v.items().ok_or_else(|| format!("riders {key} needs a list with one entry per path"))?.collect();
    match items.len() == n {
        true => Ok(Some(items)),
        false => Err(format!("riders: {n} lists of riders but {} {key}", items.len())),
    }
}

/// The entries of one path's list in `colors` or `regions`, one per rider.
fn each_rider<'v, N: Node<'v>>(lists: &Option<Vec<N>>, key: &str, path: usize, n: usize) -> Result<Option<N::Items>, String> {
    let Some(v) = lists.as_ref().map(|l| l[path]) else { return Ok(None) };
    match (v.len(), v.items()) {
        (Some(len), Some(items)) if len == n => Ok(Some(items)),
        (Some(len), _) => Err(format!("riders on path {path}: {n} riders but {len} {key}")),
        _ => Err(format!("riders {key} needs a list for each path")),
    }
}

impl Builder<'_> {
    fn copies<'v, N: Node<'v>>(&mut self, cmd: N, what: &'static str) -> Result<Copies<'v>, String> {
        let Some(name) = cmd.get("sprite").and_then(N::as_str) else { return Err(format!("{what} needs sprite: name")) };
        let linear = self.filter(cmd, what)?;
        let sheet = self.sc(name).into_owned();
        let Some((texture, w, h)) = self.image(&sheet) else {
            return Err(format!("no sprite {}", asset_file(name, "png")));
        };
        let flip = |k: &str| cmd.get(k).and_then(N::as_bool).unwrap_or(false);
        let pivot = match cmd.get("pivot").filter(|p| !p.is_null()) {
            Some(p) => Some(fixed(Some(p)).ok_or_else(|| format!("{what} pivot needs [px py]"))?),
            None => None,
        };
        let mut c = Copies {
            what,
            name,
            sheet,
            texture,
            size: [w, h],
            linear,
            flip: [flip("flip-x"), flip("flip-y")],
            pivot,
            regions: HashMap::new(),
            last: None,
            shared: Look { size: [w, h], uv: Default::default(), pivot },
            verts: std::mem::take(&mut self.scratch),
        };
        if let Some(r) = cmd.get("region").filter(|v| !v.is_null()) {
            c.shared = c.region_of(self, r)?;
        } else {
            c.shared = c.look(Region { rect: [0.0, 0.0, w, h], pivot: None, slice: None });
        }
        Ok(c)
    }

    fn draw_copies(&mut self, mut c: Copies) {
        if !c.verts.is_empty() {
            self.out_filtered(c.texture, c.linear).extend_from_slice(&c.verts);
            c.verts.clear();
        }
        self.scratch = c.verts;
    }

    /// `{sprites: [x y w h ...], sprite: name}`: many copies of one image in
    /// one command, each placed like a plain `sprite` (no fit, slice or
    /// repeat), with its own `rots`, `regions` and `colors` when given (else
    /// the command's `rot`, `region` and `color`). `pivot`, `flip-x`,
    /// `flip-y` and `filter` are shared.
    pub(super) fn sprites<'v, N: Node<'v>>(&mut self, cmd: N, list: N, color: [f32; 4], rot: f32) -> Result<(), String> {
        let a = batch_nums(list, 4, "sprites")?;
        let n = a.len() / 4;
        let mut copies = self.copies(cmd, "sprites")?;
        let colors = batch_colors(cmd, "sprites")?;
        let rots = batch_rots(cmd, n, "sprites")?;
        let each: Option<Vec<N>> = match cmd.get("regions").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => {
                let (Some(len), Some(items)) = (v.len(), v.items()) else { return Err("sprites: regions needs a list".into()) };
                if len != n {
                    return Err(format!("sprites: {n} items but {len} regions"));
                }
                Some(items.collect())
            }
        };
        copies.verts.reserve(n * 6);
        for (i, q) in a.as_chunks::<4>().0.iter().enumerate() {
            let look = match &each {
                Some(rs) => copies.region_of(self, rs[i])?,
                None => copies.shared,
            };
            let pts = sprite_corners(*q, look.pivot, copies.flip[0], copies.flip[1], rots.as_ref().map_or(rot, |r| r[i]));
            push_quad(&mut copies.verts, self.xf, pts, look.uv, colors.as_ref().map_or(color, |cs| cs[i]));
        }
        self.draw_copies(copies);
        Ok(())
    }

    /// `{riders: [[start stop ...] ...], paths: [[x y ...] ...], now: t,
    /// sprite: name}`: copies of one image moving along paths, a list of
    /// riders for each path. At `now` a rider's middle is `(now - start) *
    /// speed` along its path, no farther than its stop or the path's end; it
    /// isn't there before its start. So only `now` changes while they move,
    /// and a game hands over the same lists until something else does.
    /// `colors` and `regions` are lists shaped like `riders`, `speeds` has
    /// one for each path, and `turn: true` faces them along the path.
    pub(super) fn riders<'v, N: Node<'v>>(&mut self, cmd: N, list: N, color: [f32; 4], rot: f32) -> Result<(), String> {
        let riders: Vec<N> = list.items().ok_or("riders needs a list of [start stop ...] for each path")?.collect();
        let n = riders.len();
        let paths = each_path(cmd, "paths", n)?.ok_or("riders needs paths: [[x y x y ...] ...]")?;
        let number = |v: N, key: &str| v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("riders {key} needs a number, not {}", v.to_json()));
        let now = number(cmd.get("now").filter(|v| !v.is_null()).ok_or("riders needs now: the clock their starts count by")?, "now")?;
        let speed = cmd.get("speed").filter(|v| !v.is_null()).map_or(Ok(1.0), |v| number(v, "speed"))?;
        let (speeds, colors, regions) = (each_path(cmd, "speeds", n)?, each_path(cmd, "colors", n)?, each_path(cmd, "regions", n)?);
        let size = match cmd.get("size").filter(|s| !s.is_null()) {
            None => None,
            Some(s) => Some(fixed(Some(s)).or(s.as_f64().map(|k| [k as f32; 2])).ok_or_else(|| format!("riders size needs a number or [w h], not {}", s.to_json()))?),
        };
        let turn = cmd.get("turn").and_then(N::as_bool).unwrap_or(false);
        let mut copies = self.copies(cmd, "riders")?;
        copies.verts.reserve(riders.iter().filter_map(|r| N::len(*r)).sum::<usize>() * 3);
        let (mut path, mut last) = (Path::default(), LastColor::default());
        for (k, nums) in riders.into_iter().enumerate() {
            let bad = || format!("riders on path {k}: needs a flat list of numbers, a start and a stop for each");
            let (Some(len), Some(mut nums)) = (nums.len(), nums.items()) else { return Err(bad()) };
            if len % 2 != 0 {
                return Err(bad());
            }
            if len == 0 {
                continue;
            }
            path.read(paths[k], turn)?;
            let speed = speeds.as_ref().map_or(Ok(speed), |s| number(s[k], "speeds"))?;
            let mut colors = each_rider(&colors, "colors", k, len / 2)?;
            let mut regions = each_rider(&regions, "regions", k, len / 2)?;
            while let (Some(start), Some(stop)) = (nums.next(), nums.next()) {
                let (Some(start), Some(stop)) = (start.as_f64(), stop.as_f64()) else { return Err(bad()) };
                let color = match colors.as_mut().and_then(Iterator::next) {
                    Some(c) => last.parse(c).ok_or_else(|| format!("riders: bad color {}", c.to_json()))?,
                    None => color,
                };
                let look = match regions.as_mut().and_then(Iterator::next) {
                    Some(r) => copies.region_of(self, r)?,
                    None => copies.shared,
                };
                if now < start {
                    continue;
                }
                let ([x, y], along) = path.point(((now - start) * speed).min(stop).min(path.len).max(0.0));
                let [w, h] = size.unwrap_or(look.size);
                let pivot = look.pivot.or(Some([0.5, 0.5]));
                let pts = sprite_corners([x, y, w, h], pivot, copies.flip[0], copies.flip[1], if turn { rot + along } else { rot });
                push_quad(&mut copies.verts, self.xf, pts, look.uv, color);
            }
        }
        self.draw_copies(copies);
        Ok(())
    }
}
