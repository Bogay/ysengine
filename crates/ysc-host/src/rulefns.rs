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
use ysc::value::Value;

/// How long one call of a rule function may take, in ms.
const CALL_MS: f64 = 250.0;

/// The rule files' runtimes, by owner ("" for the game, else the package).
pub struct Runner {
    rts: HashMap<String, ysc::Runtime>,
    /// Rules that failed (turned off for this lint).
    failed: HashSet<String>,
    /// What went wrong: a rule file that doesn't load, a rule that fails.
    pub problems: Vec<String>,
}

impl Runner {
    /// Load each owner's rule files ((path, text), YS) into its runtime.
    pub fn new(files: &[(String, Vec<(String, String)>)]) -> Runner {
        let mut r = Runner { rts: HashMap::new(), failed: HashSet::new(), problems: Vec::new() };
        for (owner, fs) in files {
            if fs.is_empty() {
                continue;
            }
            let mut rt = ysc::Runtime::new();
            for (path, text) in fs {
                let src: std::borrow::Cow<str> = if text.trim_start_matches('\u{feff}').starts_with("!ys") { text.into() } else { format!("!ys-0\n{text}").into() };
                let loaded = ys_front::compile(&src)
                    .map_err(|e| crate::front_message(&e.message, true))
                    .and_then(|clj| ysc::eval::with_time_limit(CALL_MS * 4.0, || rt.load_named(path, &clj)).map(|_| ()).map_err(|e| e.to_string()));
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
        let answer = ysc::eval::with_time_limit(CALL_MS, || rt.call(f, &[form.clone(), ctx]));
        match &answer {
            Ok(Value::Nil | Value::Bool(false)) => None,
            Ok(Value::Str(s)) => Some(Some(s.to_string())),
            Ok(_) => Some(None),
            Err(e) => {
                self.failed.insert(rule.id.clone());
                self.problems.push(format!("custom rule {}: {f} failed, so the rule is off for now: {e}", rule.id));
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
        let clj = ys_front::compile(&format!("!ys-0\n{ys}\n")).unwrap();
        crate::custom::find_with(&clj, rs, &mut |r, v, b, d| runner.decide(r, v, b, "main.ys", d)).into_iter().map(|f| (rs[f.rule].id.clone(), f.msg)).collect()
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
}
