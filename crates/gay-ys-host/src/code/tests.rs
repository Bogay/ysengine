use super::*;

fn lint(files: &[(&str, &str)], prelude: &str) -> Vec<Json> {
    let src: Vec<(String, String)> = files.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let r = request(&json!({"op": "lint"}), &src, prelude).unwrap();
    r["problems"].as_array().unwrap().clone()
}

fn kinds(ps: &[Json]) -> Vec<(String, u64, String)> {
    ps.iter().map(|p| (p["kind"].as_str().unwrap().to_string(), p["line"].as_u64().unwrap(), p["msg"].as_str().unwrap().to_string())).collect()
}

const PRE: &str = "# Keep x between lo and hi.\ndefn clamp(x lo hi): max(lo min(hi x))\ndefn pick(xs i=0): nth(xs i)\n";

fn refs(files: &[(&str, &str)], req: Json) -> Vec<(String, u64, u64, bool)> {
    let src: Vec<(String, String)> = files.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let mut req = req;
    req["op"] = json!("refs");
    let r = request(&req, &src, PRE).unwrap();
    r["refs"].as_array().unwrap().iter().map(|x| (x["file"].as_str().unwrap().to_string(), x["line"].as_u64().unwrap(), x["col"].as_u64().unwrap(), x["decl"].as_bool().unwrap())).collect()
}

#[test]
fn references_mean_the_same_name() {
    let main = "!ys-0\ndefn init(env):: {n: 0}\ndefn update(s in):\n  n =: helper(s.n) # helper\n  =>: assoc(s \"helper\" n)\ndefn view(s):\n  n =: 1\n  =>: vector(helper(n) s.helper)\n";
    let other = "!ys-0\n# Doubles x.\ndefn helper(x): x * 2\ndefn twice(x): helper(helper(x))\n";
    let files = [("main.ys", main), ("src/10-a.ys", other)];
    // A game definition: its uses in every file, not strings, comments or keys.
    let all = refs(&files, json!({"name": "helper", "file": "main.ys", "line": 4}));
    assert_eq!(all, vec![
        ("main.ys".into(), 4, 8, false),
        ("main.ys".into(), 8, 14, false),
        ("src/10-a.ys".into(), 3, 6, true),
        ("src/10-a.ys".into(), 4, 16, false),
        ("src/10-a.ys".into(), 4, 23, false),
    ]);
    let uses = refs(&files, json!({"name": "helper", "file": "main.ys", "line": 4, "decl": false}));
    assert_eq!(uses.len(), 4);
    // A local: only in its own scope (update's n, not view's).
    let n = refs(&files, json!({"name": "n", "file": "main.ys", "line": 5}));
    assert_eq!(n, vec![("main.ys".into(), 4, 3, true), ("main.ys".into(), 5, 24, false)]);
    // A prelude definition: in the game and in the prelude itself.
    let clamp = refs(&[("main.ys", "!ys-0\ndefn a(x): clamp(x 0 1)\n")], json!({"name": "clamp", "file": "main.ys", "line": 2}));
    assert_eq!(clamp, vec![("main.ys".into(), 2, 12, false), (PRELUDE_FILE.into(), 2, 6, true)]);
    // A `.name(` call is a use; on a let's own line, the right side
    // reads the outer name (given the column).
    let m = "!ys-0\ndefn twice(x): x * 2\ndefn a(x):\n  x =: x.twice()\n  =>: x\n";
    let at = |line, col| refs(&[("main.ys", m)], json!({"name": "x", "file": "main.ys", "line": line, "col": col}));
    assert_eq!(at(3, 8), vec![("main.ys".into(), 3, 8, true), ("main.ys".into(), 4, 8, false)]);
    assert_eq!(at(4, 8), at(3, 8));
    assert_eq!(at(4, 3), vec![("main.ys".into(), 4, 3, true), ("main.ys".into(), 5, 7, false)]);
    let twice = refs(&[("main.ys", m)], json!({"name": "twice", "file": "main.ys", "line": 4}));
    assert_eq!(twice, vec![("main.ys".into(), 2, 6, true), ("main.ys".into(), 4, 10, false)]);
    let src: Vec<(String, String)> = vec![("main.ys".into(), main.into())];
    assert_eq!(request(&json!({"op": "refs", "name": "nope", "file": "main.ys", "line": 2}), &src, PRE), Err(CodeError::NoDefinition("nope".into())));
}

