//! What a `viewport` shows of a hosted game's view: a picture between its last
//! two updates (`between`), without its overlay (`hud: false`), under another
//! sun (`light3d`), with commands of the host's own in its scene (`with`).

use super::*;
use std::borrow::Cow;

/// Marks where `with` commands go in a hosted game's view. The builder draws
/// `Builder::with` there, once.
pub(super) const WITH_MARK: &str = "\u{1}with";

/// A hosted game's commands as viewport command `cmd` shows them, seen by
/// `camera` when there is one (`with_camera3d`), and the host's own commands
/// for the marked place among them.
pub(super) fn shown_view<'v, N: Node<'v>>(game: &HostedView, cmd: N, camera: Option<&Value>) -> Result<(Vec<Value>, Vec<Value>), String> {
    let given = |k: &str| cmd.get(k).filter(|v| !v.is_null());
    let between = match given("between") {
        None => 1.0,
        Some(v) => v.as_f64().filter(|k| k.is_finite()).ok_or_else(|| format!("viewport between needs a number from 0 to 1, not {}", v.to_json()))?,
    };
    let hud = match given("hud") {
        None => true,
        Some(v) => v.as_bool().ok_or_else(|| format!("viewport hud needs true or false, not {}", v.to_json()))?,
    };
    let sun = match given("light3d") {
        None => None,
        Some(l) if l.is_map() && l.get("light3d").is_some() && l.get("pos").is_none() => Some(l.to_json()),
        Some(l) if l.is_list() => Some(serde_json::json!({"light3d": l.to_json()})),
        Some(l) => return Err(format!("viewport light3d needs a sun (a light3d command without pos, or its direction [x y z]), not {}", l.to_json())),
    };
    let with = match given("with") {
        None => Vec::new(),
        Some(w) => w.items().ok_or_else(|| format!("viewport with needs a list of commands, not {}", w.to_json()))?.map(|c| c.to_json()).collect(),
    };
    let view: Cow<[Value]> = match &game.before {
        Some(before) if between < 1.0 => Cow::Owned(mix_views(before, &game.view, between.max(0.0))),
        _ => Cow::Borrowed(&game.view),
    };
    let mut view = with_camera3d(&view, camera);
    if !hud {
        drop_overlay(&mut view);
    }
    if let Some(sun) = sun
        && !swap_sun(&mut view, &sun) {
        add_after_camera(&mut view, sun);
    }
    if !with.is_empty() {
        add_to_scene(&mut view, serde_json::json!({WITH_MARK: true}));
    }
    Ok((view, with))
}

impl<'a> Builder<'a> {
    /// Draw the host's own commands of a viewport (`with`) in the hosted
    /// game's scene, their names read as the host's.
    pub(super) fn host_commands(&mut self) -> Result<(), String> {
        let with = std::mem::take(&mut self.with);
        let scope = std::mem::take(&mut self.scope);
        let mut problem = Ok(());
        for c in &with {
            // A viewport in a viewport's scene has no place to go.
            let r = if c.get("viewport").is_some() { Err("viewport with: no viewport inside it".into()) } else { self.command(c) };
            if problem.is_ok() {
                problem = r;
            }
        }
        self.scope = scope;
        problem
    }
}

/// The commands of a group, when `c` is one drawn where it stands.
fn children(c: &mut Value) -> Option<&mut Vec<Value>> {
    pick::shown_group(c)?;
    c.get_mut("group").and_then(Value::as_array_mut)
}

/// Leave out the 2D drawn after the last 3D command. What draws nothing by
/// itself there stays: a `post`, a `canvas` and a group drawn `into` an image.
/// A view without 3D keeps everything.
fn drop_overlay(view: &mut Vec<Value>) {
    let Some(last) = view.iter().rposition(|c| holds_3d(&[c])) else { return };
    let mut at = 0;
    view.retain(|c| {
        at += 1;
        at <= last + 1 || c.get("post").is_some() || c.get("canvas").is_some() || c.get("into").is_some_and(|v| !v.is_null())
    });
    if let Some(inner) = children(&mut view[last]) {
        drop_overlay(inner);
    }
}

