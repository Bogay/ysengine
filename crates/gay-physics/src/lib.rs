//! Rigid-body physics with Rapier, kept engine-side.
//!
//! The game drives a world with `physics` effects and reads it back from
//! `input.physics`, so `update` and `view` stay pure functions of the state
//! and the input:
//!
//! 1. `update` (or `init`) returns effects such as
//!    `{"physics": "add", "id": "ball", "shape": "ball", "radius": 8, ...}`.
//!    They are applied to the world right away, in order.
//! 2. Before the next `update`, the engine runs the queued `move`s, steps the
//!    world by `input.dt`, answers the queued `ray`/`area` queries, and puts
//!    what changed into `input.physics` (see [`Physics::tick`]).
//!
//! The world is a deterministic function of those effects and the `dt`s, so
//! a recording replays it without storing it. Time travel keeps snapshots
//! ([`History`]). The same code runs in the browser (inside web/engine's module), with
//! Rapier's enhanced-determinism, so both give the same numbers.

use serde_json::{Map, Value};
use std::collections::VecDeque;

mod dim2;
mod dim3;

pub fn num(v: &Value) -> Option<f32> {
    v.as_f64().map(|f| f as f32).filter(|f| f.is_finite())
}

pub fn arr(v: &Value) -> Option<&Vec<Value>> {
    v.as_array()
}

/// Ids are any JSON value; this is how they are looked up.
pub fn id_key(v: &Value) -> String {
    v.to_string()
}

/// One row of numbers for `input.physics`. Numbers are written as the
/// shortest decimal that reads back as the same f32, and tiny values as 0,
/// to keep the JSON short (YS pays for every character it parses).
pub struct Out(Vec<String>);

impl Out {
    pub fn row(f: impl FnOnce(&mut Out)) -> String {
        let mut o = Out(Vec::new());
        f(&mut o);
        format!("[{}]", o.0.join(","))
    }
    pub fn raw(&mut self, s: &str) {
        self.0.push(s.to_string());
    }
    pub fn nums(&mut self, xs: &[f32]) {
        for &x in xs {
            self.0.push(if !x.is_finite() || x.abs() < 1e-6 { "0".into() } else { format!("{x}") });
        }
    }
}

#[derive(Clone)]
enum World {
    D2(Box<dim2::World>),
    D3(Box<dim3::World>),
}

/// The physics of one game: no world until the first `physics` effect.
#[derive(Clone, Default)]
pub struct Physics {
    world: Option<World>,
}

impl Physics {
    /// Drop the world (the game restarted).
    pub fn reset(&mut self) {
        self.world = None;
    }

    /// Is this a `physics` effect?
    pub fn is_effect(fx: &Value) -> bool {
        fx.get("physics").is_some_and(Value::is_string)
    }

    /// Apply the `physics` effects among `fx`, in order. Returns a message
    /// for each one that failed (the rest still apply).
    pub fn apply(&mut self, fx: &[Value]) -> Vec<String> {
        let mut problems = Vec::new();
        for e in fx.iter().filter(|e| Self::is_effect(e)) {
            if let Err(msg) = self.apply_one(e) {
                problems.push(format!("physics: {msg} in {e}"));
            }
        }
        problems
    }

    fn apply_one(&mut self, e: &Value) -> Result<(), String> {
        let m = e.as_object().ok_or("not a map")?;
        let op = m["physics"].as_str().unwrap_or("");
        match op {
            "world" => {
                self.world = Some(match m.get("dim").and_then(Value::as_u64).unwrap_or(2) {
                    2 => World::D2(Box::new(dim2::World::new(m)?)),
                    3 => World::D3(Box::new(dim3::World::new(m)?)),
                    d => return Err(format!("dim is 2 or 3, not {d}")),
                });
                Ok(())
            }
            "clear" => {
                self.world = None;
                Ok(())
            }
            _ => {
                if self.world.is_none() {
                    self.world = Some(World::D2(Box::new(dim2::World::new(&Map::new())?)));
                }
                match self.world.as_mut().unwrap() {
                    World::D2(w) => w.apply(op, m),
                    World::D3(w) => w.apply(op, m),
                }
            }
        }
    }

    /// Step the world and report it, as JSON for `input.physics`:
    ///
    /// ```text
    /// {"dim": 2,
    ///  "bodies":   [[id, x, y, rot, vx, vy, spin], ...]   2D: bodies that moved or changed
    ///              [[id, x, y, z, qx, qy, qz, qw, vx, vy, vz, sx, sy, sz], ...]   3D
    ///  "gone":     [id, ...]                 removed since the last report
    ///  "contacts": [[a, b], ...]             pairs that started touching this step
    ///  "ended":    [[a, b], ...]             pairs that stopped touching
    ///  "hits":     [[query, body, point.., normal.., distance] or [query, null], ...]
    ///  "areas":    [[query, [body, ...]], ...]
    ///  "moves":    [[id, down, up, left, right, ground], ...]   characters moved with `move`:
    ///              what they touch, and the id of the body below (or null)
    ///  "broken":   [joint, ...]              joints that broke this step
    ///  "spent":    [field, ...]              force fields whose life ran out this step
    ///  "rewind":   seconds left, or "done"   while a `rewind` plays
    ///  "packs":    {name: {"pos": [..], "rot": [..], "ids": [..]}}}   packed bodies
    /// ```
    ///
    /// Empty lists are left out. None when there is no world.
    pub fn tick(&mut self, dt: f64) -> Option<String> {
        Some(match self.world.as_mut()? {
            World::D2(w) => w.tick(dt as f32),
            World::D3(w) => w.tick(dt as f32),
        })
    }
}

/// Physics snapshots for time travel, by the ids of the states the game
/// keeps (see `Game::keep`). Cloning a world every tick would hold hundreds
/// of copies, so only every `EVERY`th entry is a full copy; the others hold
/// what the tick did (its dt and effects), and restoring replays them from
/// the copy before.
#[derive(Default)]
pub struct History {
    entries: VecDeque<(u64, Entry)>,
}

enum Entry {
    Full(Physics),
    Step { dt: f64, fx: Vec<Value> },
}

const EVERY: u64 = 30;

impl History {
    /// After keeping state `id`: remember the physics that goes with it.
    /// `step` is the update that led to it (dt and effects), if it came
    /// straight after the previous kept id.
    pub fn keep(&mut self, id: u64, now: &Physics, step: Option<(f64, Vec<Value>)>) {
        let follows = self.entries.back().is_some_and(|(last, _)| *last + 1 == id);
        let entry = match step {
            Some((dt, fx)) if follows && !id.is_multiple_of(EVERY) => Entry::Step { dt, fx },
            _ => Entry::Full(now.clone()),
        };
        self.entries.push_back((id, entry));
    }

    /// Drop what is older than `oldest`, but keep the full copy it replays from.
    pub fn trim(&mut self, oldest: u64) {
        let base = self.entries.iter().rposition(|(id, e)| *id <= oldest && matches!(e, Entry::Full(_)));
        if let Some(i) = base {
            self.entries.drain(..i);
        }
    }

    /// Forget the entries after `id` (time travel resumed from it).
    pub fn forget_after(&mut self, id: u64) {
        while self.entries.back().is_some_and(|(last, _)| *last > id) {
            self.entries.pop_back();
        }
    }

