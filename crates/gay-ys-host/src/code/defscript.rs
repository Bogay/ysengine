//! The prelude's `defscript` (crates/gay-core/prelude/46-script.ys) for the
//! analysis: its hooks are checked like fns, and the `scripts` op reads
//! each script's props::, emits::, listens:: and hook names without running
//! the game (the editor's inspector, crates/gay-ys-host/src/code.rs `request`).

use super::read::Walker;
use super::*;
use gay_ys::value::Value;

impl Walker<'_> {
    /// The prelude's `defscript name: ...` (46-script.ys): its props::,
    /// emits:: and listens:: are data, and each `defn hook(args): body` is
    /// walked as a fn, so hook bodies are checked like any other code
    /// without the hooks becoming globals. A hook name the macro refuses is
    /// a problem here too.
    pub(super) fn defscript(&mut self, f: &[Value]) {
        self.sym("defscript", Some(f.len() - 1));
        let name = f.get(1).and_then(Value::as_sym).map(|n| n.to_string());
        let mut info = json!({"props": {}, "emits": null, "listens": null, "hooks": []});
        for form in f.iter().skip(2) {
            let Value::List(l) = form else { continue };
            let items = l.as_slice();
            let head = items.first().and_then(Value::as_sym).map(|h| h.to_string());
            match head.as_deref() {
                Some(k @ ("props" | "emits" | "listens")) => {
                    info[k] = items.get(1).map(data_json).unwrap_or(Json::Null);
                }
                Some("defn") => {
                    let hook = items.get(1).and_then(Value::as_sym).map(|h| h.to_string()).unwrap_or_default();
                    info["hooks"].as_array_mut().unwrap().push(json!(hook));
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
        if self.depth == 0
            && let Some(name) = name
        {
            let (line, _, _) = self.find(&name);
            info["name"] = json!(name);
            info["line"] = json!(line);
            self.info.scripts.push(info);
        }
    }
}

/// A `props::` (data mode) block as JSON: its maps compile to `(% k v ...)`
/// calls.
fn data_json(v: &Value) -> Json {
    match v {
        Value::List(l) if l.as_slice().first().and_then(Value::as_sym).is_some_and(|h| h == "%") => {
            let kv = &l.as_slice()[1..];
            Json::Object(kv.chunks(2).map(|p| (data_json(&p[0]).as_str().map_or_else(|| data_json(&p[0]).to_string(), str::to_string), p.get(1).map_or(Json::Null, data_json))).collect())
        }
        Value::List(l) => Json::Array(l.as_slice().iter().map(data_json).collect()),
        Value::Vec(x) => Json::Array(x.iter().map(data_json).collect()),
        _ => gay_ys::value::to_json(v),
    }
}

/// The `scripts` op: `{"scripts" {name {file line props emits listens
/// hooks}}}` for the game's files (a later file's script of the same name
/// wins, as at run time).
pub(super) fn scripts(sources: &[(String, String)], prelude: &str) -> Json {
    json!({ "scripts": table(&Project::new(sources, prelude)) })
}

/// The scripts table of an analyzed project: {name {file line props emits
/// listens hooks}}.
pub(super) fn table(p: &Project) -> Json {
    let mut out = serde_json::Map::new();
    for (path, info) in &p.files {
        for sc in &info.scripts {
            let mut sc = sc.clone();
            let name = sc["name"].as_str().unwrap_or_default().to_string();
            sc["file"] = json!(path);
            sc.as_object_mut().unwrap().shift_remove("name");
            out.insert(name, sc);
        }
    }
    Json::Object(out)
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
        let r = request(&json!({"op": "scripts"}), &src, &pre).unwrap();
        let c = &r["scripts"]["chaser"];
        assert_eq!(c["props"], json!({"speed": {"type": "number", "default": 60}}), "{r}");
        assert_eq!((c["emits"].clone(), c["listens"].clone()), (json!(["hit"]), json!({"alarm": [".."]})), "{r}");
        assert_eq!((c["hooks"].clone(), c["file"].clone(), c["line"].clone()), (json!(["step", "on-hit", "stop"]), json!("main.ys"), json!(2)), "{r}");
    }
}
