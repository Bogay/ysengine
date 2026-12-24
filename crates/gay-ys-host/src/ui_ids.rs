//! The `duplicate-ui-id` rule (crates/gay-ys-host/src/rules.rs): two prelude
//! ui widgets (docs/prelude/ui.md) given the same literal id where one frame
//! can call both. The ui keeps focus, events and values by id, so the two
//! widgets share them: clicking one reports a click on both, and they fight
//! over the focus.
//!
//! Like the perf rules (perf.rs) it reads the Clojure the front end makes.
//! Each `defn` and `fn` body is a frame of its own; the branches of an `if`,
//! `cond` or `case` don't count against each other, since one frame takes
//! only one of them. Only string literals are compared, so ids made with
//! `str(...)` (a row in a loop, say) are never flagged.

use crate::traps::{Trap, offset_of};
use std::collections::HashMap;
use gay_ys::value::Value;

/// The prelude's widgets: each takes `(ui id r ...)`, and a test checks the
/// list against the prelude.
pub const WIDGETS: &[&str] = &[
    "ui-button",
    "ui-toggle",
    "ui-slider",
    "ui-menu",
    "ui-text-field",
    "ui-number",
    "ui-vector",
    "ui-dropdown",
    "ui-color",
    "ui-text-area",
    "ui-split",
    "ui-panel",
    "ui-tabs",
    "ui-status-bar",
    "ui-scroll-begin",
    "ui-list",
    "ui-tree",
    "ui-thumbs",
    "ui-drop-zone",
    "ui-context-menu",
    "ui-modal",
    "ui-tooltip",
    "ui-rebind-list",
];

/// The ids seen on the way to a call: id to the widget that used it first.
type Seen = HashMap<String, &'static str>;

struct Finder<'a> {
    at: &'a HashMap<usize, usize>,
    out: Vec<Trap>,
    /// In the fn a `reduce` calls once per item (each item's widgets are
    /// drawn in the same frame).
    each: bool,
    /// Inside a branch of an `if`, `cond` or `case`.
    guarded: usize,
}

