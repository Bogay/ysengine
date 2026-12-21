//! The physics world in `gay test` (#353): `test-init`, `test-step` and the
//! other helpers in src/test-game.ys run a game's `physics` effects on the
//! same Rapier world `shot` and `run` use, so a test can hold a key for 60
//! ticks and read where the hero landed.
//!
//! As in the engine (crates/gay-core/src/game/tick.rs), init's physics
//! effects build the world, and each update first steps it by the input's
//! `dt` and passes its report as `input.physics`, then applies the update's
//! physics effects.
//!
//! Tests are functions of states, so one state can be stepped twice with
//! different input. Each state a helper returns keeps its own copy of the
//! world, found again by the state's identity: stepping `s0` twice starts
//! from the same world both times. A state the test made itself (such as
//! `assoc(s "player-pos" [3 1])`) has no world, so it steps without physics,
//! as every test did before: a test that places things by hand keeps working,
//! where the world would move them back. `test-with-world(s from)` gives it
//! the world of `from`. Only a state that is a map can keep a world.

use gay_physics::Physics;
use gay_ys_host::gay_ys::eval::R;
use gay_ys_host::gay_ys::map::Map;
use gay_ys_host::gay_ys::value::{from_json, to_json, Value as Ys};
use serde_json::Value;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

#[derive(Default)]
struct Worlds {
    /// The states helpers returned (while they are alive) and their worlds.
    by_state: Vec<(Weak<Map>, Physics)>,
    /// The world of the update running, between `step` and `done`, or none
    /// when its state has no world (the test made it).
    running: Option<Physics>,
}

thread_local! {
    static WORLDS: RefCell<Worlds> = RefCell::new(Worlds::default());
}

impl Worlds {
    /// The world that goes with state `s`, if a helper returned it.
    fn of(&self, s: &Ys) -> Option<Physics> {
        let Ys::Map(m) = s else { return None };
        self.by_state.iter().find(|(w, _)| std::ptr::eq(w.as_ptr(), Rc::as_ptr(m))).map(|(_, p)| p.clone())
    }

    /// `world` goes with state `s` from now on; returns the state. Only a
    /// map can keep one. A map that already has a world (update handed back
    /// the state it was given, a constant start state returned twice) keeps
    /// it: the world goes with a copy of the map instead.
    fn keep(&mut self, s: Ys, world: Physics) -> Ys {
        self.by_state.retain(|(w, _)| w.strong_count() > 0);
        let Ys::Map(m) = &s else { return s };
        let m = if self.by_state.iter().any(|(w, _)| std::ptr::eq(w.as_ptr(), Rc::as_ptr(m))) {
            Rc::new((**m).clone())
        } else {
            m.clone()
        };
        self.by_state.push((Rc::downgrade(&m), world));
        Ys::Map(m)
    }
}

/// Forget every world: a new test file starts with none.
pub fn reset() {
    WORLDS.with(|w| *w.borrow_mut() = Worlds::default());
}

/// The effects in `fx`, a YS list.
fn effects(fx: Option<&Ys>) -> Vec<Value> {
    match fx.map(to_json) {
        Some(Value::Array(a)) => a,
        _ => Vec::new(),
    }
}

/// Apply the `physics` effects among `fx` to `world`, as the engine does.
fn apply(world: &mut Physics, fx: &[Value]) {
    for p in world.apply(fx) {
        eprintln!("{p}");
    }
}

/// `engine-test-physics-start(state fx)`: init returned `state` and `fx`; a
/// new world gets fx's physics effects. Returns the state.
pub fn start(a: &[Ys]) -> R<Ys> {
    let mut world = Physics::default();
    apply(&mut world, &effects(a.get(1)));
    Ok(WORLDS.with(|w| w.borrow_mut().keep(a[0].clone(), world)))
}

/// `engine-test-physics-step(state dt)`: an update of `state` begins. Its
/// world steps by `dt` and the report for `input.physics` comes back, or nil
/// when there is no world. A nil `dt` (the test gave its own
/// `input.physics`) leaves the world as it is.
pub fn step(a: &[Ys]) -> R<Ys> {
    let dt = match a.get(1) {
        Some(Ys::Int(i)) => Some(*i as f64),
        Some(Ys::Float(f)) => Some(*f),
        _ => None,
    };
    WORLDS.with(|w| {
        let mut w = w.borrow_mut();
        let mut world = w.of(&a[0]);
        let report = world.as_mut().zip(dt).and_then(|(world, dt)| world.tick(dt));
        w.running = world;
        let report = report.and_then(|r| gay_formats::load::trusted_json(&r).ok());
        Ok(report.map_or(Ys::Nil, |r| from_json(&r)))
    })
}

