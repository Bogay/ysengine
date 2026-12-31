//! What a view's long lists were read as, kept from one frame to the next: a
//! game that hands over the same list again (belts, walls, items riding
//! along) has it read once, not in each frame.

use super::*;
use crate::mesh::{self, Mat4};
use std::any::Any;
use std::rc::Rc;

/// A list that was read: where it is, and a hold on it. While it is held it
/// can't change (a change to a shared list makes a new one), and nothing
/// else can come to be at the same place.
struct Held(usize, #[expect(dead_code, reason = "held, not read")] Rc<dyn Any>);

impl Held {
    fn new<'v, N: Node<'v>>(list: N) -> Option<Held> {
        Some(Held(list.address()?, list.hold()?))
    }

    fn is<'v, N: Node<'v>>(held: &Option<Held>, list: N) -> bool {
        held.as_ref().is_some_and(|h| list.address() == Some(h.0))
    }

    /// The same for a list that may be missing: missing both times will do.
    fn is_opt<'v, N: Node<'v>>(held: &Option<Held>, list: Option<N>) -> bool {
        match list {
            None => held.is_none(),
            Some(l) => Held::is(held, l),
        }
    }
}

/// The lists read for the last frame, by their turn in it: a view's commands
/// seldom change places, so the turn finds the entry without a search.
#[derive(Default)]
pub struct KeptLists {
    riders: Vec<KeptRiders>,
    next_riders: usize,
    rects: Vec<KeptRects>,
    next_rects: usize,
    meshes: Vec<KeptMeshes>,
    next_meshes: usize,
    /// Empty lists for the next scenes' draws, the longest last: filling a new one
    /// copies its thousands of draws each time it grows.
    draws: Vec<Vec<Draw3d>>,
}

impl KeptLists {
    /// End a frame: what it did not ask for goes, and the turns start again.
    pub fn end_frame(&mut self) {
        self.riders.truncate(self.next_riders);
        self.rects.truncate(self.next_rects);
        self.meshes.truncate(self.next_meshes);
        (self.next_riders, self.next_rects, self.next_meshes) = (0, 0, 0);
        // More than this frame had scenes for.
        self.draws.clear();
    }

    /// Take back the draws of scenes that are drawn.
    pub fn take_back(&mut self, scenes: impl IntoIterator<Item = Scene3d>) {
        for mut draws in scenes.into_iter().map(|s| s.draws) {
            if draws.capacity() > 0 && draws.capacity() <= draws.len().max(256) * 4 {
                draws.clear();
                self.draws.push(draws);
            }
        }
        self.draws.sort_by_key(Vec::capacity);
    }

    /// An empty list for a new scene's draws.
    pub(super) fn spare_draws(&mut self) -> Vec<Draw3d> {
        self.draws.pop().unwrap_or_default()
    }

    /// The next path's entry in a `riders` command.
    pub(super) fn riders(&mut self) -> &mut KeptRiders {
        let i = self.next_riders;
        self.next_riders += 1;
        if i == self.riders.len() {
            self.riders.push(KeptRiders::default());
        }
        &mut self.riders[i]
    }

    /// The next `rects` command's entry.
    pub(super) fn rects(&mut self) -> &mut KeptRects {
        let i = self.next_rects;
        self.next_rects += 1;
        if i == self.rects.len() {
            self.rects.push(KeptRects::default());
        }
        &mut self.rects[i]
    }

    /// The next `meshes` command's entry.
    pub(super) fn meshes(&mut self) -> &mut KeptMeshes {
        let i = self.next_meshes;
        self.next_meshes += 1;
        if i == self.meshes.len() {
            self.meshes.push(KeptMeshes::default());
        }
        &mut self.meshes[i]
    }
}

/// One path of a `riders` command and those on it.
#[derive(Default)]
pub(super) struct KeptRiders {
    from: [Option<Held>; 4],
    turns: bool,
    pub riders: Vec<Rider>,
    /// The names in the path's `regions` list, each once.
    pub names: Vec<Box<str>>,
    pub path: Path,
}

pub(super) struct Rider {
    pub start: f64,
    pub stop: f64,
    /// Its place in `names`, when the path has regions.
    pub name: u32,
    /// Its own colour, when the path has colours.
    pub color: Option<[f32; 4]>,
}

/// One path's lists in a `riders` command: the riders, the path, and their
/// regions and colours when given.
#[derive(Clone, Copy)]
pub(super) struct RidersLists<N> {
    pub riders: N,
    pub path: N,
    pub regions: Option<N>,
    pub colors: Option<N>,
}

impl KeptRiders {
    /// Read path `k`'s lists, unless they are the ones read last.
    pub fn read<'v, N: Node<'v>>(&mut self, k: usize, l: RidersLists<N>, turns: bool) -> Result<(), String> {
        let [riders, path, regions, colors] = &self.from;
        let same = Held::is(riders, l.riders) && Held::is(path, l.path) && Held::is_opt(regions, l.regions) && Held::is_opt(colors, l.colors);
        if same && self.turns == turns {
            return Ok(());
        }
        // An entry that fails half way holds nothing, so it is read again.
        self.from = Default::default();
        let bad = || format!("riders on path {k}: needs a flat list of numbers, a start and a stop for each");
        let (Some(len), Some(mut nums)) = (l.riders.len(), l.riders.items()) else { return Err(bad()) };
        if len % 2 != 0 {
            return Err(bad());
        }
        self.riders.clear();
        self.names.clear();
        if len == 0 {
            // Nobody on this path: its other lists don't matter.
            return Ok(());
        }
        self.path.read(l.path, turns)?;
        let mut colors = each_rider(l.colors, "colors", k, len / 2)?;
        let mut regions = each_rider(l.regions, "regions", k, len / 2)?;
        let mut last = LastColor::default();
        while let (Some(start), Some(stop)) = (nums.next(), nums.next()) {
            let (Some(start), Some(stop)) = (start.as_f64(), stop.as_f64()) else { return Err(bad()) };
            let color = match colors.as_mut().and_then(Iterator::next) {
                Some(c) => Some(last.parse(c).ok_or_else(|| format!("riders: bad color {}", c.to_json()))?),
                None => None,
            };
            let name = match regions.as_mut().and_then(Iterator::next) {
                Some(r) => {
                    let r = r.as_str().ok_or_else(|| format!("riders: region {} is not a name", r.to_json()))?;
                    self.names.iter().position(|n| **n == *r).unwrap_or_else(|| {
                        self.names.push(r.into());
                        self.names.len() - 1
                    })
                }
                None => 0,
            };
            self.riders.push(Rider { start, stop, name: name as u32, color });
        }
        self.turns = turns;
        self.from = [Held::new(l.riders), Held::new(l.path), l.regions.and_then(Held::new), l.colors.and_then(Held::new)];
        // A list that can't be held must not pass for a missing one.
        if (l.regions.is_some() && self.from[2].is_none()) || (l.colors.is_some() && self.from[3].is_none()) {
            self.from[0] = None;
        }
        Ok(())
    }
}

/// The entries of one path's list in `colors` or `regions`, one per rider.
fn each_rider<'v, N: Node<'v>>(list: Option<N>, key: &str, path: usize, n: usize) -> Result<Option<N::Items>, String> {
    let Some(v) = list else { return Ok(None) };
    match (v.len(), v.items()) {
        (Some(len), Some(items)) if len == n => Ok(Some(items)),
        (Some(len), _) => Err(format!("riders on path {path}: {n} riders but {len} {key}")),
        _ => Err(format!("riders {key} needs a list for each path")),
    }
}

/// One path of a `riders` command, measured: each straight part's start
/// along the path, first point, direction (a unit vector) and turn.
#[derive(Default)]
pub(super) struct Path {
    parts: Vec<(f64, [f32; 2], [f32; 2], f32)>,
    pub len: f64,
}

impl Path {
    /// Measure `path` here in place of the last one. The turns cost an
    /// arctangent each, so they are 0 unless asked for.
    pub fn read<'v, N: Node<'v>>(&mut self, path: N, turns: bool) -> Result<(), String> {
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
    pub fn point(&self, at: f64) -> ([f32; 2], f32) {
        let (from, [x, y], [dx, dy], turn) = self.parts[self.parts.iter().rposition(|p| p.0 <= at).unwrap_or(0)];
        let d = (at - from) as f32;
        ([x + dx * d, y + dy * d], turn)
    }
}

/// A `rects` command's lists.
#[derive(Default)]
pub(super) struct KeptRects {
    from: [Option<Held>; 2],
    pub nums: Vec<f32>,
    pub colors: Option<Vec<[f32; 4]>>,
}

impl KeptRects {
    /// Read the lists of `cmd`, unless they are the ones read last.
    pub fn read<'v, N: Node<'v>>(&mut self, cmd: N, list: N) -> Result<(), String> {
        let colors = cmd.get("colors").filter(|c| !c.is_null());
        if Held::is(&self.from[0], list) && Held::is_opt(&self.from[1], colors) {
            return Ok(());
        }
        self.from = Default::default();
        self.colors = batch_colors(cmd, "rects")?;
        self.nums = batch_nums(list, 4, "rects")?;
        self.from = [Held::new(list), colors.and_then(Held::new)];
        // A list that can't be held must not pass for a missing one.
        if colors.is_some() && self.from[1].is_none() {
            self.from[0] = None;
        }
        Ok(())
    }
}

/// A `meshes` command's lists, as what they put in the world.
#[derive(Default)]
pub(super) struct KeptMeshes {
    /// The positions, `rots`, `scales` and `colors`.
    from: [Option<Held>; 4],
    /// The command's own `rot` and `scale`, and its 3D group's matrix.
    placed: Option<(Mat4, [f32; 3], Option<Mat4>)>,
    /// Each item's model matrix, its group's included.
    pub models: Vec<Mat4>,
    pub colors: Option<Vec<[f32; 4]>>,
}

impl KeptMeshes {
    /// Read the lists of `cmd` in a 3D group at `group`, unless they are the ones read
    /// last and stand where they stood.
    pub fn read<'v, N: Node<'v>>(&mut self, cmd: N, list: N, group: Option<Mat4>) -> Result<(), String> {
        let given = |k: &str| cmd.get(k).filter(|v| !v.is_null());
        let rot = given("rot").map_or(Ok(mesh::IDENTITY), |r| mesh::parse_rot(r, "meshes"))?;
        let scale = given("scale").map_or(Ok([1.0; 3]), |s| mesh::parse_scale(s, "meshes"))?;
        let placed = Some((rot, scale, group));
        let lists = [Some(list), given("rots"), given("scales"), given("colors")];
        if self.from[0].is_some() && self.placed == placed && self.from.iter().zip(lists).all(|(held, l)| Held::is_opt(held, l)) {
            return Ok(());
        }
        self.from = Default::default();
        let at = batch_nums(list, 3, "meshes")?;
        let n = at.len() / 3;
        let rots = batch_spread(cmd, "rots", n, &[1, 3, 4], "meshes")?;
        let scales = batch_spread(cmd, "scales", n, &[1, 3], "meshes")?;
        self.colors = batch_colors(cmd, "meshes")?;
        self.models.clear();
        self.models.extend(at.as_chunks::<3>().0.iter().enumerate().map(|(i, p)| {
            let turn = rots.as_ref().map(|(r, per)| match r[i * per..(i + 1) * per] {
                [y] => mesh::euler_matrix([0.0, y, 0.0]),
                [x, y, z] => mesh::euler_matrix([x, y, z]),
                ref q => mesh::quat_matrix([q[0], q[1], q[2], q[3]]),
            });
            let size = match &scales {
                None => scale,
                Some((v, 1)) => [v[i]; 3],
                Some((v, _)) => [v[3 * i], v[3 * i + 1], v[3 * i + 2]],
            };
            let model = mesh::compose(*p, turn.as_ref().unwrap_or(&rot), size);
            group.map_or(model, |g| mesh::mul(&g, &model))
        }));
        // A list that can't be held must not pass for a missing one.
        let held = lists.map(|l| l.and_then(Held::new));
        if held.iter().zip(lists).all(|(h, l)| h.is_some() == l.is_some()) {
            (self.from, self.placed) = (held, placed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spare_draws_go_when_no_scene_takes_them() {
        let mut kept = KeptLists::default();
        let scene = |draws| Scene3d { draws, ..Default::default() };
        // Two scenes, then one, then none.
        kept.take_back([scene(Vec::with_capacity(900)), scene(Vec::with_capacity(1000))]);
        let one = kept.spare_draws();
        assert!(one.is_empty() && one.capacity() >= 1000);
        kept.end_frame();
        kept.take_back([scene(one)]);
        assert_eq!(kept.draws.len(), 1);
        kept.end_frame();
        assert!(kept.draws.is_empty());
        // One that is far too long for what it held.
        kept.take_back([scene(Vec::with_capacity(5000))]);
        assert!(kept.draws.is_empty());
    }
}