    /// The physics as it was when state `id` was kept.
    pub fn restore(&self, id: u64) -> Option<Physics> {
        let end = self.entries.iter().position(|(i, _)| *i == id)?;
        let start = self.entries.iter().take(end + 1).rposition(|(_, e)| matches!(e, Entry::Full(_)))?;
        let Entry::Full(base) = &self.entries[start].1 else { return None };
        let mut p = base.clone();
        for (_, e) in self.entries.range(start + 1..=end) {
            if let Entry::Step { dt, fx } = e {
                p.tick(*dt);
                p.apply(fx);
            }
        }
        Some(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report(p: &mut Physics, dt: f64) -> Value {
        serde_json::from_str(&p.tick(dt).unwrap()).unwrap()
    }

    fn world2() -> Physics {
        let mut p = Physics::default();
        let fx = vec![
            json!({"physics": "world", "gravity": [0, 100], "unit": 10}),
            json!({"physics": "add", "id": "floor", "type": "fixed", "pos": [0, 100], "shape": "box", "size": [400, 20]}),
            json!({"physics": "add", "id": 1, "pos": [0, 0], "shape": "ball", "radius": 5}),
        ];
        assert!(p.apply(&fx).is_empty());
        p
    }

    #[test]
    fn a_ball_falls_and_lands() {
        let mut p = world2();
        let first = report(&mut p, 1.0 / 60.0);
        assert_eq!(first["dim"], 2);
        let ids: Vec<&Value> = first["bodies"].as_array().unwrap().iter().map(|b| &b[0]).collect();
        assert_eq!(ids, vec![&json!("floor"), &json!(1)], "new bodies are reported, fixed ones too");
        let mut landed = false;
        for _ in 0..240 {
            let r = report(&mut p, 1.0 / 60.0);
            if let Some(c) = r.get("contacts") {
                assert_eq!(c[0], json!(["floor", 1]));
                landed = true;
            }
        }
        assert!(landed);
        // At rest on the floor (top at y = 90), the ball's centre is near 85.
        p.apply(&[json!({"physics": "set", "id": 1, "sleep": false})]);
        let r = report(&mut p, 1.0 / 60.0);
        let ball = &r["bodies"][0];
        assert_eq!(ball[0], 1);
        assert!((ball[2].as_f64().unwrap() - 85.0).abs() < 0.5, "{ball}");
    }

    #[test]
    fn rays_areas_and_removal() {
        let mut p = world2();
        p.apply(&[
            json!({"physics": "ray", "id": "down", "from": [0, -50], "to": [0, 200], "exclude": [1]}),
            json!({"physics": "area", "id": "near", "shape": "ball", "radius": 30, "pos": [0, 0]}),
        ]);
        let r = report(&mut p, 0.0);
        let hit = &r["hits"][0];
        assert_eq!(hit[0], "down");
        assert_eq!(hit[1], "floor");
        assert!((hit[3].as_f64().unwrap() - 90.0).abs() < 1e-3, "{hit}");
        assert_eq!(hit[5], -1); // the normal points up
        assert_eq!(r["areas"], json!([["near", [1]]]));
        p.apply(&[json!({"physics": "remove", "id": 1})]);
        let r = report(&mut p, 1.0 / 60.0);
        assert_eq!(r["gone"], json!([1]));
        assert!(r.get("bodies").is_none());
    }

    #[test]
    fn errors_name_the_effect() {
        let mut p = world2();
        let bad = p.apply(&[json!({"physics": "add", "id": 2, "shape": "blob"}), json!({"physics": "push", "id": 9})]);
        assert_eq!(bad.len(), 2, "{bad:?}");
        assert!(bad[0].contains("unknown 2D shape"), "{bad:?}");
        assert!(bad[1].contains("no body 9"), "{bad:?}");
    }

    #[test]
    fn characters_slide_and_stand() {
        let mut p = world2();
        p.apply(&[json!({"physics": "add", "id": "hero", "type": "character", "pos": [50, 70], "shape": "box", "size": [10, 20]})]);
        report(&mut p, 1.0 / 60.0);
        let mut grounded = false;
        for _ in 0..30 {
            p.apply(&[json!({"physics": "move", "id": "hero", "by": [1, 3]})]);
            let r = report(&mut p, 1.0 / 60.0);
            grounded = r["moves"][0][1].as_bool().unwrap();
        }
        assert!(grounded);
        let r = {
            p.apply(&[json!({"physics": "set", "id": "hero"})]);
            report(&mut p, 1.0 / 60.0)
        };
        let hero = r["bodies"].as_array().unwrap().iter().find(|b| b[0] == "hero").unwrap().clone();
        // It slides along the floor (the controller can lose a step here and there).
        assert!(hero[1].as_f64().unwrap() > 75.0, "slid right about 30: {hero}");
        assert!((hero[2].as_f64().unwrap() - 80.0).abs() < 0.5, "stands on the floor: {hero}");
    }

    #[test]
    fn set_pos_then_move_in_one_update_starts_from_the_new_position() {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world", "gravity": [0, 0], "unit": 10}),
            json!({"physics": "add", "id": "hero", "type": "character", "pos": [0, 0], "shape": "box", "size": [10, 20]}),
        ]);
        report(&mut p, 1.0 / 60.0);
        p.apply(&[
            json!({"physics": "set", "id": "hero", "pos": [100, 50]}),
            json!({"physics": "move", "id": "hero", "by": [3, 0]}),
        ]);
        report(&mut p, 1.0 / 60.0);
        p.apply(&[json!({"physics": "set", "id": "hero"})]);
        let r = report(&mut p, 1.0 / 60.0);
        let hero = r["bodies"].as_array().unwrap().iter().find(|b| b[0] == "hero").unwrap().clone();
        assert!((hero[1].as_f64().unwrap() - 103.0).abs() < 0.1, "set pos, then the move: {hero}");
        assert!((hero[2].as_f64().unwrap() - 50.0).abs() < 0.1, "{hero}");
    }