/// Put `sun` in the place of every sun (a `light3d` without `pos`). Whether
/// there was one.
fn swap_sun(view: &mut [Value], sun: &Value) -> bool {
    let mut any = false;
    for c in view {
        if c.get("light3d").is_some() && c.get("pos").is_none() {
            *c = sun.clone();
            any = true;
        } else if let Some(inner) = children(c) {
            any |= swap_sun(inner, sun);
        }
    }
    any
}

/// The list that holds the view's last `camera3d`, and where in it.
fn camera_list(view: &mut Vec<Value>) -> Option<(&mut Vec<Value>, usize)> {
    let at = view.iter().rposition(holds_camera)?;
    if view[at].get("camera3d").is_some() {
        return Some((view, at));
    }
    camera_list(children(&mut view[at])?)
}

fn holds_camera(c: &Value) -> bool {
    c.get("camera3d").is_some() || pick::shown_group(c).is_some_and(|g| g.iter().any(holds_camera))
}

fn add_after_camera(view: &mut Vec<Value>, c: Value) {
    match camera_list(view) {
        Some((list, at)) => list.insert(at + 1, c),
        None => view.push(c),
    }
}

/// Put `c` after the last 3D command beside the last camera, so what it draws
/// is in that camera's scene and under the overlay (at the end without 3D).
fn add_to_scene(view: &mut Vec<Value>, c: Value) {
    match camera_list(view) {
        Some((list, _)) => {
            let at = list.iter().rposition(|c| holds_3d(&[c])).map_or(list.len(), |i| i + 1);
            list.insert(at, c)
        }
        None => view.push(c),
    }
}

/// What a command draws, in the order looked for (`sprites` before the
/// `sprite` it names).
const KINDS: [&str; 24] = [
    "group", "camera3d", "light3d", "meshes", "billboards", "mesh", "billboard", "ribbon", "riders", "light2d", "canvas", "particles", "post", "sprites",
    "tilemap", "sprite", "text", "rects", "circles", "rect", "circle", "line", "poly", "polyline",
];

/// What two commands have in common when they are the same thing in two
/// views: the kind, the name of what is drawn (a mesh, an image) and the `id`.
fn likeness(c: &Value) -> (&'static str, &str, Option<&str>) {
    let kind = KINDS.into_iter().find(|k| c.get(*k).is_some()).unwrap_or("");
    let name = match kind {
        "text" => None,
        _ => [kind, "mesh", "sprite", "sheet"].iter().find_map(|k| c.get(*k).and_then(Value::as_str)),
    };
    (kind, name.unwrap_or(""), c.get("id").and_then(Value::as_str))
}

/// The view `k` (0 to 1) of the way from view `a` to the one after it, `b`.
/// Commands that are alike pair up in order and their numbers mix. The rest is
/// `a`'s until `b` itself shows: text, names, and every command whose number
/// of alike ones changes.
pub fn mix_views(a: &[Value], b: &[Value], k: f64) -> Vec<Value> {
    let mut then: HashMap<_, Vec<&Value>> = HashMap::new();
    b.iter().for_each(|c| then.entry(likeness(c)).or_default().push(c));
    let mut now: HashMap<_, usize> = HashMap::new();
    a.iter().for_each(|c| *now.entry(likeness(c)).or_default() += 1);
    let mut seen: HashMap<_, usize> = HashMap::new();
    a.iter()
        .map(|c| {
            let like = likeness(c);
            let i = seen.entry(like).or_default();
            *i += 1;
            match then.get(&like) {
                Some(to) if to.len() == now[&like] => mix_command(c, to[*i - 1], k),
                _ => c.clone(),
            }
        })
        .collect()
}

