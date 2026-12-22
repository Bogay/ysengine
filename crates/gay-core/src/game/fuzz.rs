//! What `gay fuzz` (crates/gay/src/tools/fuzz.rs) needs of a game on top of rollback's `snap` and
//! `load`: the rest of what the next update depends on, and a look through the state for numbers
//! that are not numbers.

use super::*;

/// What [`Game::snap`] leaves out and the next update still depends on: the save slots, and the
/// requests waiting for the next input's answers. Rollback has no use for them (online games have
/// no saves, files or picks), but a fuzz run that goes back to a kept tick must put them back, or
/// the run differs from a replay of its inputs.
#[derive(Clone, Debug)]
pub struct Rest {
    slots: Map<String, Value>,
    picks: Vec<Value>,
    fs_requests: Vec<Value>,
    load_requests: Vec<String>,
    init_volume: Vec<Value>,
}

impl Rest {
    /// Roughly the bytes this holds (its JSON's length), for a memory budget.
    pub fn bytes(&self) -> usize {
        let len = |v: &[Value]| v.iter().map(|e| e.to_string().len()).sum::<usize>();
        self.slots.iter().map(|(k, v)| k.len() + v.to_string().len()).sum::<usize>()
            + len(&self.picks)
            + len(&self.fs_requests)
            + len(&self.init_volume)
            + self.load_requests.iter().map(String::len).sum::<usize>()
    }
}

impl Game {
    /// The part of this tick that `snap` does not keep (see [`Rest`]).
    pub fn rest(&self) -> Rest {
        Rest {
            slots: self.saves.slots.clone(),
            picks: self.picks.clone(),
            fs_requests: self.fs_requests.clone(),
            load_requests: self.load_requests.clone(),
            init_volume: self.init_volume.clone(),
        }
    }

    /// After `load(id)`: put back what `rest` kept at that tick, forget the error and the file
    /// events of the ticks since, and draw the view again, so the next update runs as it did the
    /// first time. Saves go to memory only from here on.
    pub fn set_rest(&mut self, rest: &Rest) {
        self.saves.dir = None;
        self.saves.slots = rest.slots.clone();
        self.picks = rest.picks.clone();
        self.fs_requests = rest.fs_requests.clone();
        self.load_requests = rest.load_requests.clone();
        self.init_volume = rest.init_volume.clone();
        self.fs_events.clear();
        self.error = None;
        self.state_cache = None;
        self.render();
    }

    /// The numbers in the state that are NaN or infinite, as (path, number), at most `max` of
    /// them. It walks the YS values: the state as JSON (`state`) has null in their place.
    pub fn bad_numbers(&mut self, max: usize) -> Vec<(String, f64)> {
        let mut found = Vec::new();
        if !self.has_state || max == 0 {
            return found;
        }
        if let Ok(v) = self.ys.ysc().call_values("engine-get-state", &[]) {
            let mut path = Vec::new();
            bad_in(&v, &mut path, &mut found, max);
        }
        found
    }
}

/// One step of a path into the state, as a game would write it.
fn step_name(k: &YscValue) -> String {
    match k {
        YscValue::Str(s) | YscValue::Kw(s) | YscValue::Sym(s) => s.to_string(),
        YscValue::Int(i) => i.to_string(),
        YscValue::Float(f) => f.to_string(),
        YscValue::Bool(b) => b.to_string(),
        _ => "?".to_string(),
    }
}

