//! A server app's code as the engine's code analysis sees it
//! (crates/gay-ys-host/src/code.rs): what an isolate loads before the app
//! ([`isolate::PRELUDE`], [`isolate::SERVER_PRELUDE`] and the built-in
//! packages app.yaml `requires:`) in place of the game prelude. Used by
//! `gay-server lint`, and by `gay lsp` and the editor's Code tool for
//! a folder with an app.yaml, so all three know `html`, `redirect` or
//! `content-file` and none of them knows `draw-rect`.

use crate::{config::AppConfig, isolate, packages};
use serde_json::{Value, json};
use std::sync::OnceLock;

/// The server prelude's answers an app may define for itself
/// (isolate.rs `Isolate::load`), so defining them is not shadowing.
pub const HOOKS: &[&str] = &["not-found", "not-allowed"];

/// What an isolate has loaded when the app's program runs, as one YS file:
/// the prelude files, the server prelude, and the names it defines natively.
pub fn prelude() -> &'static str {
    static P: OnceLock<String> = OnceLock::new();
    P.get_or_init(|| {
        let mut p = String::from("!ys-0\n");
        for (_, src) in isolate::PRELUDE {
            p.push_str(src);
            p.push('\n');
        }
        p.push_str(isolate::SERVER_PRELUDE.strip_prefix("!ys-0\n").unwrap_or(isolate::SERVER_PRELUDE));
        p.push('\n');
        // Isolate::load defines these natively (the content: folders,
        // url-encode, base64-encode). Not `{}`: a flow mapping there is a syntax error that
        // empties the whole prelude.
        p.push_str("app-content =: hash-map()\n");
        p.push_str("defn url-encode(text): str(text)\n");
        p.push_str("defn base64-encode(text): str(text)\n");
        p
    })
}

/// Ask the analysis about the app whose app.yaml is `config` and whose
/// program on disk is `main` (None: not there). The request is the one the
/// engine takes (`op`, `files`, `only`, `file`, ...), naming the program as
/// app.yaml `main` does; the analysis reads a folder as a game's, so it sees
/// the program as main.ys and the packages as `plugins/<name>/<file>`, and
/// the answer names them back as the app does.
/// `own`: the plugin.yaml of the app's own plugins ([`crate::plugins::manifests`]).
pub fn answer(req: &Value, config: &AppConfig, main: Option<&str>, own: &[(String, String)]) -> Result<Value, String> {
    let requires: Vec<String> = config.requires.iter().filter(|n| !own.iter().any(|(o, _)| o == *n)).cloned().collect();
    answer_with(req, config.main.as_str(), main, &[], &crate::plugin_manifest::wasm_stubs(own), &requires, "app.yaml", prelude())
}

/// What `gay script` has loaded when a script runs: the server's
/// prelude, the script prelude, and the names the host defines natively.
pub fn script_prelude() -> &'static str {
    static P: OnceLock<String> = OnceLock::new();
    P.get_or_init(|| {
        let mut p = prelude().to_string();
        let sp = crate::script::SCRIPT_PRELUDE;
        p.push_str(sp.strip_prefix("!ys-0\n").unwrap_or(sp));
        p.push('\n');
        // crates/gay-devtools/src/script.rs and Script::start define these natively.
        p.push_str("ARGV =: vector()\nARGS =: vector()\nENV =: hash-map()\nCWD =: ''\n");
        p.push_str("defn warn(& xs): nil\n");
        p.push_str("defn yaml/dump(data): str(data)\n");
        p
    })
}

/// Ask the analysis about a script: `name` is its file name (as `only` and
/// `file` name it), `text` its code on disk, `files` the files it requires
/// ([`crate::script::required_files`]).
pub fn script_answer(req: &Value, name: &str, text: Option<&str>, files: &[(String, String)]) -> Result<Value, String> {
    let requires: Vec<String> = files.iter().map(|f| f.1.as_str()).chain(text).flat_map(crate::script::requires).collect();
    answer_with(req, name, text, files, &[], &requires, name, script_prelude())
}