#[test]
fn a_plugins_private_names_are_its_own() {
    let a = "defn a/x(n): step(n)\ndefn- step(n): n + 1\ndefn- clamp(n): n\n";
    let a2 = "defn a/y(n): step(n) + clamp(n)\n";
    let b = "defn b/x(n): step(n 2)\ndefn- step(n k): n + k\n";
    let main = "!ys-0\ndefn step(): 1\ndefn go(): step() + clamp(1 2 3) + a/x(1)\n";
    let files = [("plugins/a/10-a.ys", a), ("plugins/a/20-a.ys", a2), ("plugins/b/10-b.ys", b), ("main.ys", main)];
    assert_eq!(kinds(&lint(&files, PRE)), vec![]);
    // Another plugin's private name is unknown, and the message says whose it is.
    let main = "!ys-0\ndefn go(): step(1)\n";
    let files = [("plugins/a/10-a.ys", a), ("main.ys", main)];
    assert_eq!(kinds(&lint(&files, PRE)), vec![("unknown".into(), 2, "unknown name step: it is private to plugin a (plugins/a/10-a.ys, line 2)".into())]);
    // Uses, completion and definitions keep to the plugin too.
    let files = [("plugins/a/10-a.ys", a), ("plugins/b/10-b.ys", b), ("main.ys", "!ys-0\nstep =: 3\nk =: step\n")];
    let uses = |file: &str, line: u32| refs(&files, json!({"name": "step", "file": file, "line": line})).into_iter().map(|r| (r.0, r.1)).collect::<Vec<_>>();
    assert_eq!(uses("plugins/a/10-a.ys", 1), [("plugins/a/10-a.ys".to_string(), 1), ("plugins/a/10-a.ys".to_string(), 2)]);
    assert_eq!(uses("main.ys", 3), [("main.ys".to_string(), 2), ("main.ys".to_string(), 3)]);
    let src: Vec<(String, String)> = files.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let at = |file: &str| request(&json!({"op": "def-of", "name": "step", "file": file, "line": 1}), &src, PRE).unwrap()["file"].clone();
    assert_eq!((at("plugins/b/10-b.ys"), at("main.ys")), (json!("plugins/b/10-b.ys"), json!("main.ys")));
    // In the game's own files `defn-` is `defn`.
    let files = [("src/10-a.ys", "defn- half(n): n / 2\n"), ("main.ys", "!ys-0\ndefn go(): half(3)\n")];
    assert_eq!(kinds(&lint(&files, PRE)), vec![]);
}

#[test]
fn a_defn_of_one_asks_block_could_be_defasks() {
    let src = "!ys-0\ndefn one(a):\n  asks:\n    x =: a\n\n    =>: x\n\ndefn- two(): one(1)\ndefn- three(a=1):\n  asks: one(a)\ndefasks four(a):\n  one: a\n\
               defn five(a):\n  asks:\n    one: a\n  two:\ndefn six(a):\n  b =: a\n  asks:\n    one: b\n# lint: allow(defn-of-asks)\ndefn seven():\n  asks:\n    one: 1\n";
    let at: Vec<(u32, &str, &str)> = super::asks::defns_of_asks(src);
    assert_eq!(at, [(2, "defn", "one"), (9, "defn-", "three"), (22, "defn", "seven")]);
    let found = |config: Json| {
        let sources = [("main.ys".to_string(), src.to_string())];
        let r = request(&json!({"op": "lint", "config": config}), &sources, PRE).unwrap();
        let ps = r["problems"].as_array().unwrap().clone();
        ps.into_iter().filter(|p| p["rule"] == "defn-of-asks").map(|p| p["line"].as_u64().unwrap()).collect::<Vec<_>>()
    };
    assert_eq!(found(json!({"lint-as": {"asks": "do"}})), [2, 9]);
    assert!(found(json!({})).is_empty(), "a game has no asks");
}

#[test]
fn defasks_defines_a_function() {
    let a = "defasks a/x(n):\n  m =: step(n)\n  =>: m\ndefasks- step(n): n\n";
    assert_eq!(public_names(a), [(1, 9, "a/x".to_string())]);
    assert_eq!(private_names(&[a]), ["step"]);
    // The stand-in for the server prelude's `asks` takes one line.
    let main = "!ys-0\ndefn asks(x): x\ndefn go(): step(1) + a/x(1 2)\n";
    let files = [("plugins/a/10-a.ys", a.replace("  m =: step(n)\n  =>: m\n", "  step: n\n")), ("main.ys", main.to_string())];
    let files: Vec<(&str, &str)> = files.iter().map(|(f, t)| (*f, t.as_str())).collect();
    let got: Vec<String> = kinds(&lint(&files, PRE)).into_iter().map(|p| p.2).collect();
    assert!(got.iter().any(|m| m.starts_with("unknown name step: it is private to plugin a")), "{got:?}");
    assert!(got.iter().any(|m| m.contains("a/x") && m.contains('2')), "a wrong number of arguments: {got:?}");
    let src: Vec<(String, String)> = files.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let r = request(&json!({"op": "def-of", "name": "a/x", "file": "main.ys", "line": 3}), &src, PRE).unwrap();
    assert_eq!((&r["file"], &r["line"]), (&json!("plugins/a/10-a.ys"), &json!(1)));
}