/// `engine-test-physics-done(state fx)`: the update returned `state` and
/// `fx`; the world gets fx's physics effects and goes with the new state.
/// Returns the state, or a copy of it when it already has a world (see
/// `Worlds::keep`).
pub fn done(a: &[Ys]) -> R<Ys> {
    WORLDS.with(|w| {
        let mut w = w.borrow_mut();
        let state = a[0].clone();
        let fx = effects(a.get(1));
        // A state the test made steps on without a world until its update
        // makes one with a `world` effect (a level loaded in update). The
        // effects before that one would change the world it replaces, which
        // this state never had.
        let (world, fx) = match w.running.take() {
            Some(world) => (Some(world), &fx[..]),
            None => match fx.iter().rposition(|e| e.get("physics").is_some_and(|p| p == "world")) {
                Some(i) => (Some(Physics::default()), &fx[i..]),
                None => (None, &fx[..]),
            },
        };
        Ok(match world {
            Some(mut world) => {
                apply(&mut world, fx);
                w.keep(state, world)
            }
            // A world-less update that hands back a state with a world (a
            // reset to the start state) stays world-less: a copy, unknown.
            None => match &state {
                Ys::Map(m) if w.of(&state).is_some() => Ys::Map(Rc::new((**m).clone())),
                _ => state,
            },
        })
    })
}

/// `engine-test-physics-copy(state from)`: `state` (or a copy of it, when
/// it has a world already) with a copy of the world of `from`. When `from`
/// has none, `state` comes back as it is.
pub fn copy(a: &[Ys]) -> R<Ys> {
    WORLDS.with(|w| {
        let mut w = w.borrow_mut();
        Ok(match w.of(a.get(1).unwrap_or(&Ys::Nil)) {
            Some(world) => w.keep(a[0].clone(), world),
            None => a[0].clone(),
        })
    })
}