fn bad_in(v: &YscValue, path: &mut Vec<String>, found: &mut Vec<(String, f64)>, max: usize) {
    if found.len() >= max {
        return;
    }
    match v {
        YscValue::Float(f) if !f.is_finite() => found.push((path.join("."), *f)),
        YscValue::Map(m) => {
            for (k, child) in m.iter() {
                path.push(step_name(k));
                bad_in(child, path, found, max);
                path.pop();
            }
        }
        YscValue::Vec(items) => {
            for (i, child) in items.iter().enumerate() {
                path.push(i.to_string());
                bad_in(child, path, found, max);
                path.pop();
            }
        }
        YscValue::List(l) => {
            for (i, child) in l.as_slice().iter().enumerate() {
                path.push(i.to_string());
                bad_in(child, path, found, max);
                path.pop();
            }
        }
        YscValue::Set(s) => {
            for child in s.iter() {
                path.push("#".to_string());
                bad_in(child, path, found, max);
                path.pop();
            }
        }
        YscValue::Atom(a) => bad_in(&a.borrow(), path, found, max),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game that saves, loads a slot, picks and reads a file on keys, and writes every answer
    /// it gets into its state.
    const GAME: &str = r#"!ys-0
defn config()::
  title: Rest

defn init(env)::
  n: 0
  heard: []

defn update(s in):
  heard =: vector(get(in "load") get(in "fs") get(in "picks"))
  s =: assoc(s "n" (s.n + 1) "heard" conj(s.heard heard))
  cond:
    in.keys.a: fx(s {"save" {"n" s.n} "slot" "main"} {"load" "main"})
    in.keys.b: fx(s {"pick" vector(1 1) "tag" "t"} {"fs" "read" "id" "f" "path" "main.ys" "as" "text"})
    in.keys.c: fx(s {"load" "main"})
    else: s

defn view(s): vector()
"#;

    fn open(name: &str) -> (std::path::PathBuf, Game) {
        let dir = std::env::temp_dir().join(format!("gay-rest-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ys"), GAME).unwrap();
        let game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        (dir, game)
    }

    /// Run the keys, one update each, answering as a headless step does; the state after each.
    fn play(game: &mut Game, keys: &str) -> Vec<Value> {
        keys.chars()
            .map(|k| {
                let mut input = json!({"dt": 0.0, "keys": {k.to_string(): true}});
                game.answer_fs(&mut input);
                game.answer_load(&mut input);
                game.update(&input);
                assert!(game.error.is_none(), "{:?}", game.error);
                let mut s = game.state().clone();
                // What waits for the next input is part of where the game is.
                s["waiting"] = json!([game.picks, game.fs_requests, game.load_requests]);
                s
            })
            .collect()
    }

    #[test]
    fn going_back_to_a_kept_tick_plays_out_as_the_first_time() {
        let (dir, mut game) = open("back");
        game.snap(0).unwrap();
        let start = game.rest();
        let first = play(&mut game, "abcxacbx");
        // The slot was saved, loaded and seen; the file and the pick were asked for.
        assert_eq!(first[1]["heard"][1][0], json!({"main": {"n": 1}}), "{}", first[1]);
        assert!(first[2]["heard"][2][1]["f"]["text"].as_str().is_some_and(|t| t.contains("defn update")), "{}", first[2]);
        assert_eq!(first[1]["waiting"][0][0]["tag"], "t");

        // Another run in between leaves its save, its requests and an error behind.
        game.load(0).unwrap();
        game.set_rest(&start);
        play(&mut game, "xxab");
        game.error = Some("left over".into());
        game.load(0).unwrap();
        game.set_rest(&start);
        assert!(game.error.is_none() && game.saves.slots.is_empty());
        assert_eq!(play(&mut game, "abcxacbx"), first);

        // A freshly opened game agrees: this is what a replay of the inputs sees.
        let (dir2, mut fresh) = open("fresh");
        assert_eq!(play(&mut fresh, "abcxacbx"), first);

        // A tick kept in the middle, with a pick, a file and a slot still to answer.
        game.load(0).unwrap();
        game.set_rest(&start);
        play(&mut game, "abca");
        play(&mut game, "b");
        game.snap(1).unwrap();
        let middle = game.rest();
        assert!(middle.bytes() > 0);
        let tail = play(&mut game, "cbx");
        play(&mut game, "aaaa");
        game.load(1).unwrap();
        game.set_rest(&middle);
        assert_eq!(play(&mut game, "cbx"), tail);
        // Without the rest, the same ticks hear other answers.
        game.load(1).unwrap();
        assert_ne!(play(&mut game, "cbx"), tail);
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(dir2);
    }

    #[test]
    fn numbers_that_are_not_numbers_are_found_by_their_path() {
        let (dir, mut game) = open("nan");
        assert!(game.bad_numbers(8).is_empty());
        game.console("{\"n\" 1 \"heard\" vector() \"a\" {\"b\" vector(1.5 sqrt(-1.0))} \"best\" (1.0e308 * 10.0)}", true).unwrap();
        let found = game.bad_numbers(8);
        let paths: Vec<&str> = found.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths.len(), 2, "{found:?}");
        assert!(paths.contains(&"a.b.1") && paths.contains(&"best"), "{found:?}");
        assert!(found.iter().any(|(p, n)| p == "a.b.1" && n.is_nan()) && found.iter().any(|(p, n)| p == "best" && n.is_infinite()));
        assert_eq!(game.bad_numbers(1).len(), 1);
        // The JSON state can't tell: it has null there.
        assert!(game.state()["a"]["b"][1].is_null());
        let _ = std::fs::remove_dir_all(dir);
    }
}
