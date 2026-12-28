//! Tests that pin the numbers of force fields and the character controller (world/fields.rs, world/character.rs),
//! written for the mutants `cargo xtask mutants` found no test caught.

use super::*;
use serde_json::json;

fn report(p: &mut Physics, dt: f64) -> Value {
    serde_json::from_str(&p.tick(dt).unwrap()).unwrap()
}

/// The velocity of a unit ball at `pos` moving at `vel` after one step of `dt` in a
/// world without gravity and with `field`.
fn kick(field: Value, pos: [f32; 2], vel: [f32; 2], dt: f64) -> [f64; 2] {
    let mut p = Physics::default();
    let mut f = field;
    f["physics"] = json!("field");
    f["id"] = json!("f");
    p.apply(&[
        json!({"physics": "world", "gravity": [0, 0]}),
        json!({"physics": "add", "id": "b", "shape": "ball", "radius": 0.5, "pos": pos, "vel": vel}),
        f,
    ]);
    let r = report(&mut p, dt);
    let b = r["bodies"].as_array().unwrap().iter().find(|b| b[0] == "b").cloned().unwrap_or(json!(["b", pos[0], pos[1], 0, vel[0], vel[1], 0]));
    [b[4].as_f64().unwrap(), b[5].as_f64().unwrap()]
}

fn close(got: [f64; 2], want: [f64; 2]) {
    assert!((got[0] - want[0]).abs() < 1e-4 && (got[1] - want[1]).abs() < 1e-4, "{got:?} != {want:?}");
}

#[test]
fn wind_falls_off_with_distance_and_drag_slows() {
    let wind = |extra: Value| {
        let mut f = json!({"kind": "wind", "dir": [2, 0], "strength": 6});
        f.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        f
    };
    close(kick(wind(json!({})), [0.0, 0.0], [0.0, 0.0], 0.1), [0.6, 0.0]);
    // 4 from the middle of a radius of 10: linear 0.6, smooth 0.6 * 0.6 * (3 - 1.2), none 1.
    close(kick(wind(json!({"radius": 10})), [4.0, 0.0], [0.0, 0.0], 0.1), [0.36, 0.0]);
    close(kick(wind(json!({"radius": 10, "falloff": "smooth"})), [0.0, -4.0], [0.0, 0.0], 0.1), [0.3888, 0.0]);
    close(kick(wind(json!({"radius": 10, "falloff": "none"})), [4.0, 0.0], [0.0, 0.0], 0.1), [0.6, 0.0]);
    close(kick(wind(json!({"radius": 10})), [10.0, 0.0], [0.0, 0.0], 0.1), [0.0, 0.0]);
    // Drag takes velocity * drag off the push: 2 + (6 - 2 * 1) * 0.1.
    close(kick(wind(json!({"drag": 1})), [0.0, 0.0], [2.0, 1.0], 0.1), [2.4, 0.9]);
}

#[test]
fn a_pull_draws_toward_its_middle() {
    let pull = json!({"kind": "pull", "at": [0, 0], "strength": 10, "radius": 10});
    // 5 away, so half strength, along -(3, 4) / 5.
    close(kick(pull.clone(), [3.0, 4.0], [0.0, 0.0], 0.1), [-0.3, -0.4]);
    close(kick(pull.clone(), [0.0, 0.0], [1.0, 0.0], 0.1), [1.0, 0.0]);
    close(kick(pull, [6.0, 8.0], [0.0, 0.0], 0.1), [0.0, 0.0]);
}

#[test]
fn a_swirl_turns_draws_in_and_lifts_within_its_height() {
    // 2D: the axis is up (-y); a body at +x turns toward +y, `in` draws it toward the axis
    // and `lift` moves it along the axis.
    let swirl = json!({"kind": "swirl", "at": [0, 0], "strength": 2, "in": 1, "lift": 3, "height": 5});
    close(kick(swirl.clone(), [4.0, -2.0], [0.0, 0.0], 0.1), [-0.1, -0.1]);
    close(kick(swirl.clone(), [4.0, 2.0], [0.0, 0.0], 0.1), [0.0, 0.0]);
    close(kick(swirl.clone(), [4.0, -6.0], [0.0, 0.0], 0.1), [0.0, 0.0]);
    close(kick(swirl, [0.0, -2.0], [0.0, 0.0], 0.1), [0.0, 0.0]);
}