fn mix_command(a: &Value, b: &Value, k: f64) -> Value {
    let (Value::Object(from), Value::Object(to)) = (a, b) else { return a.clone() };
    // Items of a flat list of rotations: a mesh batch's have 1, 3 or 4 numbers.
    let items = from.get("meshes").and_then(Value::as_array).map(|m| m.len() / 3);
    let same_clip = from.get("anim") == to.get("anim");
    let mixed = from.iter().map(|(key, x)| {
        let v = match (key.as_str(), to.get(key)) {
            (_, None) => x.clone(),
            // A picture drawn once per game tick, and numbers that name things.
            ("draw", _) if from.contains_key("feedback") => x.clone(),
            ("tilemap" | "sheet" | "tile" | "region" | "regions" | "seed" | "size" | "text" | "id" | "into" | "lod", Some(y)) if key != "size" || from.contains_key("canvas") => {
                if x == y { y.clone() } else { x.clone() }
            }
            ("group" | "draw", Some(Value::Array(y))) if x.is_array() => Value::Array(mix_views(x.as_array().unwrap(), y, k)),
            ("time", Some(y)) => if same_clip { mix_time(x, y, k) } else { x.clone() },
            ("t", Some(y)) => mix_time(x, y, k),
            ("anim", Some(y)) => mix_clips(x, y, k),
            ("rots", Some(Value::Array(y))) if x.as_array().is_some_and(|x| x.len() == y.len()) => {
                let x = x.as_array().unwrap();
                let per = items.filter(|n| *n > 0).map_or(1, |n| (x.len() / n).max(1));
                Value::Array(x.chunks(per).zip(y.chunks(per)).flat_map(|(p, q)| mix_rot(p, q, k)).collect())
            }
            (_, Some(y)) => mix(key, x, y, k),
        };
        (key.clone(), v)
    });
    Value::Object(mixed.collect())
}

/// `a` to `b` for a value under `key`: numbers mix, also inside lists of one
/// length and maps, and anything else stays `a`.
fn mix(key: &str, a: &Value, b: &Value, k: f64) -> Value {
    match (a, b) {
        (Value::Number(_), Value::Number(_)) if key == "rot" => mix_rot(std::slice::from_ref(a), std::slice::from_ref(b), k).remove(0),
        (Value::Number(x), Value::Number(y)) => number(x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0), k, a),
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            if key == "rot" { Value::Array(mix_rot(x, y, k)) } else { Value::Array(x.iter().zip(y).map(|(x, y)| mix("", x, y, k)).collect()) }
        }
        (Value::Object(x), Value::Object(y)) => Value::Object(x.iter().map(|(n, x)| (n.clone(), y.get(n).map_or_else(|| x.clone(), |y| mix(n, x, y, k)))).collect()),
        _ => a.clone(),
    }
}

/// `x` to `y`; the value `a` itself when they are the same.
fn number(x: f64, y: f64, k: f64, a: &Value) -> Value {
    if x == y { a.clone() } else { Value::from(x + (y - x) * k) }
}

/// A clip's time. One that starts over (it falls to less than half) holds
/// until the next picture, or it would play backwards.
fn mix_time(a: &Value, b: &Value, k: f64) -> Value {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) if y >= x / 2.0 => number(x, y, k, a),
        _ => a.clone(),
    }
}

/// `anim` as a list of `[name time weight loop]`: held while its clips change.
fn mix_clips(a: &Value, b: &Value, k: f64) -> Value {
    let (Value::Array(x), Value::Array(y)) = (a, b) else { return a.clone() };
    if x.len() != y.len() || x.iter().zip(y).any(|(p, q)| p.get(0) != q.get(0)) {
        return a.clone();
    }
    let clip = |(p, q): (&Value, &Value)| match (p, q) {
        (Value::Array(p), Value::Array(q)) if p.len() == q.len() => {
            Value::Array(p.iter().zip(q).enumerate().map(|(i, (p, q))| if i == 1 { mix_time(p, q, k) } else { mix("", p, q, k) }).collect())
        }
        _ => p.clone(),
    };
    Value::Array(x.iter().zip(y).map(clip).collect())
}