#[test]
fn clean_code_has_no_problems() {
    let main = "!ys-0\ndefn init(env):: {n: 0}\ndefn update(s in):\n  n =: clamp(s.n 0 10)\n  =>: assoc(s \"n\" pick([n] 0))\n";
    assert_eq!(kinds(&lint(&[("main.ys", main)], PRE)), vec![]);
}

#[test]
fn unknown_names_wrong_arity_and_unused_locals() {
    let main = "!ys-0\ndefn update(s in):\n  dead =: 3\n  n =: clamp(s.n 0)\n  =>: assoc(s \"n\" (n + nope))\n";
    let ps = lint(&[("main.ys", main)], PRE);
    let k = kinds(&ps);
    assert!(k.contains(&("unused".into(), 3, "dead is never used".into())), "{k:?}");
    assert!(k.iter().any(|(kind, line, msg)| kind == "arity" && *line == 4 && msg.contains("takes 3 arguments, not 2")), "{k:?}");
    assert!(k.contains(&("unknown".into(), 5, "unknown name nope".into())), "{k:?}");
    let unknown = ps.iter().find(|p| p["kind"] == "unknown").unwrap();
    // `  =>: assoc(s "n" (n + nope))`: nope is at column 24.
    assert_eq!((unknown["col"].as_u64(), unknown["end"].as_u64()), (Some(24), Some(27)));
}

/// A plugin's names have a slash (`hex/distance`), so a misspelt one is found like any other.
#[test]
fn a_slash_name_nothing_defines_is_unknown() {
    let main = "!ys-0\ndefn hex/add(a b): a + b\ndefn a():\n  x =: hex/add(1 2)\n  y =: hex/ad(1 2)\n  z =: hexx/add(1 2)\n  j =: json/dump(clojure::string/trim(' a'))\n  =>: vector(x y z j)\n";
    let k = kinds(&lint(&[("main.ys", main)], PRE));
    let unknown: Vec<(u64, &str)> = k.iter().filter(|k| k.0 == "unknown").map(|k| (k.1, k.2.as_str())).collect();
    assert_eq!(unknown, [(5, "unknown name hex/ad"), (6, "unknown name hexx/add")], "{k:?}");
}

#[test]
fn default_arguments_make_two_arities() {
    let main = "!ys-0\ndefn a(): pick([1]) + pick([1] 0) + pick([1] 0 1)\n";
    let k = kinds(&lint(&[("main.ys", main)], PRE));
    assert_eq!(k.len(), 1, "{k:?}");
    assert!(k[0].2.contains("takes 1 or 2 arguments, not 3"), "{k:?}");
}

