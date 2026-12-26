//! Many copies of one image in one command: `sprites` at given places and
//! `riders` moving along paths.

use super::kept::RidersLists;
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
    looks: Vec<(Box<str>, Look)>,
    regions: HashMap<Box<str>, usize>,
    last: usize,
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
        self.region_named(b, r)
    }

    fn region_named(&mut self, b: &mut Builder, r: &str) -> Result<Look, String> {
        if let Some((_, look)) = self.looks.get(self.last).filter(|l| *l.0 == *r) {
            return Ok(*look);
        }
        self.last = match self.regions.get(r) {
            Some(&i) => i,
            None => {
                let look = self.look(b.textures.region(&self.sheet, r).map_err(|e| format!("{} {}: {e}", self.what, self.name))?);
                self.regions.insert(r.into(), self.looks.len());
                self.looks.push((r.into(), look));
                self.looks.len() - 1
            }
        };
        Ok(self.looks[self.last].1)
    }

    fn look(&self, r: Region) -> Look {
        let [_, _, w, h] = r.rect;
        Look { size: [w, h], uv: region_uvs(r.rect, self.size, self.flip[0], self.flip[1]), pivot: self.pivot.or(r.pivot) }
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
            looks: Vec::new(),
            last: 0,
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
        // Out of the way while the regions are looked up. An error drops
        // them, so the next frame reads the lists again.
        let mut kept = std::mem::take(&mut self.kept);
        let mut looks = Vec::new();
        for k in 0..n {
            let on = kept.riders();
            let each = |lists: &Option<Vec<N>>| lists.as_ref().map(|l| l[k]);
            on.read(k, RidersLists { riders: riders[k], path: paths[k], regions: each(&regions), colors: each(&colors) }, turn)?;
            if on.riders.is_empty() {
                continue;
            }
            let speed = speeds.as_ref().map_or(Ok(speed), |s| number(s[k], "speeds"))?;
            looks.clear();
            for name in &on.names {
                looks.push(copies.region_named(self, name)?);
            }
            for r in &on.riders {
                if now < r.start {
                    continue;
                }
                let look = looks.get(r.name as usize).unwrap_or(&copies.shared);
                let ([x, y], along) = on.path.point(((now - r.start) * speed).min(r.stop).min(on.path.len).max(0.0));
                let [w, h] = size.unwrap_or(look.size);
                let pivot = look.pivot.or(Some([0.5, 0.5]));
                let pts = sprite_corners([x, y, w, h], pivot, copies.flip[0], copies.flip[1], if turn { rot + along } else { rot });
                push_quad(&mut copies.verts, self.xf, pts, look.uv, r.color.unwrap_or(color));
            }
        }
        self.kept = kept;
        self.draw_copies(copies);
        Ok(())
    }
}