impl Finder<'_> {
    fn off(&self, v: &Value, or: usize) -> usize {
        offset_of(self.at, v, or)
    }

    fn walk(&mut self, v: &Value, off: usize, seen: &mut Seen) {
        match v {
            Value::List(l) => {
                let off = self.off(v, off);
                self.list(l.as_slice(), off, seen);
            }
            Value::Vec(xs) => xs.iter().for_each(|x| self.walk(x, off, seen)),
            Value::Map(m) => m.iter().for_each(|(k, x)| {
                self.walk(k, off, seen);
                self.walk(x, off, seen);
            }),
            Value::Set(s) => s.iter().for_each(|x| self.walk(x, off, seen)),
            _ => {}
        }
    }

    /// Walks each of branches from seen, then keeps what any of them saw.
    fn branches<'v>(&mut self, branches: impl Iterator<Item = &'v Value>, off: usize, seen: &mut Seen) {
        let mut after = seen.clone();
        self.guarded += 1;
        for b in branches {
            let mut s = seen.clone();
            self.walk(b, off, &mut s);
            for (k, w) in s {
                after.entry(k).or_insert(w);
            }
        }
        self.guarded -= 1;
        *seen = after;
    }

    /// Walks fn form v as a frame of its own; each says whether it runs once
    /// per item of a `reduce`.
    fn frame(&mut self, items: &[Value], off: usize, each: bool) {
        let (was_each, was_guarded) = (self.each, self.guarded);
        (self.each, self.guarded) = (each, 0);
        let mut body = Seen::new();
        for x in &items[1..] {
            if let Value::List(a) = x
                && matches!(a.as_slice().first(), Some(Value::Vec(_)))
            {
                self.walk(x, off, &mut Seen::new());
            } else {
                self.walk(x, off, &mut body);
            }
        }
        (self.each, self.guarded) = (was_each, was_guarded);
    }

    fn list(&mut self, items: &[Value], off: usize, seen: &mut Seen) {
        let h = items.first().and_then(Value::as_sym).unwrap_or("");
        match h {
            "quote" | "comment" | "defshader" | "defshader-vertex" => {}
            // A body of its own, one per arity.
            "fn" | "fn*" | "defn" | "defn-" | "defmacro" => self.frame(items, off, false),
            // `reduce(fn([ui x] ui-button(ui "id" ...)) ui xs)` draws a
            // widget with that id for every item.
            "reduce" | "reduce-kv" if items.get(1).is_some_and(|f| matches!(f, Value::List(l) if matches!(l.as_slice().first().and_then(Value::as_sym), Some("fn" | "fn*")))) => {
                if let Value::List(l) = &items[1] {
                    let off = self.off(&items[1], off);
                    self.frame(l.as_slice(), off, true);
                }
                for x in &items[2..] {
                    self.walk(x, off, seen);
                }
            }
            "if" | "if-not" | "if-let" | "if-some" => {
                if let Some(test) = items.get(1) {
                    self.walk(test, off, seen);
                }
                self.branches(items.iter().skip(2), off, seen);
            }
            // The tests run in turn; one value is taken.
            "cond" => {
                for t in items[1..].iter().step_by(2) {
                    self.walk(t, off, seen);
                }
                self.branches(items.iter().skip(2).step_by(2), off, seen);
            }
            "case" => {
                if let Some(x) = items.get(1) {
                    self.walk(x, off, seen);
                }
                let rest = &items[items.len().min(2)..];
                // Pairs of constant and value, and maybe a default.
                let values = rest.iter().enumerate().filter(|(i, _)| i % 2 == 1 || *i == rest.len() - 1).map(|(_, x)| x);
                self.branches(values, off, seen);
            }
            _ => {
                // An empty list has no first item to skip.
                for x in items.iter().skip(1) {
                    self.walk(x, off, seen);
                }
                if let Some(&w) = WIDGETS.iter().find(|w| **w == h) {
                    // `ui-button(ui "id" ...)`, or `-> ui: ui-button("id" ...)`.
                    let id = match (items.get(1), items.get(2)) {
                        (Some(Value::Str(s)), _) => Some(s),
                        (Some(_), Some(Value::Str(s))) => Some(s),
                        _ => None,
                    };
                    if let Some(id) = id
                        && self.each
                        && self.guarded == 0
                    {
                        self.out.push(Trap {
                            off,
                            rule: "duplicate-ui-id",
                            msg: format!(
                                "`{w}` with id \"{id}\" in the fn `reduce` calls for each item: every item's widget gets that id, so they share focus, events and value; make the id from the item, like str(\"{id}/\" i)"
                            ),
                            ops: None,
                        });
                    } else if let Some(id) = id {
                        match seen.get(&**id) {
                            Some(first) => {
                                let other = if *first == w { format!("another `{w}`") } else { format!("a `{first}`") };
                                self.out.push(Trap {
                                    off,
                                    rule: "duplicate-ui-id",
                                    msg: format!(
                                        "`{w}` with id \"{id}\": {other} has that id earlier in this frame, so the two share focus, events and value; give each its own id"
                                    ),
                                    ops: None,
                                });
                            }
                            None => {
                                seen.insert(id.to_string(), w);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The duplicate ui ids in clj.
pub fn find(clj: &str) -> Vec<Trap> {
    let Ok((forms, lists)) = gay_ys::reader::read_all_with_offsets(clj) else { return Vec::new() };
    let at: HashMap<usize, usize> = lists.into_iter().collect();
    let mut f = Finder { at: &at, out: Vec::new(), each: false, guarded: 0 };
    for form in &forms {
        f.walk(form, 0, &mut Seen::new());
    }
    f.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(ys: &str) -> Vec<String> {
        let clj = gay_ys_front::compile(&format!("!ys-0\n{ys}\n")).unwrap();
        find(&clj).into_iter().map(|t| t.msg).collect()
    }

    #[test]
    fn two_widgets_with_one_id() {
        let ms = found("defn view-ui(ui):\n  ui =: ui-button(ui \"ok\" [0 0 9 9] \"OK\")\n  =>: ui-button(ui \"ok\" [0 9 9 9] \"Cancel\")");
        assert_eq!(ms.len(), 1, "{ms:?}");
        assert!(ms[0].contains("\"ok\"") && ms[0].contains("another"), "{ms:?}");
        // Threaded, and two kinds of widget.
        let ms = found("defn view-ui(ui):\n  =>: ui.ui-toggle(\"a\" [0 0 9 9] \"A\" true).ui-slider(\"a\" [0 9 9 9] 0.5)");
        assert_eq!(ms.len(), 1, "{ms:?}");
        assert!(ms[0].contains("a `ui-toggle`"), "{ms:?}");
        // After an `if`, either branch's id counts.
        assert_eq!(found("defn f(ui x):\n  ui =: if(x ui-button(ui \"a\" r \"A\") ui)\n  =>: ui-button(ui \"a\" r \"B\")").len(), 1);
        // `when` runs its body in the same frame as what follows.
        assert_eq!(found("defn f(ui x):\n  ui =: when(x ui-button(ui \"a\" r \"A\"))\n  =>: ui-button(ui \"a\" r \"B\")").len(), 1);
    }

    #[test]
    fn one_id_for_every_item_of_a_reduce() {
        let ms = found("defn f(ui xs):\n  reduce(fn([ui x] ui-button(ui \"row\" r x)) ui xs)");
        assert_eq!(ms.len(), 1, "{ms:?}");
        assert!(ms[0].contains("each item"), "{ms:?}");
        let ms = found("defn f(ui xs):\n  reduce(\\(ui-button(_1 \"row\" r _2)) ui xs)");
        assert_eq!(ms.len(), 1, "{ms:?}");
        // A widget only one item draws, or a fn reduce doesn't call.
        for ok in [
            "defn f(ui xs):\n  reduce(fn([ui x] if((x == 0) ui-button(ui \"first\" r x) ui)) ui xs)",
            "defn f(ui xs):\n  reduce(fn([ui x] ui-button(ui str(\"row/\" x) r x)) ui xs)",
            "defn f(ui xs):\n  reduce(+ 0 xs)",
        ] {
            assert_eq!(found(ok), Vec::<String>::new(), "{ok}");
        }
    }

    #[test]
    fn what_is_not_a_duplicate() {
        for ok in [
            // Other ids, and ids worked out.
            "defn f(ui):\n  ui =: ui-button(ui \"a\" r \"A\")\n  =>: ui-button(ui \"b\" r \"B\")",
            "defn f(ui):\n  reduce(fn([ui i] ui-button(ui str(\"row/\" i) r \"x\")) ui range(3))",
            // One frame takes one branch.
            "defn f(ui x):\n  if x: ui-button(ui \"a\" r \"A\") ui-button(ui \"a\" r \"B\")",
            "defn f(ui x):\n  cond:\n    x == 1: ui-button(ui \"a\" r \"A\")\n    x == 2: ui-button(ui \"a\" r \"B\")\n    else: ui",
            "defn f(ui x):\n  case x:\n    1: ui-button(ui \"a\" r \"A\")\n    2: ui-button(ui \"a\" r \"B\")\n    else: ui-button(ui \"a\" r \"C\")",
            // Each function is a frame of its own, and so is each arity.
            "defn f(ui): ui-button(ui \"a\" r \"A\")\ndefn g(ui): ui-button(ui \"a\" r \"B\")",
            "defn f:\n  (ui): ui-button(ui \"a\" r \"A\")\n  (ui x): ui-button(ui \"a\" r x)",
            // Queries name a widget's id; they are not widgets.
            "defn f(ui):\n  ui =: ui-button(ui \"a\" r \"A\")\n  when ui-clicked?(ui \"a\"): ui-focus(ui \"a\")",
        ] {
            assert_eq!(found(ok), Vec::<String>::new(), "{ok}");
        }
    }

    #[test]
    fn an_empty_list_has_nothing_to_find() {
        assert!(find("()").is_empty());
        assert!(find("(defn f [ui] (ui-button ui \"a\" ()))").is_empty());
    }

    #[test]
    fn the_list_is_the_preludes_widgets() {
        // Every public `defn ui-x:` whose first arity is `(ui id r ...)` and
        // doesn't just ask about a widget.
        let src: String = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../gay-core/prelude"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "ys"))
            .map(|p| std::fs::read_to_string(p).unwrap())
            .collect();
        let lines: Vec<&str> = src.lines().collect();
        let mut got: Vec<&str> = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            let Some(name) = l.strip_prefix("defn ").and_then(|n| n.strip_suffix(':')) else { continue };
            if name.starts_with("ui-") && !name.starts_with("ui-impl") && lines.get(i + 1).is_some_and(|n| n.trim_start().starts_with("(ui id r")) {
                got.push(name);
            }
        }
        got.sort();
        let mut want = WIDGETS.to_vec();
        want.sort();
        assert_eq!(got, want);
    }
}