#[test]
fn fields_grow_in_and_fade_out() {
    let speeds = |f: Value| {
        let mut p = Physics::default();
        let mut f = f;
        f["physics"] = json!("field");
        f["id"] = json!("f");
        p.apply(&[json!({"physics": "world", "gravity": [0, 0]}), json!({"physics": "add", "id": "b", "shape": "ball", "radius": 0.5}), f]);
        let mut v = Vec::new();
        let mut spent = Vec::new();
        for _ in 0..12 {
            let r = report(&mut p, 0.1);
            let b = r["bodies"].as_array().and_then(|bs| bs.iter().find(|b| b[0] == "b").cloned());
            v.push(b.map_or(*v.last().unwrap_or(&0.0), |b| b[4].as_f64().unwrap()));
            spent.push(r.get("spent").is_some());
        }
        (v, spent)
    };
    // Grows over 0.4 s: no push at age 0, then a quarter, a half...
    let (v, _) = speeds(json!({"kind": "wind", "dir": [1, 0], "strength": 10, "grow": 0.4}));
    let steps: Vec<f64> = v.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(v[0].abs() < 1e-6, "{v:?}");
    for (got, want) in steps.iter().zip([0.25, 0.5, 0.75, 1.0, 1.0]) {
        assert!((got - want).abs() < 1e-3, "{steps:?}");
    }
    // Lives 1 s and fades over its last 0.5 s, then is spent.
    let (v, spent) = speeds(json!({"kind": "wind", "dir": [1, 0], "strength": 10, "life": 1, "fade": 0.5}));
    assert!((v[9] - 8.0).abs() < 1e-3 && (v[11] - 8.0).abs() < 1e-3, "{v:?}");
    assert!((v[6] - v[5] - 0.8).abs() < 1e-3, "{v:?}");
    assert_eq!(spent.iter().filter(|s| **s).count(), 1, "{spent:?}");
}

#[test]
fn field_settings_from_zero_up() {
    let mut p = Physics::default();
    p.apply(&[json!({"physics": "world"})]);
    for (k, ok) in [("drag", true), ("grow", true), ("fade", true)] {
        let good = p.apply(&[json!({"physics": "field", "id": "f", "kind": "pull", "at": [0, 0], "strength": 1, k: 0.5})]);
        assert_eq!(good.is_empty(), ok, "{k}: {good:?}");
        let bad = p.apply(&[json!({"physics": "field", "id": "f", "kind": "pull", "at": [0, 0], "strength": 1, k: -0.5})]);
        assert!(bad[0].contains("from 0 up"), "{k}: {bad:?}");
    }
}

fn hero_y(p: &mut Physics) -> f64 {
    p.apply(&[json!({"physics": "set", "id": "hero"})]);
    let r = report(p, 0.0);
    r["bodies"].as_array().unwrap().iter().find(|b| b[0] == "hero").unwrap()[2].as_f64().unwrap()
}

/// One move of `by` off a floor whose top is at 45 onto one 2 lower, with `snap` keys.
fn step_down(snap: Value) -> (f64, bool) {
    let mut p = Physics::default();
    p.apply(&[
        json!({"physics": "world", "gravity": [0, 0], "unit": 10}),
        json!({"physics": "add", "id": "high", "type": "fixed", "pos": [-25, 50], "shape": "box", "size": [50, 10]}),
        json!({"physics": "add", "id": "low", "type": "fixed", "pos": [50, 52], "shape": "box", "size": [100, 10]}),
        json!({"physics": "add", "id": "hero", "type": "character", "pos": [-10, 34.95], "shape": "box", "size": [10, 20]}),
    ]);
    report(&mut p, 1.0 / 60.0);
    let mut m = json!({"physics": "move", "id": "hero", "by": [20, 0]});
    if !snap.is_null() {
        m["snap"] = snap;
    }
    p.apply(&[m]);
    let r = report(&mut p, 1.0 / 60.0);
    let down = r["moves"][0][1] == json!(true);
    (hero_y(&mut p), down)
}

#[test]
fn characters_snap_down_small_drops() {
    let (y, down) = step_down(Value::Null);
    assert!(down && (y - 37.0).abs() < 0.2, "a fifth of its height snaps: {y} {down}");
    let (y, down) = step_down(json!(3));
    assert!(down && (y - 37.0).abs() < 0.2, "{y} {down}");
    for off in [json!(false), json!(1), json!(0)] {
        let (y, down) = step_down(off.clone());
        assert!(!down && (y - 34.95).abs() < 0.2, "snap {off}: {y} {down}");
    }
}

