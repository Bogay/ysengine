//! Lint rules about the game's folder rather than its code, from data the
//! host passes in with a `lint` request (crates/gay-core/src/files.rs):
//!
//! - `unused-plugin`: `unused-plugins`, the plugin folders config
//!   `requires:` doesn't turn on.
//! - `test-shadow`: `tests` ([[path text] ...]), the game's test files, whose
//!   names replace the game's.
//! - `scene-script`, `scene-prop`, `scene-listens`: `scenes` ({path {"text"
//!   "data"}}) and `prefabs` ({name data}), checked against the game's
//!   defscripts as the editor's Check scripts does (editor/src/32-script.ys):
//!   a `script:` no defscript defines, a prop that doesn't fit its schema,
//!   and a `listens` whose sender isn't in the scene, whose hook the script
//!   lacks, or whose event the sender's `emits::` doesn't list.

use super::*;
use crate::rules::{Config, Level};

/// The problems, when main.ys is among the files checked.
pub(super) fn problems(p: &Project, req: &Json, config: &Config, sources: &[(String, String)]) -> Vec<Json> {
    let mut out = Vec::new();
    for name in req.get("unused-plugins").and_then(Json::as_array).into_iter().flatten().filter_map(Json::as_str) {
        let level = config.level("main.ys", "unused-plugin");
        if level == Level::Off {
            continue;
        }
        let main = sources.iter().find(|(f, _)| f == "main.ys").map_or("", |(_, t)| t.as_str());
        let line = main.lines().position(|l| l.contains("requires")).map_or(1, |i| i as u32 + 1);
        let msg = format!("plugins/{name}/ doesn't load: add {name} to config's requires: to turn it on, or remove the folder");
        out.push(Problem { file: "main.ys".to_string(), line, col: 1, end: 1, severity: level.name(), kind: "engine", msg, rule: "unused-plugin" }.json());
    }
    for (path, text) in pairs(req.get("tests")) {
        out.extend(test_shadows(p, config, &path, &text));
    }
    // Only a game that declares scripts: another may use a `script:` key of
    // its own (a dialogue's name, say), or fill scripts-step's table by hand.
    let table = defscript::table(p);
    let declares = table.as_object().is_some_and(|t| !t.is_empty());
    if let Some(Json::Object(scenes)) = req.get("scenes").filter(|_| declares) {
        let prefabs = req.get("prefabs").and_then(Json::as_object);
        let mut paths: Vec<&String> = scenes.keys().collect();
        paths.sort();
        for path in paths {
            let scene = &scenes[path];
            let text = scene["text"].as_str().unwrap_or_default();
            for (rule, id, msg) in scene_problems(&scene["data"], prefabs, &table) {
                let level = config.level(path, rule);
                if level == Level::Off {
                    continue;
                }
                let (line, col, end) = id_at(text, &id);
                out.push(Problem { file: path.clone(), line, col, end, severity: level.name(), kind: if rule == "scene-script" { "correctness" } else { "suspicious" }, msg, rule }.json());
            }
        }
    }
    out
}

/// The names a test file defines over ones that are still called: a game's
/// or the prelude's, which their own code finds by name when it runs, and
/// clojure.core's, which only the code after it, the test file's, finds.
fn test_shadows(p: &Project, config: &Config, path: &str, text: &str) -> Vec<Json> {
    let level = config.level(path, "test-shadow");
    let rule = crate::rules::rule("test-shadow").expect("a rule");
    if level == Level::Off {
        return Vec::new();
    }
    let info = file_info(path, text);
    let game: HashSet<&str> = p.files.iter().map(|(_, i)| i).chain([&p.prelude]).flat_map(|i| i.refs.iter().map(|r| r.name.as_str())).collect();
    let called: HashSet<&str> = info.refs.iter().filter(|r| r.argc.is_some()).map(|r| r.name.as_str()).collect();
    let allows = crate::rules::Allows::new(text);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for d in &info.defs {
        let name = d.name.as_str();
        if d.doc.contains("shadow-ok") || allows.allows(d.line, rule) || !seen.insert(name) {
            continue;
        }
        let msg = match p.globals.get(name) {
            Some(g) if game.contains(name) => {
                let whose = if g.file == PRELUDE_FILE { "the prelude's".to_string() } else { format!("the game's ({}:{})", g.file, g.line) };
                format!("{name} replaces {whose} for the game's code too while this file runs")
            }
            // A value where the file still calls the function.
            None if d.kind == "def" && is_core(name) && called.contains(name) => match OPERATORS.iter().find(|(f, _)| *f == name) {
                Some((_, op)) => format!("{name} replaces clojure.core's in this file, which `{op}` calls"),
                None => format!("{name} replaces clojure.core's in this file, which still calls it"),
            },
            _ => continue,
        };
        let end = d.col + name.chars().count() as u32 - 1;
        out.push(Problem { file: path.to_string(), line: d.line, col: d.col, end, severity: level.name(), kind: "shadow", msg, rule: "test-shadow" }.json());
    }
    out
}