/// `stubs`: files as [`crate::plugin_manifest::wasm_stubs`] gives them.
/// `place` names where `requires` came from, for an error: app.yaml, or the script.
fn answer_with(req: &Value, own: &str, main: Option<&str>, beside: &[(String, String)], stubs: &[(String, String)], requires: &[String], place: &str, prelude: &str) -> Result<Value, String> {
    let rename = |name: &str, from: &str, to: &str| if name == from { to.to_string() } else { name.to_string() };
    let mut req = req.clone();
    if own != "main.ys" {
        if let Some(Value::Object(files)) = req.get_mut("files") {
            // Only the program counts: a main.ys beside app.ys is not code.
            let program = files.remove(own);
            files.remove("main.ys");
            if let Some(t) = program {
                files.insert("main.ys".into(), t);
            }
        }
        if let Some(Value::Array(only)) = req.get_mut("only") {
            for f in only.iter_mut() {
                if let Some(s) = f.as_str() {
                    *f = json!(rename(s, own, "main.ys"));
                }
            }
        }
        if let Some(s) = req.get("file").and_then(Value::as_str) {
            req["file"] = json!(rename(s, own, "main.ys"));
        }
    }
    // asks blocks are plain code to the lint: `asks` is a do, `for-asks` a
    // doseq (lint.yaml's own lint-as for them wins).
    if req.get("op").and_then(Value::as_str).unwrap_or("lint") == "lint" {
        if !req.get("config").is_some_and(Value::is_object) {
            req["config"] = json!({});
        }
        let lint_as = req["config"].as_object_mut().map(|c| c.entry("lint-as").or_insert_with(|| json!({})));
        if let Some(Value::Object(m)) = lint_as {
            m.entry("asks").or_insert(json!("do"));
            m.entry("for-asks").or_insert(json!("doseq"));
        }
    }
    let mut disk = Vec::new();
    if let Some(t) = main {
        disk.push(("main.ys".to_string(), t.to_string()));
    }
    for (name, file, text) in packages::files_for(requires).map_err(|e| format!("{place}: {e}"))? {
        disk.push((format!("plugins/{name}/{file}"), packages::as_ys(text)));
    }
    disk.extend(stubs.iter().cloned());
    // A script's files are read as a plugin's, before its own code. Each has
    // a `requires` line of its own, which is no definition the others lose,
    // and its `defn-`, `defasks-` and `defkernel-` names are the whole script's, as `defn`'s are.
    for (path, text) in beside {
        let line = |l: &str| match ["defn", "defasks", "defkernel"].iter().find_map(|d| Some((d, l.strip_prefix(d)?.strip_prefix("- ")?))) {
            Some((d, rest)) => format!("{d} {rest}"),
            None if l.starts_with("requires") => String::new(),
            None => l.to_string(),
        };
        let text: Vec<String> = text.lines().map(line).collect();
        disk.push((format!("plugins/beside/{}", path.replace('/', ":")), text.join("\n")));
    }
    let mut a = gay_ys_host::code::answer(&req, &disk, prelude).map_err(|e| e.to_string())?;
    if let Some(Value::Array(problems)) = a.get_mut("problems") {
        problems.retain(|p| !(p["rule"] == "shadow-prelude" && HOOKS.iter().any(|h| p["msg"].as_str().is_some_and(|m| m.starts_with(&format!("{h} replaces "))))));
    }
    if own != "main.ys" {
        rename_files(&mut a, own);
    }
    Ok(a)
}

/// Every `"file": "main.ys"` in an answer becomes the app's own name.
fn rename_files(v: &mut Value, own: &str) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                if k == "file" && x == "main.ys" {
                    *x = json!(own);
                } else {
                    rename_files(x, own);
                }
            }
        }
        Value::Array(xs) => xs.iter_mut().for_each(|x| rename_files(x, own)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(a: &Value) -> Vec<(String, String, u64)> {
        a["problems"].as_array().unwrap().iter().map(|p| (p["file"].as_str().unwrap().to_string(), p["rule"].as_str().unwrap().to_string(), p["line"].as_u64().unwrap())).collect()
    }

    /// The server prelude is known, the game prelude's drawing is not, and
    /// the hooks are not shadowing.
    #[test]
    fn knows_the_server_prelude() {
        let main = "!ys-0\ndefn home(req): redirect(\"/\")\ndefn bad(req): draw-rect(0 0 1 1)\ndefn not-found(req): text(404 \"none\")\nroutes =:: [[GET, /, home]]\n";
        let a = answer(&json!({"op": "lint"}), &AppConfig::default(), Some(main), &[]).unwrap();
        assert_eq!(rules(&a), vec![("main.ys".into(), "unknown-name".into(), 3)]);
        // Completion offers the server's names.
        let c = answer(&json!({"op": "complete", "prefix": "redir", "file": "main.ys", "line": 2}), &AppConfig::default(), Some(main), &[]).unwrap();
        assert!(c.to_string().contains("\"redirect\""), "{c}");
    }

    /// app.yaml `main` names the program in the request and the answer;
    /// unsaved text in `files` wins over the disk.
    #[test]
    fn names_the_program_as_the_app_does() {
        let config = AppConfig { main: "app.ys".into(), ..AppConfig::default() };
        let disk = "!ys-0\ndefn home(req): text(\"hi\")\nroutes =:: [[GET, /, home]]\n";
        let req = json!({"op": "lint", "only": ["app.ys"], "files": {"app.ys": "!ys-0\ndefn home(req): nosuch(req)\nroutes =:: [[GET, /, home]]\n"}});
        let a = answer(&req, &config, Some(disk), &[]).unwrap();
        assert_eq!(rules(&a), vec![("app.ys".into(), "unknown-name".into(), 2)]);
        let d = answer(&json!({"op": "def-of", "name": "home", "file": "app.ys", "line": 3}), &config, Some(disk), &[]).unwrap();
        assert_eq!((d["file"].as_str(), d["line"].as_u64()), (Some("app.ys"), Some(2)), "{d}");
    }
}
