//! Rule functions: custom rules (custom.rs) that YS code decides, for
//! checks a pattern can't say. A game's `lint/*.ys` (or a package's) defines
//! them, and its lint.yaml names one with `function:`:
//!
//! ```yaml
//! custom:
//!   - id: my-game/big-literal
//!     pattern: vector($$$)          # optional: which forms to ask about
//!     function: lint-big-literal
//!     message: a long literal vector; load it from a file
//! ```
//!
//! ```yaml
//! # lint/rules.ys
//! defn lint-big-literal(form ctx):
//!   count(form) > 50
//! ```
//!
//! The function gets the matched form (the Clojure the code compiles to, as
//! data: lists, symbols, vectors) and `ctx`, a map with `file`, `defn` (the
//! top-level function the form is in) and `binds` (the pattern's
//! metavariables). It returns false or nil for no problem, true for the
//! rule's message, or a string for its own message. Rule files run in a
//! runtime of their own per game or package, with only YS's core (no
//! engine, files or network), and each call has a time limit; a rule that
//! fails or runs out of time is turned off for that lint and reported.

use crate::custom::Custom;
use std::collections::{HashMap, HashSet};
use gay_ys::value::Value;

/// How long one call of a rule function may take, in ms.
const CALL_MS: f64 = 250.0;
/// How long one rule's calls may take in all, in one lint, in ms: the LSP
/// and the editor lint as you type, so a rule just under [`CALL_MS`] that is
/// asked about every form can't hold them up for seconds.
const RULE_MS: f64 = 2000.0;
/// How much memory one call may allocate and keep, in bytes: lint runs in
/// the editor beside the game, so a runaway rule fails alone rather than
/// taking the game's memory limit.
const CALL_BYTES: usize = 256 << 20;

/// Run f under the time limit ms and the memory budget [`CALL_BYTES`].
fn limited<T>(ms: f64, f: impl FnOnce() -> T) -> T {
    // A thread that has a budget already (an isolate's) keeps its own.
    let own = gay_ys::mem::thread_budget().is_none();
    if own {
        gay_ys::mem::set_thread_budget(Some(CALL_BYTES));
    }
    let out = gay_ys::eval::with_time_limit(ms, f);
    if own {
        gay_ys::mem::set_thread_budget(None);
    }
    out
}

/// An error's first line and where it happened, not the whole trace (a
/// rule that recursed too deeply has a thousand lines of it).
fn short(e: &str) -> String {
    e.lines().take(2).collect::<Vec<_>>().join("\n")
}

/// The rule files' runtimes, by owner ("" for the game, else the package).
pub struct Runner {
    rts: HashMap<String, gay_ys::Runtime>,
    /// Rules that failed (turned off for this lint).
    failed: HashSet<String>,
    /// Each rule's calls so far, in ms ([`RULE_MS`]).
    spent: HashMap<String, f64>,
    /// [`RULE_MS`] (less in tests).
    rule_ms: f64,
    /// What went wrong: a rule file that doesn't load, a rule that fails.
    pub problems: Vec<String>,
}

impl Runner {
    /// Load each owner's rule files ((path, text), YS) into its runtime.
    pub fn new(files: &[(String, Vec<(String, String)>)]) -> Runner {
        let mut r = Runner { rts: HashMap::new(), failed: HashSet::new(), spent: HashMap::new(), rule_ms: RULE_MS, problems: Vec::new() };
        for (owner, fs) in files {
            if fs.is_empty() {
                continue;
            }
            let mut rt = gay_ys::Runtime::new();
            for (path, text) in fs {
                let src: std::borrow::Cow<str> = if text.trim_start_matches('\u{feff}').starts_with("!ys") { text.into() } else { format!("!ys-0\n{text}").into() };
                let loaded = gay_ys_front::compile(&src)
                    .map_err(|e| crate::front_message(&e.message, true))
                    .and_then(|clj| limited(CALL_MS * 4.0, || rt.load_named(path, &clj)).map(|_| ()).map_err(|e| short(&e.to_string())));
                if let Err(e) = loaded {
                    r.problems.push(format!("{path}: the rule file doesn't load, so its rules are off: {e}"));
                }
            }
            r.rts.insert(owner.clone(), rt);
        }
        r
    }