#[cfg(test)]
mod tests {
    use gay_core::game::Game;
    use gay_core::save::Saves;
    use crate::testrun::run_file;
    use serde_json::Value;
    use std::path::{Path, PathBuf};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gay-engine-testphys-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("tests")).unwrap();
        d
    }

    /// `test-run` over a game's demo recording ends in the state the engine
    /// reaches on it (what `shot --input --state` writes), bodies included.
    #[test]
    fn test_run_matches_the_engine_on_recordings() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        for name in ["tumble", "gantry"] {
            let dir = root.join("examples/games").join(name);
            let rec = std::fs::read_to_string(dir.join("demo.jsonl")).unwrap();
            let mut lines = rec.lines();
            let head: Value = gay_formats::load::trusted_json(lines.next().unwrap()).unwrap();
            let inputs: Vec<Value> = lines.map(|l| gay_formats::load::trusted_json(l).unwrap()).collect();
            let seed = head["seed"].as_u64().unwrap();
            let mut game = Game::open(&dir, seed, Saves::default()).unwrap();
            for inp in &inputs {
                game.update(inp);
            }
            assert!(game.error.is_none(), "{name}: {:?}", game.error);
            let want = game.state().clone();
            assert!(!want["physics"]["bodies"].as_object().unwrap().is_empty(), "{name} has bodies");

            // The test file returns the state as its only "failure".
            let t = tmp(name);
            let text = serde_json::to_string(&Value::Array(inputs)).unwrap();
            let file = t.join("tests/replay.ys");
            let src = format!(
                "!ys-0\ninputs =: json/load({})\n=>: vector(test-run(test-init({seed}) inputs))\n",
                serde_json::to_string(&text).unwrap()
            );
            std::fs::write(&file, src).unwrap();
            let r = run_file(&dir, &file).unwrap();
            let _ = std::fs::remove_dir_all(&t);
            assert_eq!(r.failures.len(), 1, "{name}: {:?}", r.failures);
            let got: Value = gay_formats::load::trusted_json(&r.failures[0]).unwrap_or_else(|_| panic!("{name}: {}", r.failures[0]));
            assert_eq!(got["physics"], want["physics"], "{name}: the bodies differ");
            assert_eq!(got, want, "{name}: the states differ");
        }
    }

    /// Each state keeps its own world: a state stepped twice starts from the
    /// same world, a state the test changed has none unless test-with-world
    /// gives it one, and a report in the opts replaces the step.
    #[test]
    fn worlds_follow_states() {
        let dir = tmp("states");
        std::fs::write(
            dir.join("main.ys"),
            r#"!ys-0
START =: hash-map("n" 0)
defn init(env):
  w =: phys-world({"gravity" [0 100] "unit" 1})
  b =: phys-add("ball" {"pos" [0 0] "shape" "ball" "radius" 1})
  =>: fx(START w b)
defn update(s in):
  cond:
    get-in(in ["pressed" "p"]): s
    get-in(in ["pressed" "r"]): START
    get-in(in ["pressed" "space"]): fx(phys-sync(s in) phys-impulse("ball" [50 0]))
    else: phys-sync(s in)
defn view(s): -[]
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("tests/worlds.ys"),
            r#"!ys-0
defn y(s): get(phys-body(s "ball") "y")
defn x(s): get(phys-body(s "ball") "x")
s0 =: test-init(1)
a =: test-idle(s0 10)
b =: test-idle(s0 10)
pushed =: test-run(s0 [{"pressed" ["space"]} {} {}])
hand =: test-idle(assoc(a "n" 1) 5)
hand-reset =: test-idle(test-step(assoc(a "n" 5) {"pressed" ["r"]}) 10)
kept =: test-idle(test-with-world(assoc(a "n" 1) a) 5)
fake =: test-step(s0 {"physics" {"dim" 2 "bodies" [["ball" 5 6 0 0 0 0]]}})
after-fake =: test-step(fake {})
paused =: test-run(s0 repeat(10 {"pressed" ["p"]}))
reset =: test-step(a {"pressed" ["r"]})
moved-on =: test-idle(reset 5)
other =: test-init(2)
borrowed =: test-with-world(s0 a)
=>: check(
  truthy("the ball falls" \(_ > 0) y(a))
  expect("stepping s0 again starts from its world" y(b) y(a))
  expect("an impulse moves it" (x(pushed) > 0) true)
  expect("and leaves s0's world alone" y(test-idle(s0 10)) y(a))
  expect("a state the test changed steps without physics" y(hand) y(a))
  expect("even after its update hands back a state with a world" y(hand-reset) nil)
  truthy("test-with-world gives it a copy" \(_ > y(a)) y(kept))
  expect("a report in the opts is used as given" [x(fake) y(fake)] [5 6])
  truthy("and the world was not stepped" \(_ < y(a)) y(after-fake))
  expect("an update that returns its state leaves that state's world alone" y(test-idle(s0 10)) y(a))
  truthy("while its own world moved on" \(_ > y(a)) y(test-idle(paused 10)))
  truthy("a reset to the start state carries a's world on" \(_ > y(a)) y(moved-on))
  expect("and leaves s0's alone" y(test-idle(s0 10)) y(a))
  expect("so does a second test-init" y(test-idle(other 10)) y(a))
  truthy("test-with-world on s0 gives a copy" \(_ > y(a)) y(test-idle(borrowed 5)))
  expect("and s0 keeps its own" y(test-idle(s0 10)) y(a)))
"#,
        )
        .unwrap();
        let r = run_file(&dir, &dir.join("tests/worlds.ys")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r.failures, Vec::<String>::new());
    }

    /// A game without physics sees no input.physics, as before.
    #[test]
    fn no_world_no_report() {
        let dir = tmp("none");
        std::fs::write(dir.join("main.ys"), "!ys-0\ndefn init(env): -{\"p\" 0}\ndefn update(s in): assoc(s \"p\" contains?(in \"physics\"))\ndefn view(s): -[]\n").unwrap();
        std::fs::write(dir.join("tests/a.ys"), "=>: check(expect(\"no report\" test-step(test-init(1) {}).p false))\n").unwrap();
        let r = run_file(&dir, &dir.join("tests/a.ys")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r.failures, Vec::<String>::new());
    }
}