/// The operators that call a function with a name a test may use.
const OPERATORS: &[(&str, &str)] = &[("ge", ">="), ("le", "<="), ("gt", ">"), ("lt", "<"), ("rem", "%"), ("pow", "**")];

/// Where entity id is written: the line of its `id: <id>` (or the first).
fn id_at(text: &str, id: &str) -> (u32, u32, u32) {
    for (i, l) in text.lines().enumerate() {
        // The key `id`, not the end of another (grid:, target-id:).
        let Some(at) = l.match_indices("id:").map(|(at, _)| at).find(|&at| !l[..at].ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_')) else { continue };
        let rest = l[at + 3..].trim_start();
        let word: String = rest.chars().take_while(|c| !matches!(c, ',' | '}' | ' ' | '#')).collect();
        if word.trim_matches(|c| c == '"' || c == '\'') == id {
            let col = l.len() - rest.len() + 1;
            return (i as u32 + 1, col as u32, (col + word.len()) as u32);
        }
    }
    (1, 1, 1)
}

/// The entity with its prefab's script, props and listens under its own.
fn merged(e: &Json, prefabs: Option<&serde_json::Map<String, Json>>) -> Json {
    let Some(pf) = e.get("prefab").and_then(Json::as_str).and_then(|n| prefabs?.get(n)) else { return e.clone() };
    let mut m = pf.clone();
    if !m.is_object() {
        return e.clone();
    }
    for (k, v) in e.as_object().into_iter().flatten() {
        match (m.get_mut(k), v) {
            (Some(Json::Object(a)), Json::Object(b)) if k == "props" || k == "listens" => a.extend(b.clone()),
            _ => {
                m[k] = v.clone();
            }
        }
    }
    m
}

fn list(v: &Json) -> Vec<Json> {
    match v {
        Json::Null => vec![],
        Json::Array(a) => a.clone(),
        x => vec![x.clone()],
    }
}

/// The nearest entity called name seen from id, as scripts-step finds it:
/// id's child `<id>/<name>`, a sibling in the same prefab instance, then
/// the plain name.
fn nearest(ids: &std::collections::HashSet<String>, id: &str, name: &str) -> String {
    let parts: Vec<&str> = id.split('/').collect();
    (1..=parts.len()).rev().map(|n| format!("{}/{name}", parts[..n].join("/"))).find(|c| ids.contains(c)).unwrap_or_else(|| name.to_string())
}

/// The ids of an entity's prefab children, `<id>/<name>` and theirs in
/// turn, as the scene module expands them (45-scene.ys scene-impl-expand):
/// a listens or an entity prop may name one.
fn child_ids(e: &Json, id: &str, prefabs: Option<&serde_json::Map<String, Json>>, depth: u32, ids: &mut std::collections::HashSet<String>) {
    let Some(kids) = e.get("children").and_then(Json::as_object).filter(|_| depth < 16) else { return };
    for (name, c) in kids.iter().filter(|(_, c)| c.is_object()) {
        let cid = format!("{id}/{name}");
        child_ids(&merged(c, prefabs), &cid, prefabs, depth + 1, ids);
        ids.insert(cid);
    }
}

/// [(rule id message)] for one scene's data.
fn scene_problems(data: &Json, prefabs: Option<&serde_json::Map<String, Json>>, table: &Json) -> Vec<(&'static str, String, String)> {
    let ents: Vec<(String, Json)> = data["entities"].as_array().into_iter().flatten().filter_map(|e| Some((e.get("id")?.as_str()?.to_string(), merged(e, prefabs)))).collect();
    let mut ids: std::collections::HashSet<String> = ents.iter().map(|(i, _)| i.clone()).collect();
    for (id, m) in &ents {
        child_ids(m, id, prefabs, 0, &mut ids);
    }
    let by_id: std::collections::HashMap<&str, &Json> = ents.iter().map(|(i, e)| (i.as_str(), e)).collect();
    let mut out = Vec::new();
    for (id, m) in &ents {
        let Some(name) = m.get("script").and_then(Json::as_str) else { continue };
        let Some(spec) = table.get(name) else {
            out.push(("scene-script", id.clone(), format!("{id} - script {name:?} isn't defined (no defscript {name} in the code)")));
            continue;
        };
        for (k, t) in spec["props"].as_object().into_iter().flatten() {
            let Some(v) = m["props"].get(k) else { continue };
            let ty = t["type"].as_str().unwrap_or_default();
            let (bad, want) = match t.get("options").and_then(Json::as_array) {
                Some(opts) => (!opts.contains(v), format!("one of {}", Json::Array(opts.clone()))),
                None => match ty {
                    "number" | "float" => (!v.is_number(), "a number".into()),
                    "int" => (!(v.is_i64() || v.is_u64()), "an int".into()),
                    "bool" => (!v.is_boolean(), "a bool".into()),
                    "string" => (!v.is_string(), "a string".into()),
                    "entity" => (!v.as_str().is_some_and(|s| ids.contains(s)), "an entity in this scene".into()),
                    _ => (false, String::new()),
                },
            };
            if bad {
                out.push(("scene-prop", id.clone(), format!("{id} - prop {k} is {v}, not {want}")));
            }
        }
        let hooks = list(&spec["hooks"]);
        let mut listens: Vec<(String, Json)> = Vec::new();
        for src in [&spec["listens"], &m["listens"]] {
            for (ev, xs) in src.as_object().into_iter().flatten() {
                for x in list(xs) {
                    if !listens.iter().any(|(e, y)| e == ev && *y == x) {
                        listens.push((ev.clone(), x));
                    }
                }
            }
        }
        for (ev, x) in listens {
            let from = if x.is_object() { x["from"].clone() } else { x.clone() };
            let from = from.as_str().unwrap_or_default().to_string();
            let hook = x.get("as").and_then(Json::as_str).unwrap_or(&ev).to_string();
            if !hooks.contains(&json!(format!("on-{hook}"))) {
                out.push(("scene-listens", id.clone(), format!("{id} - listens to {ev} but its script has no on-{hook} hook")));
            }
            if matches!(from.as_str(), "all" | ".." | "*") {
                continue;
            }
            let near = nearest(&ids, id, &from);
            let Some(sender) = by_id.get(near.as_str()) else {
                // A prefab child is there, but its script isn't looked at.
                if !ids.contains(&near) {
                    out.push(("scene-listens", id.clone(), format!("{id} - listens to {from:?} for {ev}, which isn't in this scene")));
                }
                continue;
            };
            let emits = sender.get("script").and_then(Json::as_str).and_then(|n| table.get(n)).map(|s| &s["emits"]);
            let emits: Option<Vec<String>> = match emits {
                Some(Json::Object(o)) => Some(o.keys().cloned().collect()),
                Some(Json::Array(a)) => Some(a.iter().filter_map(|e| e.as_str().map(str::to_string)).collect()),
                _ => None,
            };
            if let Some(es) = emits
                && !es.contains(&ev)
            {
                out.push(("scene-listens", id.clone(), format!("{id} - {near} doesn't emit {ev} (its script emits {})", es.join(", "))));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenes_are_checked_against_the_scripts() {
        let pre = "defmacro defscript [name & body]: nil\n".to_string();
        let main = "!ys-0\ndefscript door:\n  props::\n    speed: {type: number}\n    mode: {type: string, options: [slow, fast]}\n    key: {type: entity}\n  emits:: [opened]\n  defn on-toggle(e ev ctx): e\ndefscript bell:\n  defn on-opened(e ev ctx): e\n";
        let src = vec![("main.ys".to_string(), main.to_string())];
        let scene = "entities:\n- id: door1\n  script: door\n  props: {speed: fast, mode: slow, key: nobody}\n- {id: bell, script: bell, listens: {opened: [door1, ghost], closed: [door1], toggle: [all]}}\n- {id: lamp, script: lamp}\n- {id: gate, prefab: gate, props: {mode: middle}}\n";
        let data = json!({"entities": [
            {"id": "door1", "script": "door", "props": {"speed": "fast", "mode": "slow", "key": "nobody"}},
            {"id": "bell", "script": "bell", "listens": {"opened": ["door1", "ghost"], "closed": ["door1"], "toggle": ["all"]}},
            {"id": "lamp", "script": "lamp"},
            {"id": "gate", "prefab": "gate", "props": {"mode": "middle"}}]});
        let req = json!({"op": "lint", "only": ["main.ys"], "scenes": {"scenes/level.yaml": {"text": scene, "data": data}}, "prefabs": {"gate": {"script": "door", "props": {"speed": 2}}}});
        let ps = request(&req, &src, &pre).unwrap()["problems"].as_array().unwrap().clone();
        let got: Vec<String> = ps.iter().filter(|p| p["file"] == "scenes/level.yaml").map(|p| format!("{}:{} {} {}", p["line"], p["col"], p["rule"].as_str().unwrap_or(p["kind"].as_str().unwrap()), p["msg"].as_str().unwrap())).collect();
        let want = [
            "2:7 scene-prop door1 - prop speed is \"fast\", not a number",
            "2:7 scene-prop door1 - prop key is \"nobody\", not an entity in this scene",
            "5:8 scene-listens bell - listens to closed but its script has no on-closed hook",
            "5:8 scene-listens bell - door1 doesn't emit closed (its script emits opened)",
            "5:8 scene-listens bell - listens to \"ghost\" for opened, which isn't in this scene",
            "5:8 scene-listens bell - listens to toggle but its script has no on-toggle hook",
            "6:8 scene-script lamp - script \"lamp\" isn't defined (no defscript lamp in the code)",
            "7:8 scene-prop gate - prop mode is \"middle\", not one of [\"slow\",\"fast\"]",
        ];
        for w in want {
            assert!(got.contains(&w.to_string()), "{w} in {got:#?}");
        }
        assert_eq!(got.len(), want.len(), "{got:#?}");
        let off = json!({"op": "lint", "only": ["main.ys"], "scenes": req["scenes"], "config": {"rules": {"scene-prop": "off"}}});
        let ps = request(&off, &src, &pre).unwrap()["problems"].as_array().unwrap().clone();
        assert!(!ps.iter().any(|p| p["rule"] == "scene-prop" || p["msg"].as_str().unwrap().contains(" prop ")), "{ps:?}");
        // A game without defscripts may use `script:` for something of its own.
        let plain = vec![("main.ys".to_string(), "!ys-0
defn update(s in): s
".to_string())];
        let ps = request(&req, &plain, &pre).unwrap()["problems"].as_array().unwrap().clone();
        assert!(!ps.iter().any(|p| p["file"] == "scenes/level.yaml"), "{ps:?}");
        // A prefab child (and its own prefab's children) is in the scene too.
        let kids = json!({"entities": [
            {"id": "door1", "script": "door", "props": {"key": "door1/knob/pin"}},
            {"id": "bell", "script": "bell", "listens": {"opened": ["door1/knob"]}}]});
        let pfs = json!({"knob": {"children": {"pin": {}}}});
        let door = json!({"children": {"knob": {"prefab": "knob"}}});
        let mut kids = kids;
        kids["entities"][0]["children"] = door["children"].clone();
        let got = scene_problems(&kids, pfs.as_object(), &defscript::table(&Project::new(&src, &pre)));
        assert!(got.iter().all(|(_, _, m)| !m.contains("isn't in this scene") && !m.contains("not an entity")), "{got:?}");
        // The id is found at its own key, not at one ending in id.
        assert_eq!(id_at("entities:
- {grid: door1}
- {target-id: door1}
- {id: door1}
", "door1"), (4, 8, 13));
    }
}