#[test]
fn layout_only_when_asked() {
    let src = vec![("main.ys".to_string(), "defn f(x):  \r\n  x\t\n\n\n".to_string())];
    let plain = request(&json!({"op": "lint"}), &src, PRE).unwrap();
    assert!(plain["problems"].as_array().unwrap().iter().all(|p| p["kind"] != "layout"), "{plain}");
    let r = request(&json!({"op": "lint", "layout": true, "max-line": 8}), &src, PRE).unwrap();
    let layout: Vec<(u64, &str, &str)> = r["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["kind"] == "layout")
        .map(|p| (p["line"].as_u64().unwrap(), p["rule"].as_str().unwrap(), p["msg"].as_str().unwrap()))
        .collect();
    assert_eq!(
        layout,
        vec![
            (1, "crlf", "CRLF line ends (\\r\\n); use \\n"),
            (1, "long-line", "line is 12 characters, longer than 8"),
            (1, "trailing-whitespace", "trailing whitespace"),
            (2, "trailing-whitespace", "trailing whitespace"),
            (3, "trailing-blank-lines", "2 blank lines at the end of the file"),
        ]
    );
    let r = request(&json!({"op": "lint", "layout": true}), &[("main.ys".to_string(), "x =: 1\nprintln: x".to_string())], PRE).unwrap();
    let ps = r["problems"].as_array().unwrap();
    assert!(ps.iter().any(|p| p["rule"] == "final-newline" && p["line"] == 2), "{r}");
    let clean = request(&json!({"op": "lint", "layout": true, "max-line": 80}), &[("main.ys".to_string(), "x =: 1\nprintln: x\n".to_string())], PRE).unwrap();
    assert!(clean["problems"].as_array().unwrap().is_empty(), "{clean}");
    // Trailing spaces in a block scalar are text, which fmt keeps: not flagged.
    let block = "defn f():\n  s =: |\n    two spaces  \n  =>: s   \n";
    let ws: Vec<usize> = layout_problems("a.ys", block, None).iter().map(|p| p.line as usize).collect();
    assert_eq!(ws, vec![4]);
}

#[test]
fn lint_yaml_levels_and_allow_comments() {
    let src = vec![("main.ys".to_string(), "defn f(a):\n  b =: 1\n  c =: 2  # lint: allow(unused-local)\n  =>: nosuch(a)\n".to_string())];
    let lint = |req: Json| {
        let r = request(&req, &src, PRE).unwrap();
        r["problems"].as_array().unwrap().iter().map(|p| (p["rule"].as_str().unwrap().to_string(), p["line"].as_u64().unwrap(), p["severity"].as_str().unwrap().to_string())).collect::<Vec<_>>()
    };
    let s = |r: &str, l: u64, sev: &str| (r.to_string(), l, sev.to_string());
    assert_eq!(lint(json!({"op": "lint"})), vec![s("unused-local", 2, "warning"), s("unknown-name", 4, "error")], "c is allowed by its comment");
    let cfg = json!({"rules": {"unused-local": "error", "unknown-name": "off"}, "groups": {"nope": "off"}});
    let got = lint(json!({"op": "lint", "config": cfg}));
    assert_eq!(got, vec![s("lint-config", 1, "warning"), s("unused-local", 2, "error")]);
    let r = request(&json!({"op": "lint", "config": cfg}), &src, PRE).unwrap();
    assert_eq!(r["problems"][0]["file"], "lint.yaml");
    assert_eq!(r["problems"][1]["group"], "suspicious");
    let got = lint(json!({"op": "lint", "config": cfg, "overrides": {"correctness": "error", "suspicious": "off"}}));
    assert_eq!(got, vec![s("lint-config", 1, "error"), s("unknown-name", 4, "error")], "the command line wins");
    let rules = request(&json!({"op": "rules"}), &[], PRE).unwrap();
    assert!(rules["rules"].as_array().unwrap().iter().any(|r| r["id"] == "wrong-arity" && r["group"] == "correctness" && r["level"] == "error"));
}

#[test]
fn format_op() {
    let r = request(&json!({"op": "format", "text": "x =: 1  \r\n\n"}), &[], PRE).unwrap();
    assert_eq!(r, json!({"changed": true, "text": "x =: 1\n"}));
    let r = request(&json!({"op": "format", "text": "x =: 1\n"}), &[], PRE).unwrap();
    assert_eq!(r["changed"], false);
    let e = request(&json!({"op": "format", "text": "defn f(x):  \n  x =: \"a: b\" c\n  nope\n"}), &[], PRE).unwrap_err();
    assert!(matches!(e, CodeError::Format(_)), "{e:?}");
}

#[test]
fn every_problem_names_its_rule() {
    let src = vec![("main.ys".to_string(), "defn clamp(x): x\ndefn list(x): x\ndefn f(a):\n  b =: 1\n  =>: nosuch(clamp(a 2))\n".to_string())];
    let r = request(&json!({"op": "lint"}), &src, PRE).unwrap();
    let mut rules: Vec<&str> = r["problems"].as_array().unwrap().iter().map(|p| p["rule"].as_str().unwrap()).collect();
    rules.sort();
    assert_eq!(rules, vec!["shadow-core", "shadow-prelude", "unknown-name", "unused-local", "wrong-arity"], "{r}");
}

#[test]
fn names_from_other_files_and_shadowing() {
    let main = "!ys-0\ndefn init(env): helper(1)\n";
    let other = "!ys-0\ndefn helper(x): x\ndefn list(x): x\ndefn clamp(x): x\n";
    let k = kinds(&lint(&[("main.ys", main), ("src/10-a.ys", other)], PRE));
    assert!(k.iter().any(|(kind, line, _)| kind == "shadow" && *line == 3), "{k:?}");
    assert!(k.iter().any(|(kind, line, msg)| kind == "shadow" && *line == 4 && msg.contains("prelude")), "{k:?}");
    // clamp is the game's now: one argument is right.
    assert!(!k.iter().any(|(kind, ..)| kind == "unknown" || kind == "arity"), "{k:?}");
}

#[test]
fn syntax_errors_name_their_place() {
    let k = kinds(&lint(&[("main.ys", "!ys-0\ndefn a(:\n  b c d: e\n")], PRE));
    assert_eq!(k.len(), 1, "{k:?}");
    assert_eq!(k[0].0, "syntax");
}

/// A `": "` in a string: the hint, and the line of the file itself (also
/// without a `!ys` header), with no second place from the joined source.
#[test]
fn colon_in_a_string_is_explained_at_the_files_own_line() {
    let body = "defn view(s):\n  x =: 1\n  y =: str(\"Tools: \" 1)\n  =>: x\n";
    for (text, line) in [(format!("!ys-0\n{body}"), 4), (body.to_string(), 3)] {
        let k = kinds(&lint(&[("main.ys", &text)], PRE));
        assert_eq!(k.len(), 1, "{k:?}");
        assert_eq!((k[0].0.as_str(), k[0].1), ("syntax", line), "{k:?}");
        assert!(k[0].2.contains("hint: likely a ': ' inside a plain scalar"), "{k:?}");
        assert!(!k[0].2.contains(" at L"), "{k:?}");
    }
}

#[test]
fn mixed_infix_in_call_arguments_is_flagged_at_its_line() {
    let main = "!ys-0\ndefn view(s):\n  x =: 1\n  y =: vector((x * 2) + (x / 2) 5)\n  =>: y\n";
    let ps = lint(&[("main.ys", main)], PRE);
    let k = kinds(&ps);
    assert_eq!(k.len(), 1, "{k:?}");
    assert_eq!((k[0].0.as_str(), k[0].1), ("syntax", 4), "{k:?}");
    assert!(k[0].2.contains("`+` follows a parenthesised group"), "{k:?}");
    assert_eq!(ps[0]["rule"], "infix-run-in-args", "{ps:?}");
}

/// app-id-domain: an app-id from another domain than the id's warns
/// (a fork that kept it); one that only renames the name part, or no
/// id, doesn't; `# lint: allow` takes it back.
#[test]
fn app_id_from_another_domain_warns() {
    let rules = |main: &str| {
        lint(&[("main.ys", main)], PRE).iter().filter(|p| p["rule"] == "app-id-domain").map(|p| p["line"].as_u64().unwrap()).collect::<Vec<_>>()
    };
    assert_eq!(rules("!ys-0\ndefn config()::\n  package:\n    id: alice.dev/farm\n    app-id: dev.bogay.farm\n"), [5]);
    assert!(rules("!ys-0\ndefn config()::\n  package: {id: bogay.dev/farm, app-id: dev.bogay.farm-days}\n").is_empty());
    assert!(rules("!ys-0\ndefn config()::\n  package: {app-id: dev.bogay.farm}\n").is_empty());
    assert!(rules("!ys-0\ndefn config()::\n  package:\n    id: alice.dev/farm\n    app-id: dev.bogay.farm # lint: allow(app-id-domain)\n").is_empty());
}

#[test]
fn config_keys_the_host_knows_and_perf() {
    let main = "!ys-0\ndefn config()::\n  title: Pong\n  widht: 640\ndefn view(s): Math/sin(s)\n";
    let src = vec![("main.ys".to_string(), main.to_string())];
    let ask = |extra: Json| {
        let mut r = json!({"op": "lint", "only": ["main.ys"]});
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        request(&r, &src, PRE).unwrap()["problems"].as_array().unwrap().clone()
    };
    let got = |ps: &[Json]| ps.iter().map(|p| format!("{}:{} {} {}", p["line"], p["col"], p["rule"].as_str().unwrap(), p["severity"].as_str().unwrap())).collect::<Vec<_>>();
    let ps = ask(json!({"config-keys": ["title", "width"]}));
    assert_eq!(got(&ps), ["5:15 math-interop error", "4:3 unknown-config-key warning"], "{ps:?}");
    assert!(ps[1]["msg"].as_str().unwrap().contains("did you mean \"width\""), "{ps:?}");
    assert_eq!(ps[1]["group"], "engine");
    // Groups: the nearest key beside it, then anywhere; a key that moved is
    // an error; `plugins:` holds the plugins' own keys.
    let main = "!ys-0\ndefn config()::\n  http: [a.dev]\n  zoom: 2\n  window: {icn: i, zoom: 1}\n  online:\n    seat: open\n  resizeable: true\n  plugins: {a: {b: 1}}\n";
    let known = json!({"op": "lint", "only": ["main.ys"], "config-keys": ["http", "http.hosts", "window", "window.zoom", "window.icon", "window.resizable", "online", "online.seats", "plugins"],
                       "config-moved": {"http": "http.hosts", "zoom": "window.zoom"}});
    let ps = request(&known, &[("main.ys".to_string(), main.to_string())], PRE).unwrap()["problems"].as_array().unwrap().clone();
    let got2: Vec<String> = ps.iter().map(|p| format!("{}:{}-{} {} {}", p["line"], p["col"], p["end"], p["severity"].as_str().unwrap(), p["msg"].as_str().unwrap())).collect();
    assert_eq!(got2, [
        "3:3-6 error config key \"http\" moved, and the game doesn't start with it here: write http: {hosts: ..}",
        "4:3-6 error config key \"zoom\" moved, and the game doesn't start with it here: write window: {zoom: ..}",
        "5:12-14 warning config key \"window.icn\" is not one the engine reads: did you mean \"window.icon\"?",
        "7:5-8 warning config key \"online.seat\" is not one the engine reads: did you mean \"online.seats\"?",
        "8:3-12 warning config key \"resizeable\" is not one the engine reads: did you mean \"window.resizable\"?",
    ]);
    // Without the host's keys (the browser today) nothing is said.
    assert_eq!(got(&ask(json!({}))), ["5:15 math-interop error"]);
    let off = ask(json!({"config-keys": ["title"], "config": {"groups": {"engine": "off", "correctness": "warning"}}}));
    assert_eq!(got(&off), ["5:15 math-interop warning"]);
}

#[test]
fn lint_as_rule_functions_and_package_rules() {
    let main = "!ys-0\ndefmacro defsystem [name args & body]: nil\ndefsystem step(s dt):\n  s + dt\ndefsystem bad(s):\n  nosuch(s)\ndefn update(s in): say(s)\n";
    let src = vec![("main.ys".to_string(), main.to_string())];
    let ask = |r: Json| request(&r, &src, PRE).unwrap()["problems"].as_array().unwrap().clone();
    let rules = |ps: &[Json]| ps.iter().map(|p| format!("{}:{}", p["line"], p["rule"].as_str().unwrap())).collect::<Vec<_>>();
    // Without lint-as the macro's body isn't checked.
    let plain = ask(json!({"op": "lint", "only": ["main.ys"]}));
    assert!(!rules(&plain).contains(&"6:unknown-name".to_string()), "{plain:?}");
    // With it, defsystem is a defn: its unknown name is found, and the
    // names it defines are known.
    let config = json!({"lint-as": {"defsystem": "defn"}, "custom": [{"id": "g/no-say", "function": "lint-say", "message": "no say here"}]});
    let files = json!([["lint/rules.ys", "defn lint-say(form ctx): (str(first(form)) == \"say\") && (ctx.defn == \"update\")\n"]]);
    let pkg = json!({"physics": {"config": {"custom": [{"id": "no-move", "pattern": "move($$$)", "group": "engine"}], "lint-as": {"defsystem": "fn"}},
                                 "files": []}});
    let src2 = vec![("main.ys".to_string(), format!("{main}x =: move(1 2)\n"))];
    let ps = request(&json!({"op": "lint", "only": ["main.ys"], "config": config, "lint-files": files, "packages": pkg}), &src2, PRE).unwrap()["problems"].as_array().unwrap().clone();
    let got = rules(&ps);
    assert!(got.contains(&"6:unknown-name".to_string()), "{got:?}");
    assert!(got.contains(&"7:g/no-say".to_string()), "{got:?}");
    assert!(got.contains(&"8:physics/no-move".to_string()), "the package's rule, under its name: {got:?}");
    assert!(!got.iter().any(|g| g.contains("lint-config")), "the game's lint-as wins quietly: {ps:?}");
    // The analysis cache doesn't keep lint-as for the next request.
    assert!(!rules(&ask(json!({"op": "lint", "only": ["main.ys"]}))).contains(&"6:unknown-name".to_string()));
}

#[test]
fn native_plugin_rules() {
    let main = "!ys-0\n\
                defn ui(s)::\n  rows: [1, 1]\n  children:\n  - paragraph: hi\n    id: top\n  - paragraph: there\n    id: top\n\
                defn rows(t):\n  table/query t::\n    wher: []\n\
                defn talk():\n  yarn/compile: |\n    title: a\n    ---\n    <<if>>\n    ===\n\
                defn fine(t):\n  table/query t::\n    where: []\n\
                defn show(s):\n  tui/buffer: ui(s) {}\n";
    let src = vec![("main.ys".to_string(), main.to_string())];
    let ask = |r: Json| request(&r, &src, PRE).unwrap()["problems"].as_array().unwrap().clone();
    let got = |ps: &[Json]| ps.iter().map(|p| format!("{}:{}:{} {} {}", p["line"], p["col"], p["end"], p["rule"].as_str().unwrap(), p["severity"].as_str().unwrap())).collect::<Vec<_>>();
    let ps = ask(json!({"op": "lint", "only": ["main.ys"]}));
    let g = got(&ps);
    let plugins: Vec<&String> = g.iter().filter(|r| r.contains('/')).collect();
    assert_eq!(plugins, ["8:9:11 tui/duplicate-id error", "11:5:8 table/unknown-option error", "13:3:14 yarn/bad-script error"], "{ps:?}");
    let msg = |id: &str| ps.iter().find(|p| p["rule"] == id).unwrap()["msg"].as_str().unwrap().to_string();
    assert!(msg("table/unknown-option").contains("it takes where, search"), "{ps:?}");
    assert!(msg("yarn/bad-script").starts_with("this Yarn doesn't compile:"), "{ps:?}");
    assert!(msg("tui/duplicate-id").contains("\"top\""), "{ps:?}");
    assert_eq!(ps.iter().find(|p| p["rule"] == "tui/duplicate-id").unwrap()["kind"], "plugin");
    // lint.yaml sets their levels like any rule's.
    let off = ask(json!({"op": "lint", "only": ["main.ys"], "config": {"rules": {"tui/duplicate-id": "off", "yarn/bad-script": "warning"}}}));
    let g = got(&off);
    assert!(!g.iter().any(|r| r.contains("tui/")), "{g:?}");
    assert!(g.contains(&"13:3:14 yarn/bad-script warning".to_string()), "{g:?}");
    // --rules lists them.
    let all = crate::rules::rules_json();
    assert!(all["rules"].as_array().unwrap().iter().any(|r| r["id"] == "yarn/bad-script" && r["level"] == "error"));
}

#[test]
fn plugin_rules_only_for_games_that_use_the_plugin() {
    // No tui call: a tree of ids and children isn't a tui ui; a game's
    // own table/query and yarn/compile aren't the plugins'.
    let main = "!ys-0\n\
                defn tree():\n  =>::\n    id: root\n    rows: [1]\n    children:\n    - id: a\n    - id: a\n\
                defn table/query(t o): o\n\
                defn yarn/compile(x): x\n\
                defn draw(s):\n  =>: vector(table/query(1 {\"wher\" 1}) yarn/compile(\"<<if>>\") tree())\n";
    let src = vec![("main.ys".to_string(), main.to_string())];
    let ps = request(&json!({"op": "lint"}), &src, PRE).unwrap()["problems"].as_array().unwrap().clone();
    assert!(!ps.iter().any(|p| p["kind"] == "plugin"), "{ps:?}");
    // A tui game: an editor-style tree (no rows or cols) is still not a ui node.
    let main = "!ys-0\n\
                defn tree():\n  =>::\n    id: root\n    children:\n    - id: a\n    - id: a\n\
                defn draw(s):\n  =>: tui/buffer({\"paragraph\" \"hi\"} {})\n";
    let src = vec![("main.ys".to_string(), main.to_string())];
    let ps = request(&json!({"op": "lint"}), &src, PRE).unwrap()["problems"].as_array().unwrap().clone();
    assert!(!ps.iter().any(|p| p["kind"] == "plugin"), "{ps:?}");
}

#[test]
fn every_plugin_rule_loads() {
    let mut c = crate::rules::Config::default();
    c.add_plugins();
    assert!(c.problems.is_empty(), "{:?}", c.problems);
    for p in crate::plugins::all() {
        for r in p.rules() {
            assert!(r.id.chars().all(|ch| ch.is_ascii_lowercase() || ch == '-'), "{}/{} is kebab-case", p.name(), r.id);
        }
    }
}

#[test]
fn traps_are_flagged_at_their_line() {
    let main = "!ys-0\ndefn update(s in):\n  m =: update(s :a inc)\n  =>: m\ndefn draw(s):\n  x =: clojure.string/join(\", \" s)\n  y =: x + 1 * 2\n  =>: vector(x y)\n";
    let ps = lint(&[("main.ys", main)], PRE);
    let got: Vec<(String, u64)> = ps.iter().map(|p| (p["rule"].as_str().unwrap().to_string(), p["line"].as_u64().unwrap())).collect();
    assert_eq!(
        got,
        [("core-update".to_string(), 3), ("namespace-slash".to_string(), 6), ("mixed-operators".to_string(), 7)],
        "the namespace-slash one has no unknown-name beside it: {ps:?}"
    );
    assert!(ps.iter().all(|p| p["group"] == "correctness" && p["severity"] == "error"), "{ps:?}");
}

#[test]
fn completes_locals_game_prelude_and_core_names() {
    let main = "!ys-0\ndefn update(s in):\n  claw =: 1\n  =>: s\ndefn clay(): 2\n";
    let src = vec![("main.ys".to_string(), main.to_string())];
    let r = request(&json!({"op": "complete", "prefix": "cla", "file": "main.ys", "line": 4}), &src, PRE).unwrap();
    let names: Vec<&str> = r["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names[..3.min(names.len())], ["claw", "clay", "clamp"], "{names:?}");
    let r = request(&json!({"op": "complete", "prefix": "assoc-"}), &src, PRE).unwrap();
    assert_eq!(r["items"][0]["name"], "assoc-in");
    assert_eq!(r["items"][0]["kind"], "core");
}

#[test]
fn completes_package_addresses_the_caller_lists() {
    let src = vec![("main.ys".to_string(), "!ys-0\n".to_string())];
    let addresses = json!([{"name": "pack://ui/blue", "kind": "address"}, {"name": "pack://ui/click", "kind": "address"}, {"name": "pack://sfx/b", "kind": "address"}]);
    let names = |prefix: &str| -> Vec<String> {
        let r = request(&json!({"op": "complete", "prefix": prefix, "addresses": addresses}), &src, PRE).unwrap();
        r["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(names("pack://ui/"), ["pack://ui/blue", "pack://ui/click"]);
    assert_eq!(names("pack://"), ["pack://ui/blue", "pack://ui/click", "pack://sfx/b"]);
    assert_eq!(names("pack://ui/blue"), Vec::<String>::new());
    let r = request(&json!({"op": "complete", "prefix": "pack://"}), &src, PRE).unwrap();
    assert_eq!(r["items"], json!([]), "no addresses listed, none offered");
}

/// Native plugins' functions are core names: completed, and not unknown.
#[cfg(feature = "spatial")]
#[test]
fn knows_native_plugin_functions() {
    let main = "!ys-0\ndefn update(s in):\n  =>: spatial/pairs(spatial/grid(s.ents 16))\n";
    let src = vec![("main.ys".to_string(), main.to_string())];
    let r = request(&json!({"op": "complete", "prefix": "spatial/p"}), &src, PRE).unwrap();
    assert_eq!((r["items"][0]["name"].as_str(), r["items"][0]["kind"].as_str()), (Some("spatial/pairs"), Some("core")), "{r}");
    assert_eq!(r["items"][0]["sig"], "spatial/pairs(g r?)", "{r}");
    let r = request(&json!({"op": "def-of", "name": "spatial/near"}), &src, PRE).unwrap();
    assert!(r["doc"].as_str().unwrap().contains("within r of [x y]"), "{r}");
    let r = request(&json!({"op": "lint"}), &src, PRE).unwrap();
    assert_eq!(r["problems"], json!([]), "{r}");
}

#[test]
fn def_of_finds_locals_game_and_prelude_definitions() {
    let main = "!ys-0\ndefn update(s in):\n  claw =: 1\n  =>: clamp(claw 0 1)\n";
    let src = vec![("main.ys".to_string(), main.to_string())];
    let r = request(&json!({"op": "def-of", "name": "claw", "file": "main.ys", "line": 4}), &src, PRE).unwrap();
    assert_eq!((r["kind"].as_str(), r["line"].as_u64(), r["col"].as_u64()), (Some("local"), Some(3), Some(3)));
    let r = request(&json!({"op": "def-of", "name": "clamp"}), &src, PRE).unwrap();
    assert_eq!((r["file"].as_str(), r["line"].as_u64()), (Some(PRELUDE_FILE), Some(2)));
    assert_eq!(r["sig"], "clamp(x lo hi)");
    assert_eq!(r["doc"], "Keep x between lo and hi.");
    assert_eq!(request(&json!({"op": "def-of", "name": "nothing"}), &src, PRE).unwrap_err(), CodeError::NoDefinition("nothing".into()));
}

#[test]
fn load_order_puts_files_by_name_then_main() {
    let ps: Vec<String> = ["src/20-b.ys", "plugins/p/10-a.ys", "main.ys", "src/10-a.ys", "src/notes.txt", "plugins/hex/05-hex.ys"].iter().map(|s| s.to_string()).collect();
    assert_eq!(load_order(&ps), ["plugins/hex/05-hex.ys", "src/10-a.ys", "plugins/p/10-a.ys", "src/20-b.ys", "main.ys"]);
    let order = ["p".to_string(), "hex".to_string()];
    assert_eq!(load_order_in(&ps, Some(&order)), ["plugins/p/10-a.ys", "plugins/hex/05-hex.ys", "src/10-a.ys", "src/20-b.ys", "main.ys"]);
}

/// A name defined twice resolves to the file that loads last (it
/// replaces the other at run time), and the earlier one is flagged.
#[test]
fn a_later_file_wins_a_duplicate() {
    let src: Vec<(String, String)> = [("src/10-a.ys", "!ys-0
defn f(x): x
"), ("main.ys", "!ys-0
defn f(x y): x
defn init(env): f(1 2)
")]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    let sources = load_order(&src.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>())
        .into_iter()
        .map(|p| src.iter().find(|(q, _)| *q == p).unwrap().clone())
        .collect::<Vec<_>>();
    let r = request(&json!({"op": "def-of", "name": "f"}), &sources, PRE).unwrap();
    assert_eq!(r["file"], "main.ys");
    let ps = request(&json!({"op": "lint"}), &sources, PRE).unwrap();
    let k = kinds(ps["problems"].as_array().unwrap());
    assert_eq!(k.len(), 2, "{k:?}");
    assert!(k.iter().all(|x| x.0 == "duplicate"), "{k:?}");
    // Reported on both files: the loser names the winner, the winner the loser.
    let on = |f: &str| ps["problems"].as_array().unwrap().iter().find(|p| p["file"] == f).map(|p| p["msg"].as_str().unwrap().to_string());
    assert!(on("src/10-a.ys").unwrap().contains("main.ys"), "{k:?}");
    assert!(on("main.ys").unwrap().contains("src/10-a.ys"), "{k:?}");
    let only = request(&json!({"op": "lint", "only": ["main.ys"]}), &sources, PRE).unwrap();
    assert_eq!(only["problems"].as_array().unwrap().len(), 1);
    assert_eq!(unchecked_files(&json!({"files": {"main.ys": "", "machine/src/bot.ys": "", "src/a.ys": ""}})), vec!["machine/src/bot.ys"]);
}
