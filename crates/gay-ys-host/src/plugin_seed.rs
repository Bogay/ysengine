//! The `plugin-seed` rule (crates/gay-ys-host/src/rules.rs): a plugin's code
//! that rolls with the game's own seed. `roll` and the `roll-*` helpers
//! (docs/prelude/rng.md) take `state.seed` and move it on, so a plugin that
//! rolls on the state the game passes it changes every later roll of the
//! game: a spark more, and the loot is another. `roll-on` rolls on a stream
//! of the plugin's own.
//!
//! It reads the Clojure the front end makes, and can't tell a game's state
//! from a map of the plugin's own by its value, so it goes by where the map
//! comes from: one the function takes is flagged, one it read out of
//! another (`t =: s.trail`) or made (`hash-map("seed" 7)`) is not.

use crate::traps::{Trap, head, offset_of, push_trap};
use gay_ys::value::Value;
use std::collections::{HashMap, HashSet};

/// The prelude's functions that move the seed of the state they take on; a
/// test checks the list against the prelude.
pub const ROLLS: &[&str] = &[
    "roll",
    "roll-int",
    "roll-range",
    "roll-pick",
    "roll-chance?",
    "roll-shuffle",
    "roll-weighted",
    "roll-normal",
    "roll-dice",
    "roll-in-circle",
    "roll-in-rect",
    "roll-pitch",
    "bag-draw",
];

struct Finder<'a> {
    at: &'a HashMap<usize, usize>,
    /// The file's functions given to `roll-on` by name: they roll on a stream.
    streamed: HashSet<String>,
    out: Vec<Trap>,
}

/// The functions `roll-on(s "fx" f ...)` calls by name anywhere in v.
fn streamed(v: &Value, out: &mut HashSet<String>) {
    match v {
        Value::List(l) => {
            let xs = l.as_slice();
            if head(v) == Some("roll-on")
                && let Some(f) = xs.get(3).and_then(Value::as_sym)
            {
                out.insert(f.to_string());
            }
            xs.iter().for_each(|x| streamed(x, out));
        }
        Value::Vec(xs) => xs.iter().for_each(|x| streamed(x, out)),
        Value::Map(m) => m.iter().for_each(|(k, x)| {
            streamed(k, out);
            streamed(x, out);
        }),
        _ => {}
    }
}

/// Whether v is a map of the plugin's own, `own` being the locals that are:
/// one it made, or a part of another map. `get(r 1)`, by number, may be the
/// game's state out of a `[value state]` pair, unless r is the plugin's own.
fn is_own(v: &Value, own: &HashSet<String>) -> bool {
    match v {
        Value::Map(_) => true,
        Value::Sym(s) => own.contains(&**s),
        Value::List(l) => {
            let xs = l.as_slice();
            match head(v).unwrap_or("") {
                "hash-map" | "%" => true,
                "get" | "get+" | "get-in" => match xs.get(2) {
                    None => false,
                    Some(Value::Int(_)) => is_own(&xs[1], own),
                    Some(_) => true,
                },
                "if" => xs.len() == 4 && is_own(&xs[2], own) && is_own(&xs[3], own),
                // With a seed the plugin gives it.
                "assoc" if xs.iter().skip(2).step_by(2).any(|k| matches!(k, Value::Str(s) | Value::Kw(s) if &**s == "seed")) => true,
                "assoc" | "assoc-in" | "dissoc" | "merge" | "update-in" | "or" | "or?" | "||" => xs.get(1).is_some_and(|x| is_own(x, own)),
                _ => false,
            }
        }
        _ => false,
    }
}

/// The names a binding or an argument list binds.
fn bound(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Sym(s) => out.push(s.to_string()),
        Value::Vec(xs) => xs.iter().for_each(|x| bound(x, out)),
        _ => {}
    }
}