#[test]
fn slope_sets_how_steep_a_floor_can_be() {
    for (slope, floor) in [(None, true), (Some(0.9), true), (Some(0.5), false)] {
        let mut p = Physics::default();
        p.apply(&[
            json!({"physics": "world", "gravity": [0, 100], "unit": 10}),
            json!({"physics": "add", "id": "hero", "type": "character", "pos": [0, 0], "shape": "box", "size": [10, 20]}),
            json!({"physics": "add", "id": "ramp", "type": "fixed", "pos": [0, 60], "rot": 0.7, "shape": "box", "size": [300, 20]}),
        ]);
        report(&mut p, 1.0 / 60.0);
        let mut t = Value::Null;
        for _ in 0..60 {
            let mut m = json!({"physics": "move", "id": "hero", "by": [0, 3]});
            if let Some(s) = slope {
                m["slope"] = json!(s);
            }
            p.apply(&[m]);
            t = report(&mut p, 1.0 / 60.0)["moves"][0].clone();
        }
        assert_eq!(t[1], json!(floor), "slope {slope:?}: {t}");
        assert_eq!(t[3] == json!(true) || t[4] == json!(true), !floor, "a too-steep ramp is a wall ({slope:?}): {t}");
    }
}

/// The crate's speed after a character with `push` runs 10 into it.
fn shove(push: Option<f64>, dt: f64) -> f64 {
    let mut p = Physics::default();
    p.apply(&[
        json!({"physics": "world", "gravity": [0, 0], "unit": 10}),
        json!({"physics": "add", "id": "hero", "type": "character", "pos": [0, 0], "shape": "box", "size": [10, 20]}),
        json!({"physics": "add", "id": "crate", "pos": [20, 0], "shape": "box", "size": [10, 20]}),
    ]);
    report(&mut p, dt);
    let mut m = json!({"physics": "move", "id": "hero", "by": [20, 0]});
    if let Some(push) = push {
        m["push"] = json!(push);
    }
    p.apply(&[m]);
    let r = report(&mut p, dt);
    r["bodies"].as_array().unwrap().iter().find(|b| b[0] == "crate").map_or(0.0, |b| b[4].as_f64().unwrap())
}

#[test]
fn push_shoves_with_the_characters_mass_and_what_was_left_of_the_move() {
    assert_eq!(shove(None, 1.0 / 60.0), 0.0);
    assert_eq!(shove(Some(0.0), 1.0 / 60.0), 0.0);
    let v = shove(Some(1.0), 1.0 / 60.0);
    assert!(v > 0.0, "{v}");
    assert!((shove(Some(2.0), 1.0 / 60.0) / v - 2.0).abs() < 0.02, "twice the mass, twice the shove");
    assert!((shove(Some(1.0), 1.0 / 30.0) / v - 0.5).abs() < 0.02, "the same move over twice the time");
}

/// A character on a floor at 45 moves `by` toward a ramp too steep to walk (slope 0.5).
fn into_steep_ramp(by: [f64; 2]) -> (Value, Value, f64) {
    let mut p = Physics::default();
    p.apply(&[
        json!({"physics": "world", "gravity": [0, 0], "unit": 10}),
        json!({"physics": "add", "id": "floor", "type": "fixed", "pos": [0, 50], "shape": "box", "size": [200, 10]}),
        json!({"physics": "add", "id": "ramp", "type": "fixed", "pos": [30, 45], "rot": 1.2, "shape": "box", "size": [60, 10]}),
        json!({"physics": "add", "id": "hero", "type": "character", "pos": [0, 34.95], "shape": "box", "size": [10, 20]}),
    ]);
    report(&mut p, 1.0 / 60.0);
    p.apply(&[json!({"physics": "move", "id": "hero", "by": by, "slope": 0.5})]);
    let r = report(&mut p, 1.0 / 60.0);
    let hero = r["bodies"].as_array().unwrap().iter().find(|b| b[0] == "hero").unwrap().clone();
    (r["moves"][0].clone(), hero, hero_y(&mut p))
}

#[test]
fn a_wall_never_lifts_a_walk_but_a_jump_slides_up_it() {
    let (t, hero, y) = into_steep_ramp([20.0, 0.0]);
    assert!((y - 34.95).abs() < 0.01, "walking into it stays on the floor: {y}");
    let x = hero[1].as_f64().unwrap();
    assert!(x > 10.0 && x < 14.0, "stops at the ramp: {hero}");
    assert_eq!((t[1].clone(), t[4].clone()), (json!(true), json!(true)), "on the floor, against a wall: {t}");
    // A kinematic character's speed is its move over the step.
    assert!((hero[4].as_f64().unwrap() - x * 60.0).abs() < 0.5, "{hero}");
    let (t, _, y) = into_steep_ramp([20.0, -10.0]);
    assert!(y < 34.0 && y > 24.95, "a jump goes up, sliding along the ramp: {y}");
    assert_eq!(t[1], json!(false), "{t}");
}