/// Rotations go the short way round: angles in radians (one, or three about
/// the axes), or one quaternion [x y z w].
fn mix_rot(a: &[Value], b: &[Value], k: f64) -> Vec<Value> {
    use std::f64::consts::{PI, TAU};
    let num = |v: &Value| v.as_f64().unwrap_or(0.0);
    if a == b {
        return a.to_vec();
    }
    if a.len() == 4 && b.len() == 4 {
        let dot: f64 = a.iter().zip(b).map(|(x, y)| num(x) * num(y)).sum();
        let side = if dot < 0.0 { -1.0 } else { 1.0 };
        let q: Vec<f64> = a.iter().zip(b).map(|(x, y)| num(x) + (side * num(y) - num(x)) * k).collect();
        let len = q.iter().map(|x| x * x).sum::<f64>().sqrt();
        return if len > 1e-9 { q.iter().map(|x| Value::from(x / len)).collect() } else { a.to_vec() };
    }
    a.iter()
        .zip(b)
        .map(|(a, b)| {
            let (x, y) = (num(a), num(b));
            number(x, x + (y - x + PI).rem_euclid(TAU) - PI, k, a)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mixed(a: Value, b: Value, k: f64) -> Value {
        Value::Array(mix_views(a.as_array().unwrap(), b.as_array().unwrap(), k))
    }

    /// Numbers of the paired commands mix; text, names and choices are the
    /// earlier picture's.
    #[test]
    fn numbers_mix_and_names_hold() {
        let a = json!([
            {"rect": [0, 0, 10, 10], "color": [1, 0, 0, 1]},
            {"sprite": "hero", "x": 10, "y": 5, "region": "run-1", "flip-x": false},
            {"text": "12", "x": 0, "size": 8},
            {"tilemap": [[1, 2]], "sheet": "tiles", "x": 4},
            {"group": [{"circle": [0, 0, 4]}], "x": 100, "scale": 1},
        ]);
        let b = json!([
            {"rect": [8, 0, 10, 10], "color": [0, 0, 0, 1]},
            {"sprite": "hero", "x": 20, "y": 5, "region": "run-2", "flip-x": true},
            {"text": "13", "x": 4, "size": 16},
            {"tilemap": [[5, 2]], "sheet": "tiles", "x": 0},
            {"group": [{"circle": [4, 0, 8]}], "x": 108, "scale": 3},
        ]);
        assert_eq!(
            mixed(a.clone(), b, 0.25),
            json!([
                {"rect": [2.0, 0, 10, 10], "color": [0.75, 0, 0, 1]},
                {"sprite": "hero", "x": 12.5, "y": 5, "region": "run-1", "flip-x": false},
                {"text": "12", "x": 1.0, "size": 10.0},
                {"tilemap": [[1, 2]], "sheet": "tiles", "x": 3.0},
                {"group": [{"circle": [1.0, 0, 5.0]}], "x": 102.0, "scale": 1.5},
            ])
        );
        assert_eq!(mixed(a.clone(), a.clone(), 0.5), a);
    }

    /// Commands pair by what they draw, not by where they stand in the list;
    /// a changed number of one thing leaves that thing alone.
    #[test]
    fn pairs_by_kind_name_and_id() {
        let mesh = |n: &str, x: f64| json!({"mesh": n, "pos": [x, 0, 0]});
        let a = json!([mesh("tree", 0.0), mesh("coin", 1.0), mesh("coin", 2.0), {"mesh": "cube", "id": "b", "pos": [0, 0, 0]}]);
        let b = json!([{"mesh": "cube", "id": "new", "pos": [9, 0, 0]}, {"mesh": "cube", "id": "b", "pos": [4, 0, 0]}, mesh("coin", 2.0), mesh("tree", 10.0)]);
        let m = mixed(a, b, 0.5);
        let xs: Vec<f64> = m.as_array().unwrap().iter().map(|c| c["pos"][0].as_f64().unwrap()).collect();
        assert_eq!(xs, [5.0, 1.0, 2.0, 2.0]);
    }

    #[test]
    fn turns_go_the_short_way() {
        let at = |a: Value, b: Value| mixed(json!([{"mesh": "m", "rot": a}]), json!([{"mesh": "m", "rot": b}]), 0.5)[0]["rot"].clone();
        let near = |a: &Value, b: f64| assert!((a.as_f64().unwrap() - b).abs() < 1e-9, "{a} is not {b}");
        near(&at(json!(3.0), json!(-3.0)), std::f64::consts::PI);
        near(&at(json!([0, 0.2, 0]), json!([0, 6.2, 0]))[1], 0.2 - (std::f64::consts::TAU - 6.0) / 2.0);
        // The same quaternion with its signs turned round is no turn at all.
        near(&at(json!([0, 0, 0, 1.0]), json!([0, 0, 0, -1.0]))[3], 1.0);
        // A batch's flat list: three numbers for each of two meshes.
        let v = |r: Value| json!([{"meshes": [0, 0, 0, 1, 0, 0], "mesh": "m", "rots": r}]);
        near(&mixed(v(json!([0, 3.0, 0, 0, 1, 0])), v(json!([0, -3.0, 0, 0, 2, 0])), 0.5)[0]["rots"][1], std::f64::consts::PI);
    }

    /// A clip or an effect that starts over, and one clip that follows
    /// another, hold: they don't run backwards or play the wrong moment.
    #[test]
    fn clips_that_start_over_hold() {
        let time = |a: Value, b: Value| mixed(json!([a]), json!([b]), 0.5)[0].clone();
        let run = |t: f64| json!({"mesh": "m", "anim": "run", "time": t});
        assert_eq!(time(run(0.5), run(0.6))["time"], 0.55);
        assert_eq!(time(run(0.9), run(0.1))["time"], 0.9);
        assert_eq!(time(run(0.5), json!({"mesh": "m", "anim": "jump", "time": 0.6})), run(0.5));
        assert_eq!(time(json!({"particles": "p", "t": 2.0}), json!({"particles": "p", "t": 0.0}))["t"], 2.0);
        let blend = |n: &str, t: f64, w: f64| json!({"mesh": "m", "anim": [["walk", 1.0, 0.5], [n, t, w]]});
        assert_eq!(time(blend("run", 1.0, 1.0), blend("run", 2.0, 0.0))["anim"][1], json!(["run", 1.5, 0.5]));
        assert_eq!(time(blend("run", 1.0, 1.0), blend("hop", 2.0, 0.0)), blend("run", 1.0, 1.0));
    }

    /// The host's camera takes the place of one in a group too, with the
    /// game's sky, but not in a group drawn into an image.
    #[test]
    fn a_camera_in_a_group_is_swapped() {
        let (own, cube) = (json!({"camera3d": [0, 0, 5], "sky": {"top": "red"}}), json!({"mesh": "cube"}));
        let map = json!({"group": [{"camera3d": [0, 9, 0]}, cube], "into": "map"});
        let camera = json!({"camera3d": [1, 2, 3]});
        let game = HostedView { view: Arc::new(vec![map.clone(), json!({"group": [{"group": [own, cube]}], "x": 0})]), ..Default::default() };
        let seen = shown_view(&game, &json!({}), Some(&camera)).unwrap().0;
        let with_sky = json!({"camera3d": [1, 2, 3], "sky": {"top": "red"}});
        assert_eq!(Value::Array(seen), json!([map, {"group": [{"group": [with_sky, cube]}], "x": 0}]));
    }

    /// `hud: false` leaves out the 2D over the last 3D, not the posts; a
    /// 2D game keeps its picture.
    #[test]
    fn the_overlay_goes_and_posts_stay() {
        let game = |view: Value| HostedView { view: Arc::new(view.as_array().unwrap().clone()), ..Default::default() };
        let shown = |view: Value, cmd: Value| Value::Array(shown_view(&game(view), &cmd, None).unwrap().0);
        let sky = json!({"rect": [0, 0, 9, 9]});
        let score = json!({"text": "score", "x": 1, "y": 1});
        let (cam, cube, post) = (json!({"camera3d": [0, 0, 5]}), json!({"mesh": "cube"}), json!({"post": "bloom"}));
        let off = json!({"hud": false});
        assert_eq!(shown(json!([sky, cam, cube, score, post]), off.clone()), json!([sky, cam, cube, post]));
        assert_eq!(shown(json!([{"group": [cam, cube, score], "x": 0}, score]), off.clone()), json!([{"group": [cam, cube], "x": 0}]));
        assert_eq!(shown(json!([sky, score]), off), json!([sky, score]));
        // Another sun in the place of the game's, the lamps left alone.
        let (sun, lamp) = (json!({"light3d": [1, -1, 0], "color": "red"}), json!({"light3d": true, "pos": [0, 1, 0]}));
        assert_eq!(shown(json!([cam, {"light3d": [0, -1, 0]}, lamp, cube]), json!({"light3d": sun})), json!([cam, sun, lamp, cube]));
        assert_eq!(shown(json!([cam, lamp, cube]), json!({"light3d": [0, -1, 0]})), json!([cam, {"light3d": [0, -1, 0]}, lamp, cube]));
        for bad in [json!({"hud": 1}), json!({"between": "x"}), json!({"light3d": lamp}), json!({"with": 3})] {
            assert!(shown_view(&game(json!([])), &bad, None).is_err(), "{bad}");
        }
    }
}