    /// Ask rule's function about form (see custom.rs `Decide`).
    pub fn decide(&mut self, rule: &Custom, form: &Value, binds: &HashMap<String, Value>, file: &str, defn: &str) -> Option<Option<String>> {
        let f = rule.function.as_deref()?;
        if self.failed.contains(&rule.id) {
            return None;
        }
        let owner = rule.owner.clone().unwrap_or_default();
        let where_ = if owner.is_empty() { "lint/*.ys".to_string() } else { format!("{owner}'s lint/*.ys") };
        let Some(rt) = self.rts.get_mut(&owner) else {
            self.failed.insert(rule.id.clone());
            self.problems.push(format!("custom rule {}: no {where_} to find {f} in, so it is off", rule.id));
            return None;
        };
        if rt.get(f).is_none() {
            self.failed.insert(rule.id.clone());
            self.problems.push(format!("custom rule {}: {where_} defines no {f}, so it is off", rule.id));
            return None;
        }
        // The metavariables stay forms, as the function sees the form.
        let kv: Vec<Value> = binds.iter().flat_map(|(k, v)| [Value::str(k), v.clone()]).collect();
        let bmap = rt.call("hash-map", &kv).unwrap_or(Value::Nil);
        let ctx = rt.call("hash-map", &[Value::str("file"), Value::str(file), Value::str("defn"), Value::str(defn), Value::str("binds"), bmap]).unwrap_or(Value::Nil);
        let spent = self.spent.get(&rule.id).copied().unwrap_or(0.0);
        let start = gay_ys::eval::clock_ms();
        let answer = limited(CALL_MS.min(self.rule_ms - spent), || rt.call(f, &[form.clone(), ctx]));
        let took = start.zip(gay_ys::eval::clock_ms()).map_or(0.0, |(a, b)| b - a);
        self.spent.insert(rule.id.clone(), spent + took);
        if answer.is_err() && spent + took >= self.rule_ms {
            self.failed.insert(rule.id.clone());
            self.problems.push(format!("custom rule {}: {f} took over {} ms in all on this lint, so it is off for now", rule.id, self.rule_ms));
            return None;
        }
        match &answer {
            Ok(Value::Nil | Value::Bool(false)) => None,
            Ok(Value::Str(s)) => Some(Some(s.to_string())),
            Ok(_) => Some(None),
            Err(e) => {
                self.failed.insert(rule.id.clone());
                self.problems.push(format!("custom rule {}: {f} failed, so the rule is off for now: {}", rule.id, short(&e.to_string())));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rules(yaml: serde_json::Value) -> Vec<Custom> {
        let mut probs = Vec::new();
        let r = crate::custom::parse(&yaml, &mut probs);
        assert!(probs.is_empty(), "{probs:?}");
        r
    }

    fn run(ys: &str, rs: &[Custom], runner: &mut Runner) -> Vec<(String, String)> {
        let clj = gay_ys_front::compile(&format!("!ys-0\n{ys}\n")).unwrap();
        crate::custom::find_with(&clj, "main.ys", rs, &mut |r, v, b, d| runner.decide(r, v, b, "main.ys", d)).into_iter().map(|f| (rs[f.rule].id.clone(), f.msg)).collect()
    }

    #[test]
    fn a_function_decides_each_match() {
        let rs = rules(json!([
            {"id": "g/long-vector", "pattern": "vector($$$)", "function": "lint-long", "message": "a long vector"},
            {"id": "g/say-where", "function": "lint-say", "message": "unused"},
        ]));
        let file = "defn lint-long(form ctx): count(form) > 4\n\
                    defn lint-say(form ctx):\n  when (str(first(form)) == \"say\") && (ctx.defn == \"update\"):\n    str(\"no say in \" ctx.defn)\n";
        let mut runner = Runner::new(&[(String::new(), vec![("lint/rules.ys".to_string(), file.to_string())])]);
        assert!(runner.problems.is_empty(), "{:?}", runner.problems);
        assert_eq!(run("x =: vector(1 2 3 4)", &rs, &mut runner), [("g/long-vector".to_string(), "a long vector".to_string())]);
        assert!(run("x =: vector(1 2)", &rs, &mut runner).is_empty());
        assert_eq!(run("defn update(s): say(s)", &rs, &mut runner), [("g/say-where".to_string(), "no say in update".to_string())]);
        assert!(run("defn draw(s): say(s)", &rs, &mut runner).is_empty());
    }

    #[test]
    fn a_rule_that_fails_or_loops_is_turned_off() {
        let rs = rules(json!([
            {"id": "g/boom", "function": "lint-boom"},
            {"id": "g/loop", "pattern": "f($$$)", "function": "lint-loop"},
            {"id": "g/none", "function": "lint-none"},
        ]));
        let file = "defn lint-boom(form ctx): nil + 1\ndefn lint-loop(form ctx):\n  loop [i 0]: recur(i + 1)\n";
        let mut runner = Runner::new(&[(String::new(), vec![("lint/r.ys".to_string(), file.to_string())])]);
        assert!(run("x =: f(g(1))", &rs, &mut runner).is_empty());
        let p = runner.problems.join("\n");
        assert!(p.contains("g/boom: lint-boom failed"), "{p}");
        assert!(p.contains("g/loop: lint-loop failed"), "{p}");
        assert!(p.contains("g/none: lint/*.ys defines no lint-none"), "{p}");
        assert_eq!(runner.problems.len(), 3, "each said once: {p}");
        let bad = Runner::new(&[(String::new(), vec![("lint/bad.ys".to_string(), "defn f(: 1".to_string())])]);
        assert!(bad.problems[0].starts_with("lint/bad.ys: the rule file doesn't load"), "{:?}", bad.problems);
    }

    #[test]
    fn a_slow_rule_has_a_budget_for_the_whole_lint() {
        // Each call is under the per-call limit, but asked about every form
        // they add up: the rule is turned off once they pass RULE_MS.
        let rs = rules(json!([{"id": "g/slow", "function": "lint-slow"}]));
        let busy = "defn lint-slow(form ctx):\n  loop [i 0]:\n    if i < 20000: recur(i + 1) false\n";
        let mut runner = Runner::new(&[(String::new(), vec![("lint/r.ys".to_string(), busy.to_string())])]);
        runner.rule_ms = 100.0;
        let code: String = (0..400).map(|i| format!("x{i} =: inc({i})\n")).collect();
        let t = std::time::Instant::now();
        assert!(run(&code, &rs, &mut runner).is_empty());
        let p = runner.problems.join("\n");
        assert!(p.contains("took over 100 ms in all"), "{p}");
        assert!(t.elapsed().as_secs_f64() < 1.0, "stopped near the budget: {:?}", t.elapsed());
    }

    #[test]
    fn a_runaway_allocation_fails_the_rule_alone() {
        let rs = rules(json!([{"id": "g/big", "function": "lint-big"}]));
        let file = "defn lint-big(form ctx): count(vec(range(100000000)))\n";
        let mut runner = Runner::new(&[(String::new(), vec![("lint/r.ys".to_string(), file.to_string())])]);
        assert!(run("x =: inc(1)", &rs, &mut runner).is_empty());
        let p = runner.problems.join("\n");
        assert!(p.contains("g/big: lint-big failed") && p.contains("MB"), "{p}");
        assert!(gay_ys::mem::thread_budget().is_none(), "the budget is the call's only");
    }
}