impl Finder<'_> {
    fn walk(&mut self, v: &Value, off: usize, own: &HashSet<String>) {
        match v {
            Value::List(l) => {
                let off = offset_of(self.at, v, off);
                self.list(l.as_slice(), off, own);
            }
            Value::Vec(xs) => xs.iter().for_each(|x| self.walk(x, off, own)),
            Value::Map(m) => m.iter().for_each(|(k, x)| {
                self.walk(k, off, own);
                self.walk(x, off, own);
            }),
            Value::Set(s) => s.iter().for_each(|x| self.walk(x, off, own)),
            _ => {}
        }
    }

    fn list(&mut self, items: &[Value], off: usize, own: &HashSet<String>) {
        let h = items.first().and_then(Value::as_sym).unwrap_or("");
        match h {
            "quote" | "comment" => return,
            "defn" | "defn-" if items.get(1).and_then(Value::as_sym).is_some_and(|n| self.streamed.contains(n)) => return,
            // What roll-on calls gets the stream, not the state.
            "roll-on" => {
                items.iter().skip(1).take(2).for_each(|x| self.walk(x, off, own));
                return;
            }
            // `(fn [s x] ...)`, and each arity `([s x] ...)`: an argument is
            // whatever the caller has.
            "fn" | "fn*" | "defn" | "defn-" | "defmacro" => return self.body(items, off, own),
            "let" | "let*" | "loop" | "loop*" => {
                if let Some(Value::Vec(bs)) = items.get(1) {
                    let mut own = own.clone();
                    let bs: Vec<Value> = bs.iter().cloned().collect();
                    for pair in bs.chunks(2) {
                        let [name, x] = pair else { continue };
                        self.walk(x, off, &own);
                        let mine = is_own(x, &own);
                        let mut names = Vec::new();
                        bound(name, &mut names);
                        // `n t =: roll-int(t 1 6)`: t is still what it was.
                        let rolled = matches!(x, Value::List(l) if matches!(l.as_slice().get(1), Some(Value::Sym(s)) if own.contains(&**s)));
                        for n in names {
                            if mine || (rolled && own.contains(&n)) {
                                own.insert(n);
                            } else {
                                own.remove(&n);
                            }
                        }
                    }
                    items.iter().skip(2).for_each(|x| self.walk(x, off, &own));
                    return;
                }
            }
            _ if ROLLS.contains(&h) => {
                if items.get(1).is_some_and(|s| !is_own(s, own)) {
                    let fix = if h == "bag-draw" {
                        "keep the bag in a map of the plugin's own, with a \"seed\" of its own".to_string()
                    } else {
                        format!("`roll-on(s \"<plugin>\" {h} ...)` rolls on a stream of the plugin's own")
                    };
                    let msg = format!("`{h}` here moves the game's own seed on, so every later roll of the game changes with this plugin; {fix}");
                    push_trap(&mut self.out, off, "plugin-seed", msg);
                }
            }
            _ => {}
        }
        items.iter().for_each(|x| self.walk(x, off, own));
    }

    /// A function's arguments and body, one or several arities.
    fn body(&mut self, items: &[Value], off: usize, own: &HashSet<String>) {
        let mut own = own.clone();
        for x in &items[1..] {
            match x {
                Value::Vec(_) => {
                    let mut names = Vec::new();
                    bound(x, &mut names);
                    names.iter().for_each(|n| {
                        own.remove(n);
                    });
                }
                Value::List(a) if matches!(a.as_slice().first(), Some(Value::Vec(_))) => {
                    let mut arity = vec![Value::Nil];
                    arity.extend(a.as_slice().iter().cloned());
                    self.body(&arity, offset_of(self.at, x, off), &own);
                }
                x => self.walk(x, off, &own),
            }
        }
    }
}

