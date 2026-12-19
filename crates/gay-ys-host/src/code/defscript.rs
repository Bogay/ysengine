//! The prelude's `defscript` (crates/gay/src/prelude/46-script.ys) for the
//! analysis: its hooks are checked like fns.

use super::*;

impl Walker<'_> {
    /// The prelude's `defscript name: ...` (46-script.ys): its props::,
    /// emits:: and listens:: are data, and each `defn hook(args): body` is
    /// walked as a fn, so hook bodies are checked like any other code
    /// without the hooks becoming globals. A hook name the macro refuses is
    /// a problem here too.
    pub(super) fn defscript(&mut self, f: &[Value]) {
        self.sym("defscript", Some(f.len() - 1));
        for form in f.iter().skip(2) {
            let Value::List(l) = form else { continue };
            let items = l.as_slice();
            let head = items.first().and_then(Value::as_sym).map(|h| h.to_string());
            match head.as_deref() {
                Some("props" | "emits" | "listens") => {}
                Some("defn") => {
                    let hook = items.get(1).and_then(Value::as_sym).map(|h| h.to_string()).unwrap_or_default();
                    if !matches!(hook.as_str(), "step" | "spawn" | "draw") && !hook.starts_with("on-") {
                        let (line, col, end) = self.find(&hook);
                        self.problem(line, col, end, "error", "syntax", format!("defscript has no hook called {hook} (hooks are step, spawn, draw and on-EVENT)"));
                    }
                    let saved = self.pos;
                    if let Some(&p) = self.at.get(&(Rc::as_ptr(&l.items) as usize)) {
                        self.pos = p;
                        self.max_line = self.max_line.max(p.0);
                    }
                    let mut g = items.to_vec();
                    g[0] = Value::sym("fn");
                    self.list(&g);
                    self.pos = saved;
                }
                _ => self.walk(form),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defscript_hooks_are_checked() {
        let pre = "defn clamp(x lo hi): max(lo min(hi x))\ndefmacro defscript [name & body]: nil\n".to_string();
        let main = "!ys-0\ndefscript chaser:\n  props::\n    speed: {type: number, default: 60}\n  emits:: [hit]\n  listens:: {alarm: [..]}\n  defn step(e ctx in):\n    nosuch(e ctx.s in)\n  defn on-hit(e ev ctx): clamp(ev.damage 0 9)\n  defn stop(e): e\nx =: step(1)\n";
        let src = vec![("main.ys".to_string(), main.to_string())];
        let ps = request(&json!({"op": "lint", "only": ["main.ys"]}), &src, &pre).unwrap()["problems"].as_array().unwrap().clone();
        let got: Vec<_> = ps.iter().map(|p| format!("{}:{} {}", p["line"], p["col"], p["msg"].as_str().unwrap())).collect();
        assert!(got.contains(&"8:5 unknown name nosuch".to_string()), "a hook's body is checked: {got:?}");
        assert!(got.iter().any(|g| g.starts_with("10:8 defscript has no hook called stop")), "{got:?}");
        assert!(got.contains(&"11:6 unknown name step".to_string()), "a hook is not a global: {got:?}");
        assert_eq!(got.len(), 3, "the params, the data and the prelude's names are known: {got:?}");
    }
}