    #[test]
    fn a_character_with_an_offset_collider_collides_where_the_collider_is() {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world", "gravity": [0, 0], "unit": 10}),
            // The collider hangs 30 below the body, level with the wall; the body itself is clear of it.
            json!({"physics": "add", "id": "hero", "type": "character", "pos": [0, 0], "shape": "box", "size": [10, 20], "offset": [0, 30]}),
            json!({"physics": "add", "id": "wall", "type": "fixed", "pos": [20, 30], "shape": "box", "size": [10, 10]}),
        ]);
        report(&mut p, 1.0 / 60.0);
        p.apply(&[json!({"physics": "move", "id": "hero", "by": [30, 0]})]);
        report(&mut p, 1.0 / 60.0);
        p.apply(&[json!({"physics": "set", "id": "hero"})]);
        let r = report(&mut p, 1.0 / 60.0);
        let hero = r["bodies"].as_array().unwrap().iter().find(|b| b[0] == "hero").unwrap().clone();
        assert!((hero[1].as_f64().unwrap() - 10.0).abs() < 0.5, "stops at the wall: {hero}");
        assert!(hero[2].as_f64().unwrap().abs() < 0.1, "the offset does not creep into the body: {hero}");
    }

    fn body_y(r: &Value, id: &str) -> f64 {
        r["bodies"].as_array().unwrap().iter().find(|b| b[0] == id).unwrap()[2].as_f64().unwrap()
    }

    fn body_x(r: &Value, id: &str) -> f64 {
        r["bodies"].as_array().unwrap().iter().find(|b| b[0] == id).unwrap()[1].as_f64().unwrap()
    }

    /// The `moves` row of the last tick: [id, down, up, left, right, ground].
    fn touching(r: &Value) -> Vec<Value> {
        r["moves"][0].as_array().unwrap().clone()
    }

    #[test]
    fn a_ceiling_sets_touching_up() {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world", "gravity": [0, 0], "unit": 10}),
            json!({"physics": "add", "id": "hero", "type": "character", "pos": [0, 0], "shape": "box", "size": [10, 20]}),
            json!({"physics": "add", "id": "roof", "type": "fixed", "pos": [0, -30], "shape": "box", "size": [60, 10]}),
        ]);
        report(&mut p, 1.0 / 60.0);
        p.apply(&[json!({"physics": "move", "id": "hero", "by": [0, -5]})]);
        let t = touching(&report(&mut p, 1.0 / 60.0));
        assert_eq!(t[1..5], [json!(false), json!(false), json!(false), json!(false)], "in the open: {t:?}");
        assert_eq!(t[5], Value::Null);
        p.apply(&[json!({"physics": "move", "id": "hero", "by": [0, -20]})]);
        let t = touching(&report(&mut p, 1.0 / 60.0));
        assert_eq!(t[2], json!(true), "head against the roof: {t:?}");
        assert_eq!(t[1], json!(false), "{t:?}");
    }

    #[test]
    fn a_wall_sets_touching_left_or_right() {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world", "gravity": [0, 0], "unit": 10}),
            json!({"physics": "add", "id": "hero", "type": "character", "pos": [0, 0], "shape": "box", "size": [10, 20]}),
            json!({"physics": "add", "id": "wall", "type": "fixed", "pos": [30, 0], "shape": "box", "size": [10, 60]}),
        ]);
        report(&mut p, 1.0 / 60.0);
        p.apply(&[json!({"physics": "move", "id": "hero", "by": [40, 0]})]);
        let t = touching(&report(&mut p, 1.0 / 60.0));
        assert_eq!((t[3].clone(), t[4].clone()), (json!(false), json!(true)), "{t:?}");
    }

    /// The character (10 by 20) moves by `by` twice next to one fixed box, then its `moves` row.
    fn beside(pos: Value, size: Value, rot: f64, by: Value) -> Vec<Value> {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world", "gravity": [0, 0], "unit": 16}),
            json!({"physics": "add", "id": "hero", "type": "character", "pos": [0, 0], "shape": "box", "size": [10, 20]}),
            json!({"physics": "add", "id": "box", "type": "fixed", "pos": pos, "rot": rot, "shape": "box", "size": size}),
        ]);
        report(&mut p, 1.0 / 60.0);
        p.apply(&[json!({"physics": "move", "id": "hero", "by": by})]);
        report(&mut p, 1.0 / 60.0);
        p.apply(&[json!({"physics": "move", "id": "hero", "by": by})]);
        touching(&report(&mut p, 1.0 / 60.0))
    }

    #[test]
    fn a_wall_beside_the_character_is_not_a_ceiling() {
        // A crate that was pushed leans a little, so its side faces slightly down.
        for (rot, side, by_y) in [-0.3, -0.05, -0.0001, 0.0, 0.0001, 0.05, 0.3]
            .into_iter()
            .flat_map(|r| [1.0, -1.0].map(|s| (r, s)))
            .flat_map(|(r, s)| [-1.25, 0.0, 1.25].map(|y| (r, s, y)))
        {
            let t = beside(json!([14.0 * side, 0]), json!([16, 60]), rot, json!([1.83 * side, by_y]));
            let expect = [json!(false), json!(false), json!(side < 0.0), json!(side > 0.0)];
            assert_eq!(t[1..5], expect, "rot {rot}, side {side}, by {by_y}");
        }
    }

    #[test]
    fn a_ceiling_over_the_character_is_not_a_wall() {
        for (rot, by_x) in [-0.1, -0.0001, 0.0, 0.0001, 0.1].into_iter().flat_map(|r| [-1.8, 0.0, 1.8].map(|x| (r, x))) {
            let t = beside(json!([0, -17]), json!([200, 10]), rot, json!([by_x, -3]));
            assert_eq!(t[1..5], [json!(false), json!(true), json!(false), json!(false)], "roof {rot}, by {by_x}");
        }
    }

    #[test]
    fn a_leaning_crate_hides_no_ceiling() {
        for side in [1.0, -1.0] {
            let mut p = Physics::default();
            p.apply(&[
                json!({"physics": "world", "gravity": [0, 0], "unit": 16}),
                json!({"physics": "add", "id": "hero", "type": "character", "pos": [0, 0], "shape": "box", "size": [10, 20]}),
                json!({"physics": "add", "id": "crate", "type": "fixed", "pos": [14.0 * side, 0], "rot": -0.05 * side, "shape": "box", "size": [16, 60]}),
                json!({"physics": "add", "id": "roof", "type": "fixed", "pos": [0, -17], "shape": "box", "size": [200, 10]}),
            ]);
            report(&mut p, 1.0 / 60.0);
            let mut t = vec![];
            for _ in 0..3 {
                p.apply(&[json!({"physics": "move", "id": "hero", "by": [1.83 * side, -3]})]);
                t = touching(&report(&mut p, 1.0 / 60.0));
            }
            assert_eq!(t[1..5], [json!(false), json!(true), json!(side < 0.0), json!(side > 0.0)], "side {side}");
        }
    }

    #[test]
    fn a_steep_floor_is_not_a_wall() {
        for rot in [0.7, -0.7] {
            let mut p = Physics::default();
            p.apply(&[
                json!({"physics": "world", "gravity": [0, 100], "unit": 10}),
                json!({"physics": "add", "id": "hero", "type": "character", "pos": [0, 0], "shape": "box", "size": [10, 20]}),
                json!({"physics": "add", "id": "ramp", "type": "fixed", "pos": [0, 60], "rot": rot, "shape": "box", "size": [300, 20]}),
            ]);
            report(&mut p, 1.0 / 60.0);
            let mut t = vec![];
            for _ in 0..60 {
                p.apply(&[json!({"physics": "move", "id": "hero", "by": [0, 3]})]);
                t = touching(&report(&mut p, 1.0 / 60.0));
            }
            assert_eq!(t[1], json!(true), "stands on the ramp ({rot}): {t:?}");
            assert_eq!((t[3].clone(), t[4].clone()), (json!(false), json!(false)), "the ramp is no wall ({rot}): {t:?}");
        }
    }

    #[test]
    fn riding_a_kinematic_body_goes_with_it() {
        let run = |ride: bool| {
            let mut p = Physics::default();
            p.apply(&[
                json!({"physics": "world", "gravity": [0, 100], "unit": 10}),
                json!({"physics": "add", "id": "hero", "type": "character", "pos": [0, 34.99], "shape": "box", "size": [10, 20]}),
                json!({"physics": "add", "id": "lift", "type": "kinematic", "pos": [0, 50], "vel": [60, 0], "shape": "box", "size": [400, 10]}),
            ]);
            report(&mut p, 1.0 / 60.0);
            let mut last = Value::Null;
            for _ in 0..30 {
                p.apply(&[json!({"physics": "move", "id": "hero", "by": [0, 1], "ride": ride})]);
                let r = report(&mut p, 1.0 / 60.0);
                last = json!({"t": touching(&r), "x": r["bodies"].as_array().and_then(|b| b.iter().find(|b| b[0] == "hero")).map(|b| b[1].clone())});
            }
            p.apply(&[json!({"physics": "set", "id": "hero"})]);
            let r = report(&mut p, 1.0 / 60.0);
            (body_x(&r, "hero"), last)
        };
        let (still, last) = run(false);
        assert!(still.abs() < 0.5, "without ride it stays put: {still}");
        assert_eq!(last["t"][5], json!("lift"), "{last}");
        let (carried, _) = run(true);
        assert!(carried > 25.0, "with ride it travels about 30 with the lift: {carried}");
    }

    /// #548: a character pressed down onto a rising lift rides it up instead of sinking through it,
    /// with `ride` or without, on a solid lift or a one-way one.
    #[test]
    fn a_character_pressed_down_rides_a_rising_lift() {
        let run = |down: f64, ride: bool, one_way: bool| {
            let mut p = Physics::default();
            let mut lift = json!({"physics": "add", "id": "lift", "type": "kinematic", "shape": "box", "size": [2, 0.4, 2], "pos": [0, 0, 0], "vel": [0, 1.5, 0]});
            if one_way {
                lift["one-way"] = json!("up");
            }
            p.apply(&[
                json!({"physics": "world", "dim": 3, "gravity": [0, -10, 0]}),
                lift,
                json!({"physics": "add", "id": "hero", "type": "character", "shape": "capsule", "radius": 0.3, "height": 1.2, "pos": [0, 0.81, 0]}),
            ]);
            let dt = 1.0 / 60.0;
            report(&mut p, dt);
            let mut grounded = true;
            for _ in 0..120 {
                p.apply(&[json!({"physics": "move", "id": "hero", "by": [0, -down * dt, 0], "ride": ride})]);
                grounded &= touching(&report(&mut p, dt))[1] == json!(true);
            }
            p.apply(&[json!({"physics": "set", "id": "hero"}), json!({"physics": "set", "id": "lift"})]);
            let r = report(&mut p, 0.0);
            (body_y(&r, "lift"), body_y(&r, "hero"), grounded)
        };
        for (down, ride, one_way) in [(0.0, true, false), (2.0, true, false), (10.0, true, false), (2.0, false, false), (2.0, true, true), (2.0, false, true)] {
            let (lift, hero, grounded) = run(down, ride, one_way);
            let case = format!("down {down}, ride {ride}, one-way {one_way}");
            assert!((lift - 3.0).abs() < 0.05, "the lift rose 3 in 2 s: {lift}");
            assert!((hero - lift - 0.8).abs() < 0.03, "{case}: stays on top ({hero} over {lift})");
            assert!(grounded, "{case}: grounded every tick");
        }
    }

    /// Pushing out of overlaps does not stop a character walking off a ledge from falling.
    #[test]
    fn a_character_walks_off_a_ledge_and_falls() {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world", "gravity": [0, 100], "unit": 10}),
            json!({"physics": "add", "id": "ledge", "type": "fixed", "pos": [0, 50], "shape": "box", "size": [100, 10]}),
            json!({"physics": "add", "id": "hero", "type": "character", "pos": [40, 34.9], "shape": "box", "size": [10, 20]}),
        ]);
        let dt = 1.0 / 60.0;
        report(&mut p, dt);
        let (mut vy, mut was) = (0.0, vec![]);
        for _ in 0..60 {
            p.apply(&[json!({"physics": "move", "id": "hero", "by": [2, vy * dt], "ride": true})]);
            let t = touching(&report(&mut p, dt));
            vy = if t[1] == json!(true) { 10.0 } else { vy + 300.0 * dt };
            was.push(t[1] == json!(true));
        }
        p.apply(&[json!({"physics": "set", "id": "hero"})]);
        let r = report(&mut p, 0.0);
        assert!(was[0], "starts on the ledge");
        assert!(!was[59], "then falls");
        assert!(body_y(&r, "hero") > 80.0, "below the ledge's top: {}", body_y(&r, "hero"));
    }

    #[test]
    fn one_way_platforms_are_solid_only_from_above() {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world", "gravity": [0, 100], "unit": 10}),
            json!({"physics": "add", "id": "plank", "type": "fixed", "pos": [0, 100], "shape": "box", "size": [200, 10], "one-way": "up"}),
            json!({"physics": "add", "id": "above", "pos": [-50, 60], "shape": "ball", "radius": 5}),
            json!({"physics": "add", "id": "below", "pos": [50, 140], "vel": [0, -150], "shape": "ball", "radius": 5}),
        ]);
        report(&mut p, 1.0 / 60.0);
        let (mut high, mut ys) = (f64::MAX, (0.0, 0.0));
        for _ in 0..240 {
            let r = report(&mut p, 1.0 / 60.0);
            if r["bodies"].as_array().is_some_and(|b| b.iter().any(|b| b[0] == "below")) {
                high = high.min(body_y(&r, "below"));
                ys.1 = body_y(&r, "below");
            }
            if r["bodies"].as_array().is_some_and(|b| b.iter().any(|b| b[0] == "above")) {
                ys.0 = body_y(&r, "above");
            }
        }
        assert!(high < 90.0, "the ball from below passed up through the plank: {high}");
        assert!((ys.1 - 90.0).abs() < 1.0, "and landed on top of it: {}", ys.1);
        assert!((ys.0 - 90.0).abs() < 1.0, "the ball from above rests on it: {}", ys.0);
    }

    #[test]
    fn a_character_lands_on_a_one_way_platform_and_jumps_up_through_it() {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world", "gravity": [0, 100], "unit": 10}),
            json!({"physics": "add", "id": "plank", "type": "fixed", "pos": [0, 100], "shape": "box", "size": [200, 10], "one-way": "up"}),
            json!({"physics": "add", "id": "hero", "type": "character", "pos": [0, 40], "shape": "box", "size": [10, 20]}),
        ]);
        report(&mut p, 1.0 / 60.0);
        let mut last = vec![];
        for _ in 0..60 {
            p.apply(&[json!({"physics": "move", "id": "hero", "by": [0, 3]})]);
            last = touching(&report(&mut p, 1.0 / 60.0));
        }
        assert_eq!(last[1], json!(true), "stands on the plank: {last:?}");
        assert_eq!(last[5], json!("plank"));
        p.apply(&[json!({"physics": "set", "id": "hero"})]);
        let y = body_y(&report(&mut p, 1.0 / 60.0), "hero");
        assert!((y - 85.0).abs() < 0.5, "feet on the plank's top (95): {y}");
        // Up through it from below, and it does not count as a ceiling.
        p.apply(&[json!({"physics": "set", "id": "hero", "pos": [0, 125]})]);
        report(&mut p, 1.0 / 60.0);
        for _ in 0..20 {
            p.apply(&[json!({"physics": "move", "id": "hero", "by": [0, -3]})]);
            last = touching(&report(&mut p, 1.0 / 60.0));
        }
        assert_eq!(last[2], json!(false), "no ceiling: {last:?}");
        p.apply(&[json!({"physics": "set", "id": "hero"})]);
        let y = body_y(&report(&mut p, 1.0 / 60.0), "hero");
        assert!((y - 65.0).abs() < 0.5, "went up through: {y}");
    }

    #[test]
    fn a_bad_one_way_is_an_error() {
        let mut p = world2();
        let bad = p.apply(&[json!({"physics": "add", "id": 5, "shape": "box", "size": [4, 4], "one-way": "left"})]);
        assert!(bad[0].contains("one-way"), "{bad:?}");
    }

    #[test]
    fn joints_hold_bodies_together() {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world", "gravity": [0, 100]}),
            json!({"physics": "add", "id": "pin", "type": "fixed", "pos": [0, 0], "shape": "ball", "radius": 1}),
            json!({"physics": "add", "id": "bob", "pos": [30, 0], "shape": "ball", "radius": 2}),
            json!({"physics": "joint", "id": "rod", "a": "pin", "b": "bob", "anchor-b": [-30, 0]}),
        ]);
        let mut last = Value::Null;
        for _ in 0..120 {
            let r = report(&mut p, 1.0 / 60.0);
            if let Some(b) = r.get("bodies").and_then(|b| b.as_array()).and_then(|b| b.iter().find(|b| b[0] == "bob")) {
                last = b.clone();
            }
        }
        let (x, y) = (last[1].as_f64().unwrap(), last[2].as_f64().unwrap());
        assert!(((x * x + y * y).sqrt() - 30.0).abs() < 0.5, "swings on a 30 long rod: {last}");
    }

    /// A weld holds a 1 kg box under gravity 10 (10 N) when it takes 15 N, and breaks at
    /// once (reported in `broken`) when it takes only 5. A blow breaks it too, and a rewind to
    /// before it broke brings it back.
    #[test]
    fn joints_break_past_their_force() {
        let mut p = Physics::default();
        let pair = |n: &str, force: f64| {
            vec![
                json!({"physics": "add", "id": format!("{n}-beam"), "type": "fixed", "shape": "box", "size": [1, 1, 1], "pos": [n.len() as f64 * 3.0, 5, 0]}),
                json!({"physics": "add", "id": format!("{n}-box"), "shape": "box", "size": [1, 1, 1], "pos": [n.len() as f64 * 3.0, 4, 0]}),
                json!({"physics": "joint", "id": n, "kind": "fixed", "a": format!("{n}-beam"), "b": format!("{n}-box"), "anchor-a": [0, -0.5, 0], "anchor-b": [0, 0.5, 0], "break-force": force}),
            ]
        };
        let mut fx = vec![json!({"physics": "world", "dim": 3, "gravity": [0, -10, 0]}), json!({"physics": "record", "seconds": 2})];
        fx.extend(pair("strong", 15.0));
        fx.extend(pair("weak", 5.0));
        assert!(p.apply(&fx).is_empty());
        let mut broken = Vec::new();
        let mut low = Value::Null;
        for _ in 0..60 {
            let r = report(&mut p, 1.0 / 60.0);
            if let Some(b) = r.get("broken").and_then(|b| b.as_array()) {
                broken.extend(b.iter().cloned());
            }
            if let Some(b) = r.get("bodies").and_then(|b| b.as_array()).and_then(|b| b.iter().find(|b| b[0] == "strong-box")) {
                low = b.clone();
            }
        }
        assert_eq!(broken, vec![json!("weak")], "only the weak weld breaks, once");
        assert!(low.is_null() || (low[2].as_f64().unwrap() - 4.0).abs() < 0.05, "the strong one holds: {low}");
        // A rock thrown into the strong one's box breaks it, and a rewind to before the
        // throw brings the weld back, to break again.
        p.apply(&[json!({"physics": "add", "id": "rock", "shape": "box", "size": [0.5, 0.5, 0.5], "density": 8, "pos": [14, 4, 0], "vel": [8, 2, 0]})]);
        let hit = |p: &mut Physics| {
            let mut broken = Vec::new();
            for _ in 0..30 {
                if let Some(b) = report(p, 1.0 / 60.0).get("broken").and_then(|b| b.as_array()) {
                    broken.extend(b.iter().cloned());
                }
            }
            broken
        };
        assert_eq!(hit(&mut p), vec![json!("strong")]);
        p.apply(&[json!({"physics": "rewind", "seconds": 0.25, "speed": 4})]);
        while report(&mut p, 1.0 / 60.0).get("rewind") != Some(&json!("done")) {}
        assert_eq!(hit(&mut p), vec![json!("strong")], "the rewound weld breaks again");
        assert!(!p.apply(&[json!({"physics": "joint", "id": "j", "a": "weak-beam", "b": "weak-box", "break-force": -1})]).is_empty());
    }

    /// Bodies in a pack are not reported one by one: their poses come as flat lists under
    /// `packs`, with the ids only when the pack's bodies change, and nothing once all sleep.
    #[test]
    fn packed_bodies_come_as_flat_pose_lists() {
        let mut p = Physics::default();
        let mut fx = vec![
            json!({"physics": "world", "dim": 3, "gravity": [0, -10, 0]}),
            json!({"physics": "add", "id": "ground", "type": "fixed", "shape": "box", "size": [20, 1, 20], "pos": [0, -0.5, 0]}),
            json!({"physics": "add", "id": "loose", "shape": "ball", "radius": 0.5, "pos": [5, 2, 0]}),
        ];
        for i in 0..3 {
            fx.push(json!({"physics": "add", "id": format!("b{i}"), "pack": "bricks", "shape": "box", "size": [1, 1, 1], "pos": [i * 2, 3, 0]}));
        }
        assert!(p.apply(&fx).is_empty());
        let r = report(&mut p, 1.0 / 60.0);
        let ids: Vec<&str> = r["bodies"].as_array().unwrap().iter().map(|b| b[0].as_str().unwrap()).collect();
        assert_eq!(ids, ["ground", "loose"], "packed bodies are not in bodies");
        let pack = &r["packs"]["bricks"];
        assert_eq!(pack["ids"], json!(["b0", "b1", "b2"]));
        assert_eq!(pack["pos"].as_array().unwrap().len(), 9);
        assert_eq!(pack["rot"].as_array().unwrap().len(), 12);
        assert_eq!(pack["pos"][3], json!(2), "b1's x");
        let r = report(&mut p, 1.0 / 60.0);
        assert!(r["packs"]["bricks"]["pos"].is_array() && r["packs"]["bricks"].get("ids").is_none(), "falling: poses, no ids: {r}");
        let mut quiet = false;
        for _ in 0..600 {
            quiet |= report(&mut p, 1.0 / 60.0).get("packs").is_none();
        }
        assert!(quiet, "a sleeping pack is not sent");
        p.apply(&[json!({"physics": "remove", "id": "b1"})]);
        let r = report(&mut p, 1.0 / 60.0);
        assert_eq!(r["packs"]["bricks"]["ids"], json!(["b0", "b2"]));
        assert_eq!(r["packs"]["bricks"]["pos"].as_array().unwrap().len(), 6);
        p.apply(&[json!({"physics": "remove", "ids": ["b0", "b2"]})]);
        assert_eq!(report(&mut p, 1.0 / 60.0)["packs"]["bricks"], json!({"pos": [], "rot": [], "ids": []}));
        assert!(report(&mut p, 1.0 / 60.0).get("packs").is_none(), "an emptied pack is forgotten");
        assert!(!p.apply(&[json!({"physics": "add", "id": "x", "pack": 3, "shape": "ball", "radius": 1})]).is_empty());
        // A restore to before a pack had bodies reports it empty once, so the game drops it.
        p.apply(&[json!({"physics": "snapshot", "name": "bare"}), json!({"physics": "add", "id": "r", "pack": "rocks", "shape": "ball", "radius": 1})]);
        assert_eq!(report(&mut p, 1.0 / 60.0)["packs"]["rocks"]["ids"], json!(["r"]));
        p.apply(&[json!({"physics": "restore", "name": "bare"})]);
        assert_eq!(report(&mut p, 1.0 / 60.0)["packs"]["rocks"], json!({"pos": [], "rot": [], "ids": []}));
        assert!(report(&mut p, 1.0 / 60.0).get("packs").is_none());
    }

    #[test]
    fn three_d_boxes_fall_on_a_ground() {
        let mut p = Physics::default();
        let bad = p.apply(&[
            json!({"physics": "world", "dim": 3, "gravity": [0, -9.81, 0]}),
            json!({"physics": "add", "id": "ground", "type": "fixed", "shape": "box", "size": [20, 1, 20], "pos": [0, -0.5, 0]}),
            json!({"physics": "add", "id": "crate", "shape": "box", "size": [1, 1, 1], "pos": [0, 3, 0], "rot": [0.3, 0.2, 0.1]}),
        ]);
        assert!(bad.is_empty(), "{bad:?}");
        let mut last = Value::Null;
        for _ in 0..300 {
            let r = report(&mut p, 1.0 / 60.0);
            if let Some(b) = r.get("bodies").and_then(|b| b.as_array()).and_then(|b| b.iter().find(|b| b[0] == "crate")) {
                last = b.clone();
            }
        }
        assert_eq!(last.as_array().unwrap().len(), 14);
        assert!((last[2].as_f64().unwrap() - 0.5).abs() < 0.05, "rests on the ground: {last}");
    }

    /// Time travel: restoring a kept id gives a world that steps on exactly
    /// like the original did.
    #[test]
    fn history_restores_exactly() {
        let mut p = world2();
        let mut h = History::default();
        h.keep(0, &p, None);
        let mut reports = Vec::new();
        for id in 1..=100u64 {
            reports.push(p.tick(1.0 / 60.0).unwrap());
            let fx = if id % 7 == 0 {
                vec![json!({"physics": "push", "id": 1, "impulse": [3, -20]})]
            } else {
                vec![]
            };
            p.apply(&fx);
            h.keep(id, &p, Some((1.0 / 60.0, fx)));
        }
        h.trim(40);
        assert!(h.restore(10).is_none(), "trimmed");
        let mut back = h.restore(50).unwrap();
        for (i, want) in reports[50..].iter().enumerate() {
            let id = 51 + i as u64;
            assert_eq!(&back.tick(1.0 / 60.0).unwrap(), want, "tick {id}");
            if id % 7 == 0 {
                back.apply(&[json!({"physics": "push", "id": 1, "impulse": [3, -20]})]);
            }
        }
        h.forget_after(60);
        assert!(h.restore(61).is_none());
        assert!(h.restore(60).is_some());
    }

    fn ball(r: &Value) -> Option<Value> {
        r.get("bodies")?.as_array()?.iter().find(|b| b[0] == json!(1)).cloned()
    }

    /// A world with no floor, so the ball just falls.
    fn falling() -> Physics {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world", "gravity": [0, 100]}),
            json!({"physics": "add", "id": 1, "shape": "ball", "radius": 5, "pos": [0, 0], "vel": [10, 0]}),
        ]);
        p
    }

    #[test]
    fn time_scales_the_steps_and_zero_stops_them() {
        let mut full = falling();
        let mut half = falling();
        half.apply(&[json!({"physics": "time", "scale": 0.5})]);
        for _ in 0..60 {
            report(&mut full, 1.0 / 120.0);
        }
        for _ in 0..60 {
            report(&mut half, 1.0 / 60.0);
        }
        let (a, b) = (ball(&report(&mut full, 1.0 / 120.0)).unwrap(), ball(&report(&mut half, 1.0 / 60.0)).unwrap());
        for i in 1..5 {
            assert!((a[i].as_f64().unwrap() - b[i].as_f64().unwrap()).abs() < 1e-3, "{a} vs {b}");
        }
        half.apply(&[json!({"physics": "time", "scale": 0})]);
        let still = ball(&report(&mut half, 1.0 / 60.0)).unwrap();
        for _ in 0..30 {
            if let Some(b) = ball(&report(&mut half, 1.0 / 60.0)) {
                assert_eq!(b, still, "a stopped world stays put");
            }
        }
        half.apply(&[json!({"physics": "time", "scale": 1})]);
        let moved = ball(&report(&mut half, 1.0 / 60.0)).unwrap();
        assert!((moved[1].as_f64().unwrap() - b[1].as_f64().unwrap()) > 0.0, "time runs again");
        let mut p = falling();
        assert!(!p.apply(&[json!({"physics": "time", "scale": -1})]).is_empty());
        assert!(!p.apply(&[json!({"physics": "world", "time": "fast"})]).is_empty());
    }

    #[test]
    fn frozen_bodies_hold_still_and_thaw_with_their_velocity_and_kicks() {
        let mut p = falling();
        for _ in 0..30 {
            report(&mut p, 1.0 / 60.0);
        }
        let moving = ball(&report(&mut p, 1.0 / 60.0)).unwrap();
        p.apply(&[json!({"physics": "freeze", "ids": [1]})]);
        let held = ball(&report(&mut p, 1.0 / 60.0)).unwrap();
        assert_eq!(held[4].as_f64(), Some(0.0), "no velocity while frozen: {held}");
        for _ in 0..30 {
            let r = report(&mut p, 1.0 / 60.0);
            if let Some(b) = ball(&r) {
                assert_eq!(b[1], held[1]);
                assert_eq!(b[2], held[2]);
            }
        }
        // A kick while frozen lands when it thaws: mass is pi * 25 with density 1.
        let mass = std::f64::consts::PI * 25.0;
        p.apply(&[json!({"physics": "push", "id": 1, "impulse": [0, -mass * 50.0]})]);
        p.apply(&[json!({"physics": "freeze", "ids": [1], "on": false})]);
        let thawed = ball(&report(&mut p, 0.0)).unwrap();
        assert!((thawed[4].as_f64().unwrap() - moving[4].as_f64().unwrap()).abs() < 1e-3, "{thawed} {moving}");
        let vy = moving[5].as_f64().unwrap() - 50.0;
        assert!((thawed[5].as_f64().unwrap() - vy).abs() < 0.1, "{thawed}, want vy {vy}");
    }

    #[test]
    fn freeze_all_but_some_and_set_while_frozen() {
        let mut p = falling();
        p.apply(&[
            json!({"physics": "add", "id": "me", "shape": "ball", "radius": 5, "pos": [50, 0]}),
            json!({"physics": "freeze", "all": true, "except": ["me"]}),
            json!({"physics": "set", "id": 1, "vel": [0, -30]}),
        ]);
        let r = report(&mut p, 1.0 / 60.0);
        let me = r["bodies"].as_array().unwrap().iter().find(|b| b[0] == "me").unwrap().clone();
        assert!(me[5].as_f64().unwrap() > 0.0, "me still falls: {me}");
        assert_eq!(ball(&r).unwrap()[5].as_f64(), Some(0.0));
        p.apply(&[json!({"physics": "freeze", "all": true, "on": false})]);
        let b = ball(&report(&mut p, 0.0)).unwrap();
        assert_eq!(b[5].as_f64(), Some(-30.0), "the velocity set while frozen: {b}");
        assert!(!p.apply(&[json!({"physics": "freeze", "ids": ["nobody"]})]).is_empty());
    }

    #[test]
    fn history_restores_time_and_frozen_bodies() {
        let mut p = falling();
        let mut h = History::default();
        h.keep(0, &p, None);
        let fx = vec![json!({"physics": "freeze", "ids": [1]}), json!({"physics": "time", "scale": 0.5})];
        p.tick(1.0 / 60.0);
        p.apply(&fx);
        h.keep(1, &p, Some((1.0 / 60.0, fx)));
        let mut back = h.restore(1).unwrap();
        for _ in 0..10 {
            assert_eq!(back.tick(1.0 / 60.0), p.tick(1.0 / 60.0));
        }
        back.apply(&[json!({"physics": "freeze", "all": true, "on": false})]);
        p.apply(&[json!({"physics": "freeze", "all": true, "on": false})]);
        for _ in 0..10 {
            assert_eq!(back.tick(1.0 / 60.0), p.tick(1.0 / 60.0));
        }
    }

    #[test]
    fn snapshots_restore_the_world_and_report_what_changed() {
        let mut p = falling();
        for _ in 0..10 {
            report(&mut p, 1.0 / 60.0);
        }
        p.apply(&[json!({"physics": "snapshot", "name": "a"})]);
        let at = ball(&report(&mut p, 0.0)).unwrap();
        for _ in 0..30 {
            report(&mut p, 1.0 / 60.0);
        }
        p.apply(&[json!({"physics": "add", "id": "late", "shape": "ball", "radius": 1})]);
        assert!(p.apply(&[json!({"physics": "restore", "name": "a"})]).is_empty());
        let r = report(&mut p, 0.0);
        assert_eq!(ball(&r).unwrap(), at, "back where it was");
        assert_eq!(r["gone"], json!(["late"]));
        assert!(!p.apply(&[json!({"physics": "restore", "name": "b"})]).is_empty(), "no such snapshot");
        p.apply(&[json!({"physics": "forget", "name": "a"})]);
        assert!(!p.apply(&[json!({"physics": "restore", "name": "a"})]).is_empty(), "forgotten");
    }

    #[test]
    fn a_snapshot_keeps_no_queued_moves_and_a_restore_keeps_this_updates() {
        let mut p = falling();
        p.apply(&[
            json!({"physics": "add", "id": "me", "type": "character", "shape": "ball", "radius": 5, "pos": [50, 0]}),
            json!({"physics": "move", "id": "me", "by": [1, 0]}),
            json!({"physics": "snapshot", "name": "a"}),
        ]);
        report(&mut p, 1.0 / 60.0);
        p.apply(&[json!({"physics": "restore", "name": "a"})]);
        assert!(report(&mut p, 1.0 / 60.0).get("moves").is_none(), "the snapshot's queued move is not run again");
        p.apply(&[json!({"physics": "move", "id": "me", "by": [1, 0]}), json!({"physics": "restore", "name": "a"})]);
        assert!(report(&mut p, 1.0 / 60.0).get("moves").is_some(), "a move sent before the restore still runs");
    }

    /// A game sends `record` with the world, before the bodies: a rewind as far back as it goes
    /// lands on a world that has them.
    #[test]
    fn a_rewind_to_the_start_keeps_bodies_added_after_record() {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world", "gravity": [0, 100]}),
            json!({"physics": "record", "seconds": 3}),
            json!({"physics": "add", "id": 1, "shape": "ball", "radius": 5, "pos": [0, 0]}),
        ]);
        for _ in 0..30 {
            report(&mut p, 1.0 / 60.0);
        }
        p.apply(&[json!({"physics": "rewind", "seconds": 3, "speed": 10})]);
        let mut last = Value::Null;
        for _ in 0..20 {
            last = report(&mut p, 1.0 / 60.0);
            if last["rewind"] == "done" {
                break;
            }
        }
        assert_eq!(last["rewind"], "done");
        assert_eq!(ball(&last).unwrap()[2].as_f64(), Some(0.0), "the ball is back where it started: {last}");
        assert!(last.get("gone").is_none(), "nothing is gone: {last}");
    }

    #[test]
    fn a_rewind_plays_back_and_lands_on_the_world_it_left() {
        let dt = 1.0 / 60.0;
        let mut p = world2();
        assert!(!p.apply(&[json!({"physics": "rewind", "seconds": 1})]).is_empty(), "nothing recorded yet");
        p.apply(&[json!({"physics": "record", "seconds": 3})]);
        let mut at30 = None;
        let mut path = Vec::new();
        for step in 1..=60 {
            if step == 20 {
                p.apply(&[json!({"physics": "push", "id": 1, "impulse": [800, 0]})]);
            }
            let r = report(&mut p, dt);
            path.push(ball(&r));
            if step == 30 {
                at30 = Some(p.clone());
            }
        }
        // 0.5 s back is the checkpoint at step 30; at speed 2 it takes about 15 ticks.
        p.apply(&[json!({"physics": "rewind", "seconds": 0.5, "speed": 2})]);
        let mut left = Vec::new();
        let mut done = false;
        for _ in 0..40 {
            let r = report(&mut p, dt);
            match &r["rewind"] {
                Value::String(s) if s == "done" => {
                    done = true;
                    break;
                }
                Value::Number(n) => left.push(n.as_f64().unwrap()),
                other => panic!("rewind {other} in {r}"),
            }
            // On its way back the ball passes where it was.
            let b = ball(&r).unwrap();
            assert!(path.iter().flatten().any(|q| q[1] == b[1] && q[2] == b[2]), "{b} is a recorded place");
        }
        assert!(done, "it lands");
        assert!(left.len() >= 12 && left.len() <= 16, "{left:?}");
        assert!(left.windows(2).all(|w| w[1] < w[0]), "counts down: {left:?}");
        // From there the world goes on exactly as it did from step 30.
        let mut reference = at30.unwrap();
        for _ in 0..30 {
            let (a, b) = (ball(&report(&mut p, dt)), ball(&report(&mut reference, dt)));
            assert_eq!(a, b);
        }
        p.apply(&[json!({"physics": "record", "seconds": 0})]);
        assert!(!p.apply(&[json!({"physics": "rewind", "seconds": 1})]).is_empty(), "recording off");
    }

    /// Where body `id` is and how fast it goes, from the last report that had it.
    fn track(p: &mut Physics, ticks: usize, ids: &[&str]) -> (std::collections::BTreeMap<String, Value>, Vec<Value>) {
        let mut last = std::collections::BTreeMap::new();
        let mut spent = Vec::new();
        for _ in 0..ticks {
            let r = report(p, 1.0 / 60.0);
            for b in r.get("bodies").and_then(|b| b.as_array()).into_iter().flatten() {
                if let Some(id) = b[0].as_str().filter(|id| ids.contains(id)) {
                    last.insert(id.to_string(), b.clone());
                }
            }
            if let Some(s) = r.get("spent").and_then(|s| s.as_array()) {
                spent.extend(s.iter().cloned());
            }
        }
        (last, spent)
    }

    fn at(b: &std::collections::BTreeMap<String, Value>, id: &str, i: usize) -> f64 {
        b.get(id).map_or(f64::NAN, |b| b[i].as_f64().unwrap())
    }

    /// A pull draws a ball in (one past its radius stays put), a swirl turns one around
    /// its axis, a wind blows only the layers it names, and a field with a life ends and
    /// is reported in `spent` once.
    #[test]
    fn force_fields_pull_swirl_and_blow() {
        let mut p = Physics::default();
        let ball = |id: &str, pos: [f64; 3], layer: u32| json!({"physics": "add", "id": id, "shape": "ball", "radius": 0.5, "pos": pos, "layers": [layer]});
        let fx = vec![
            json!({"physics": "world", "dim": 3}),
            ball("in", [5.0, 0.0, 0.0], 0),
            ball("out", [25.0, 0.0, 0.0], 0),
            ball("turn", [60.0, 0.0, 3.0], 0),
            ball("sail", [-40.0, 0.0, 0.0], 2),
            ball("stay", [-40.0, 0.0, 10.0], 0),
            json!({"physics": "field", "id": "hole", "kind": "pull", "at": [0, 0, 0], "radius": 20, "strength": 10, "falloff": "none"}),
            json!({"physics": "field", "id": "twister", "kind": "swirl", "at": [60, 0, 0], "radius": 5, "strength": 4, "axis": [0, 1, 0], "life": 0.5}),
            json!({"physics": "field", "id": "gale", "kind": "wind", "dir": [0, 0, 2], "strength": 6, "layers": [2]}),
        ];
        assert!(p.apply(&fx).is_empty());
        let (b, spent) = track(&mut p, 30, &["in", "out", "turn", "sail", "stay"]);
        assert!((at(&b, "in", 1) - (5.0 - 0.5 * 10.0 * 0.25)).abs() < 0.2, "pulled in at 10 m/s²: {b:?}");
        assert!(!b.contains_key("out") || (at(&b, "out", 1) - 25.0).abs() < 1e-4, "out of reach: {b:?}");
        // Around +y from +z is +x: 4 m/s² at 0.4 strength (3 m of 5) for half a second; no lift.
        assert!((at(&b, "turn", 8) - 0.8).abs() < 0.05 && at(&b, "turn", 9).abs() < 1e-4, "swirled: {b:?}");
        assert!(at(&b, "sail", 10) > 2.5, "blown along z: {b:?}");
        assert!(!b.contains_key("stay") || at(&b, "stay", 10).abs() < 1e-4, "other layers keep still: {b:?}");
        assert_eq!(spent, vec![json!("twister")]);
        let v = at(&b, "turn", 8);
        let (b, spent) = track(&mut p, 10, &["turn"]);
        assert!(spent.is_empty());
        assert!(!b.contains_key("turn") || (at(&b, "turn", 8) - v).abs() < 1e-3, "no swirl once spent: {b:?}");
    }

    /// A field changed by id keeps what it was not told; `off` stops it; a snapshot taken
    /// before a field started brings the world back without it. 2D: a swirl turns +x toward +y.
    #[test]
    fn force_fields_change_stop_and_restore() {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world"}),
            json!({"physics": "add", "id": "a", "shape": "ball", "radius": 1, "pos": [10, 0]}),
            json!({"physics": "snapshot", "name": "before"}),
            json!({"physics": "field", "id": "f", "kind": "swirl", "at": [0, 0], "strength": 100, "radius": 50}),
        ]);
        let (b, _) = track(&mut p, 10, &["a"]);
        assert!(at(&b, "a", 5) > 5.0, "turns toward +y: {b:?}");
        // Moving it keeps its kind and strength: now a is past the middle, so it turns the other way.
        p.apply(&[json!({"physics": "set", "id": "a", "vel": [0, 0]}), json!({"physics": "field", "id": "f", "at": [20, 0]})]);
        let (b, _) = track(&mut p, 10, &["a"]);
        assert!(at(&b, "a", 5) < -5.0, "turns toward -y: {b:?}");
        p.apply(&[json!({"physics": "set", "id": "a", "vel": [0, 0]}), json!({"physics": "field", "id": "f", "off": true})]);
        let (b, _) = track(&mut p, 10, &["a"]);
        assert!(!b.contains_key("a") || at(&b, "a", 5).abs() < 1e-4, "off: {b:?}");
        p.apply(&[json!({"physics": "field", "id": "f", "kind": "pull", "at": [0, 0], "strength": 100}), json!({"physics": "restore", "name": "before"})]);
        let (b, _) = track(&mut p, 10, &["a"]);
        assert!(at(&b, "a", 1) == 10.0, "the restored world has no field: {b:?}");
        for bad in [
            json!({"physics": "field", "id": "x", "kind": "gust", "strength": 1}),
            json!({"physics": "field", "id": "x", "kind": "wind", "strength": 1}),
            json!({"physics": "field", "id": "x", "kind": "pull", "strength": 1}),
            json!({"physics": "field", "kind": "pull", "at": [0, 0], "strength": 1}),
            json!({"physics": "field", "id": "x", "kind": "pull", "at": [0, 0]}),
            json!({"physics": "field", "id": "x", "kind": "pull", "at": [0, 0], "strength": 1, "radius": -1}),
            json!({"physics": "field", "id": "x", "kind": "pull", "at": [0, 0], "strength": 1, "falloff": "cubic"}),
        ] {
            assert!(!p.apply(&[bad.clone()]).is_empty(), "{bad}");
        }
    }

    /// A weld holds two bodies at the turn they had when joined: two boxes turned 0.5
    /// radians apart stay so, and a weld that holds only their weight doesn't break.
    #[test]
    fn welds_keep_the_turn_bodies_have() {
        let mut p = Physics::default();
        assert!(p.apply(&[
            json!({"physics": "world", "dim": 3, "gravity": [0, -10, 0]}),
            json!({"physics": "add", "id": "a", "type": "fixed", "shape": "box", "size": [1, 1, 1], "pos": [0, 5, 0]}),
            json!({"physics": "add", "id": "b", "shape": "box", "size": [1, 1, 1], "pos": [0, 4, 0], "rot": 0.5}),
            json!({"physics": "joint", "id": "w", "kind": "fixed", "a": "a", "b": "b", "anchor-a": [0, -0.5, 0], "anchor-b": [0, 0.5, 0], "break-force": 20}),
        ])
        .is_empty());
        let mut last = Value::Null;
        let mut broken = Vec::new();
        for _ in 0..60 {
            let r = report(&mut p, 1.0 / 60.0);
            if let Some(b) = r.get("bodies").and_then(|b| b.as_array()).and_then(|b| b.iter().find(|b| b[0] == "b")) {
                last = b.clone();
            }
            broken.extend(r.get("broken").and_then(|b| b.as_array()).cloned().unwrap_or_default());
        }
        assert!(broken.is_empty(), "held");
        // A turn of 0.5 about y: the quaternion's y is sin(0.25).
        assert!(last.is_null() || (last[5].as_f64().unwrap() - 0.25f64.sin()).abs() < 1e-3, "kept its turn: {last}");
    }

    #[test]
    fn clear_and_reset_drop_the_world() {
        let mut p = world2();
        assert!(p.apply(&[json!({"physics": "clear"})]).is_empty());
        assert!(p.tick(1.0 / 60.0).is_none(), "no world after clear");
        let mut p = world2();
        p.reset();
        assert!(p.tick(1.0 / 60.0).is_none(), "no world after reset");
    }

    #[test]
    fn only_physics_effects_with_an_op_are_applied() {
        assert!(Physics::is_effect(&json!({"physics": "add"})));
        assert!(!Physics::is_effect(&json!({"physics": 1})));
        assert!(!Physics::is_effect(&json!({"sound": "add"})));
        let mut p = Physics::default();
        assert!(p.apply(&[json!({"physics": true, "id": 1})]).is_empty());
        assert!(p.tick(0.0).is_none(), "not a physics effect, so no world was made");
    }

    #[test]
    fn rows_write_tiny_and_non_finite_numbers_as_zero() {
        let row = Out::row(|o| o.nums(&[1e-7, -1e-7, 1e-6, 2e-6, -0.5, f32::NAN, f32::INFINITY]));
        assert_eq!(row, "[0,0,0.000001,0.000002,-0.5,0,0]");
    }
}
#[cfg(test)]
mod world_tests;