/// The rolls on the game's seed in clj, a plugin's file compiled by the
/// front end.
pub fn find(clj: &str) -> Vec<Trap> {
    if !clj.contains("roll") && !clj.contains("bag-draw") {
        return Vec::new();
    }
    let Ok((forms, lists)) = gay_ys::reader::read_all_with_offsets(clj) else { return Vec::new() };
    let at: HashMap<usize, usize> = lists.into_iter().collect();
    let mut f = Finder { at: &at, streamed: HashSet::new(), out: Vec::new() };
    forms.iter().for_each(|v| streamed(v, &mut f.streamed));
    for form in &forms {
        f.walk(form, 0, &HashSet::new());
    }
    f.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(ys: &str) -> Vec<String> {
        let clj = gay_ys_front::compile(&format!("!ys-0\n{ys}")).expect("compiles");
        find(&clj).into_iter().map(|t| t.msg.split('`').nth(1).unwrap_or("").to_string()).collect()
    }

    #[test]
    fn a_roll_on_the_state_it_was_given() {
        assert_eq!(lines("defn sp/burst(s):\n  n s =: roll-int(s 1 6)\n  =>: assoc(s \"n\" n)"), ["roll-int"]);
        assert_eq!(lines("defn sp/two(s):\n  a s =: roll(s)\n  b s =: s.roll-pick([1 2])\n  =>: vector(a b s)"), ["roll", "roll-pick"]);
        assert_eq!(lines("defn sp/each(s xs):\n  reduce _ s xs:\n    fn(s x):\n      _ s2 =: roll(s)\n      =>: s2"), ["roll"]);
        assert_eq!(lines("defn sp/many:\n  (s): sp/many(s 1)\n  (s n): roll-dice(s n 6)"), ["roll-dice"]);
        assert_eq!(lines("defn sp/bag(s): bag-draw(s \"b\" [1 2])"), ["bag-draw"]);
        assert_eq!(lines("defn sp/either(s):\n  t =: if(s.sp s.sp s)\n  =>: roll(t)"), ["roll"]);
        assert_eq!(lines("defn sp/more(s): roll(assoc(s \"n\" 4))"), ["roll"]);
        // The state again, out of a [value state] pair.
        assert_eq!(lines("defn sp/pair(s):\n  r =: sp/burst(s)\n  s2 =: get(r 1)\n  =>: roll(s2)"), ["roll"]);
    }

    #[test]
    fn a_stream_or_a_map_of_its_own_is_fine() {
        for ok in [
            "defn sp/burst(s): roll-on(s \"sp\" roll-int 1 6)",
            "defn sp/burst(s): roll-on(s \"sp\" fn([z] roll(z)))",
            "defn- pick(z):\n  a z =: roll(z)\n  =>: vector(a z)\ndefn sp/burst(s): roll-on(s \"sp\" pick)",
            "defn sp/burst(s):\n  t =: s.sp\n  n t =: roll-int(t 1 6)\n  m t =: roll-int(t 1 6)\n  =>: assoc(s \"sp\" t \"n\" (n + m))",
            "defn sp/burst(s):\n  t =: get(s \"sp\") || {\"seed\" 1}\n  =>: roll(t)",
            "defn sp/burst(seed):\n  first(roll(hash-map(\"seed\" seed)))",
            "defn sp/burst(seed):\n  t =:: {seed: 7}\n  =>: first(roll(t))",
            "defn sp/part(s):\n  p =: s.parts.0\n  =>: roll(p)",
            "defn sp/own-seed(s): first(roll(assoc(s \"seed\" 4)))",
            "defn sp/either(s):\n  t =: if(s.sp s.sp hash-map(\"seed\" 1))\n  =>: roll(t)",
            "defn sp/crit(s): roll-at?(s.seed 0.1 \"sp\" s.tick)",
        ] {
            assert_eq!(lines(ok), Vec::<String>::new(), "{ok}");
        }
    }

    /// Every prelude function that rolls on the state it takes is in ROLLS.
    #[test]
    fn rolls_are_the_preludes() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../gay-core/prelude");
        let mut got = Vec::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
            for l in text.lines().filter_map(|l| l.strip_prefix("defn ")) {
                let name = l.split(['(', ':']).next().unwrap();
                if (name.starts_with("roll") || name == "bag-draw") && !matches!(name, "roll-on" | "roll-at" | "roll-at?") {
                    got.push(name.to_string());
                }
            }
        }
        got.sort();
        let mut want: Vec<&str> = ROLLS.to_vec();
        want.sort();
        assert_eq!(got, want);
    }
}
