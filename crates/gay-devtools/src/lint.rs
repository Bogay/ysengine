//! `gay lint <game-dir>...`: check games' YS without running them and
//! exit non-zero on a problem, for CI and scripts. The checks are the
//! editor's Code tool's and `gay lsp`'s (crates/gay-ys-host/src/code.rs),
//! plus the `layout` ones (trailing whitespace, line ends, the final newline,
//! and with `--max-line` long lines). Each rule's level comes from the
//! game's `lint.yaml` and `-D`/`-W`/`-A` (crates/gay-ys-host/src/rules.rs).

use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::path::PathBuf;
use gay_ys_host::rules;

const USAGE: &str = "usage: gay lint <game-dir|script.ys>... [-D|-W|-A RULE-OR-GROUP]... [--max-line N] [--no-layout] [--strict] [--json] [--fix]
       gay lint --rules | --explain RULE
  Check each game's main.ys, src/*.ys and plugins/<name>/*.ys without running them,
  with the rule levels in the game's lint.yaml.
  Prints one line per problem (dir/file:line:col: severity rule: message).
  -D NAME        make a rule or a group an error (-W a warning, -A off), over lint.yaml
  --max-line N   also flag lines longer than N characters
  --no-layout    only the code checks, not the layout ones
  --strict       warnings fail too
  --fix          rewrite what the style and complexity rules can fix (only where the
                 file compiles to the same code), then report what is left
  --json         one JSON object per game ({dir, problems}) instead
  --rules        list the rules and groups with their default levels
  --explain RULE what a rule checks and why
  Exits 1 when an error is found (any problem with --strict), else 0.";

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let (mut max_line, mut layout, mut strict, mut as_json, mut fix) = (None, true, false, false, false);
    let mut overrides = serde_json::Map::new();
    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            "--max-line" => {
                let n = args.next().and_then(|n| n.parse::<u64>().ok()).filter(|&n| n > 0);
                let Some(n) = n else { bail!("--max-line needs a number above 0\n{USAGE}") };
                max_line = Some(n);
            }
            "-D" | "--deny" | "-W" | "--warn" | "-A" | "--allow" => {
                let Some(name) = args.next() else { bail!("{a} needs a rule or group\n{USAGE}") };
                if rules::rule(&name).is_none() && rules::group(&name).is_none() && !name.contains('/') {
                    bail!("{a}: no rule or group is called {name} (gay lint --rules lists them)");
                }
                let level = match a.as_str() {
                    "-D" | "--deny" => "error",
                    "-W" | "--warn" => "warning",
                    _ => "off",
                };
                overrides.insert(name, json!(level));
            }
            "--rules" => {
                print!("{}", list_rules());
                return Ok(());
            }
            "--explain" => {
                let Some(id) = args.next() else { bail!("--explain needs a rule\n{USAGE}") };
                print!("{}", explain(&id)?);
                return Ok(());
            }
            "--no-layout" => layout = false,
            "--strict" => strict = true,
            "--json" => as_json = true,
            "--fix" => fix = true,
            s if s.starts_with('-') => bail!("unknown option {s}\n{USAGE}"),
            _ => dirs.push(PathBuf::from(a)),
        }
    }
    if dirs.is_empty() {
        bail!("lint needs a game folder\n{USAGE}");
    }
    let (mut errors, mut warnings) = (0, 0);
    for dir in &dirs {
        if fix {
            let n = fix_game(dir, layout, max_line, &overrides)?;
            if n > 0 {
                eprintln!("{}: fixed {n} problem{}", dir.display(), if n == 1 { "" } else { "s" });
            }
        }
        let problems = check(dir, layout, max_line, &overrides)?;
        for p in &problems {
            if p["severity"] == "error" {
                errors += 1;
            } else {
                warnings += 1;
            }
        }
        if as_json {
            println!("{}", json!({"dir": dir.display().to_string(), "problems": problems}));
        } else {
            for p in &problems {
                println!("{}", line(root_of(dir), p));
            }
        }
    }
    if !as_json {
        let s = |n: usize| if n == 1 { "" } else { "s" };
        eprintln!("{errors} error{}, {warnings} warning{}", s(errors), s(warnings));
    }
    if errors > 0 || (strict && warnings > 0) {
        std::process::exit(1);
    }
    Ok(())
}

/// The problems in the game in dir.
fn check(dir: &std::path::Path, layout: bool, max_line: Option<u64>, overrides: &serde_json::Map<String, Value>) -> Result<Vec<Value>> {
    // A script (`gay script FILE`): the file, against the server
    // prelude and the script prelude (gay-server-core code.rs).
    if dir.is_file() {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let text = std::fs::read_to_string(dir)?;
        let mut req = json!({"fs": "code", "op": "lint", "only": [name], "layout": layout});
        if let Some(n) = max_line {
            req["max-line"] = json!(n);
        }
        if !overrides.is_empty() {
            req["overrides"] = Value::Object(overrides.clone());
        }
        let req = gay_core::files::with_lint_config(&req, root_of(dir));
        let files = crate::script::required(&dir.to_string_lossy(), &text).map_err(anyhow::Error::msg)?;
        let a = gay_core::ysc_backend::on_big_stack(|| gay_server_core::code::script_answer(&req, &name, Some(&text), &files)).map_err(anyhow::Error::msg)?;
        return Ok(a["problems"].as_array().cloned().unwrap_or_default());
    }
    // A gay-server app (app.yaml here) is checked as `gay-server lint` does:
    // its program, against the server prelude (crates/gay-core/src/files.rs `code`).
    let only = match crate::editor_fs::server_app(dir) {
        Some(app) if dir.join(&app.main).is_file() => vec![app.main],
        Some(app) => bail!("{}: no {} here, the program app.yaml names", dir.display(), app.main),
        None if dir.join("main.ys").is_file() => gay_core::files::code_paths(dir),
        None => bail!("{}: no main.ys here, so it is not a game folder (or a script file)", dir.display()),
    };
    let mut req = json!({"fs": "code", "op": "lint", "only": only, "layout": layout});
    if let Some(n) = max_line {
        req["max-line"] = json!(n);
    }
    if !overrides.is_empty() {
        req["overrides"] = Value::Object(overrides.clone());
    }
    let a = gay_core::files::code_answer(dir, &req, Some(&crate::editor_fs::EDITOR)).map_err(anyhow::Error::msg)?;
    Ok(a["problems"].as_array().cloned().unwrap_or_default())
}

/// The folder a lint argument's files are named from: the argument, or the
/// folder a script file is in.
fn root_of(p: &std::path::Path) -> &std::path::Path {
    if p.is_file() { p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new(".")) } else { p }
}

/// `--fix`: make the fixes the lint offers, file by file, until none are
/// left (each round can uncover another, `vec(map(...))` in a `do`). A file
/// is written only when it still means the same (style.rs `same_meaning`).
fn fix_game(dir: &std::path::Path, layout: bool, max_line: Option<u64>, overrides: &serde_json::Map<String, Value>) -> Result<usize> {
    let mut done = 0;
    for _ in 0..5 {
        let problems = check(dir, layout, max_line, overrides)?;
        let mut by_file: std::collections::BTreeMap<String, Vec<gay_ys_host::style::Fix>> = Default::default();
        for p in &problems {
            let f = &p["fix"];
            // Only fixes that keep the meaning (a custom rule's may not).
            if f["safe"] != true {
                continue;
            }
            if let (Some(file), Some(line), Some(col), Some(end), Some(text)) = (p["file"].as_str(), f["line"].as_u64(), f["col"].as_u64(), f["end"].as_u64(), f["text"].as_str()) {
                by_file.entry(file.to_string()).or_default().push(gay_ys_host::style::Fix { line: line as u32, col: col as u32, end: end as u32, text: text.to_string() });
            }
        }
        let mut round = 0;
        for (file, fixes) in by_file {
            let path = root_of(dir).join(&file);
            let old = std::fs::read_to_string(&path)?;
            let new = gay_ys_host::style::apply(&old, &fixes);
            if new != old && gay_ys_host::style::same_meaning(&old, &new) {
                let tmp = path.with_extension("ys.fix-tmp");
                std::fs::write(&tmp, &new)?;
                std::fs::rename(&tmp, &path)?;
                round += fixes.len();
            }
        }
        if round == 0 {
            break;
        }
        done += round;
    }
    Ok(done)
}

/// `--rules`: the groups, then each rule with its group and default level.
fn list_rules() -> String {
    let mut out = String::from("Groups (default level):\n");
    for g in rules::GROUPS {
        out.push_str(&format!("  {:<12} {:<8} {}\n", g.id, g.level.name(), g.what));
    }
    out.push_str("\nRules (group, default level):\n");
    for r in rules::RULES {
        out.push_str(&format!("  {:<22} {:<12} {:<8} {}\n", r.id, r.group, rules::default_level(r).name(), r.summary));
    }
    let plugin = gay_ys_host::plugins::rules();
    if !plugin.is_empty() {
        out.push_str("\nNative plugins' rules (group, default level):\n");
        for (id, r) in plugin {
            let level = rules::group(r.group).map_or(rules::Level::Warning, |g| g.level);
            out.push_str(&format!("  {:<22} {:<12} {:<8} {}\n", id, r.group, level.name(), r.summary));
        }
    }
    out.push_str("\nSet levels in the game's lint.yaml, or with -D/-W/-A; gay lint --explain RULE says more.\n");
    out
}

/// `--explain id`.
fn explain(id: &str) -> Result<String> {
    let (group, level, summary, more) = match (rules::rule(id), gay_ys_host::plugins::rule(id)) {
        (Some(r), _) => (r.group, rules::default_level(r), r.summary, r.explain),
        (None, Some(r)) => (r.group, rules::group(r.group).map_or(rules::Level::Warning, |g| g.level), r.summary, r.explain),
        _ => bail!("no rule is called {id} (gay lint --rules lists them)"),
    };
    Ok(format!(
        "{id} ({group} group, {} by default): {summary}\n\n{more}\n\nSilence it on a line with `# lint: allow({id})`, or set its level in lint.yaml:\n  rules: {{{id}: off}}\n",
        level.name()
    ))
}

/// `dir/main.ys:12:5: error unknown-name: unknown name foo`
fn line(dir: &std::path::Path, p: &Value) -> String {
    let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
    format!("{}:{}:{}: {} {}: {}", dir.join(s("file")).display(), p["line"], p["col"], s("severity"), s("rule"), s("msg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_problems_in_a_game_folder() {
        let dir = gay_test_tmp::dir().join(format!("gay-lint-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("main.ys"), "defn init(env): helper(1)  \n").unwrap();
        std::fs::write(dir.join("src/util.ys"), "defn helper(x): nosuch(x)\n").unwrap();
        let none = serde_json::Map::new();
        let ps = check(&dir, true, None, &none).unwrap();
        let got: Vec<String> = ps.iter().map(|p| line(std::path::Path::new("g"), p)).collect();
        assert!(got.iter().any(|l| l.starts_with("g/src/util.ys:1:") && l.contains("error unknown-name: unknown name nosuch")), "{got:?}");
        assert!(got.iter().any(|l| l.starts_with("g/main.ys:1:") && l.contains("warning trailing-whitespace: trailing whitespace")), "{got:?}");
        let plain = check(&dir, false, None, &none).unwrap();
        assert!(plain.iter().all(|p| p["kind"] != "layout"), "{plain:?}");
        assert!(check(&dir.join("src"), true, None, &none).is_err());
        // lint.yaml and the command line set the levels.
        std::fs::write(dir.join("lint.yaml"), "groups: {layout: off}\nrules: {unknown-name: warning}\n").unwrap();
        let ps = check(&dir, true, None, &none).unwrap();
        assert!(ps.iter().all(|p| p["group"] != "layout" && p["severity"] != "error"), "{ps:?}");
        let d: serde_json::Map<String, Value> = [("unknown-name".to_string(), json!("error"))].into_iter().collect();
        let ps = check(&dir, true, None, &d).unwrap();
        assert!(ps.iter().any(|p| p["rule"] == "unknown-name" && p["severity"] == "error"), "{ps:?}");
        assert!(list_rules().contains("unknown-name           correctness  error"));
        assert!(explain("unused-local").unwrap().contains("# lint: allow(unused-local)"));
        assert!(explain("yarn/bad-script").unwrap().starts_with("yarn/bad-script (correctness group, error by default)"));
        assert!(list_rules().contains("tui/duplicate-id"));
        assert!(explain("nope").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `kind: wasm` plugin's functions are known names, with their
    /// arity; their stand-in file reports nothing itself.
    #[test]
    fn wasm_plugin_functions_are_known() {
        let dir = gay_test_tmp::dir().join(format!("gay-lint-wasm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plugins/fuzz")).unwrap();
        std::fs::write(dir.join("plugins/fuzz/plugin.yaml"), "kind: wasm\nfunctions:\n  fbm: {args: x y octaves, doc: Noise}\n  hull: {}\n").unwrap();
        std::fs::write(dir.join("main.ys"), "!ys-0\ndefn config():: {requires: [fuzz]}\ndefn init(env): fuzz/fbm(1 2 3)\ndefn view(s): fuzz/hull(s s s s)\ndefn update(s i): fuzz/fbm(1 2)\n").unwrap();
        let none = serde_json::Map::new();
        let ps = check(&dir, false, None, &none).unwrap();
        let got: Vec<String> = ps.iter().map(|p| line(std::path::Path::new("g"), p)).collect();
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].starts_with("g/main.ys:5:") && got[0].contains("wrong-arity"), "{got:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A plugin folder config requires: doesn't name is unused-plugin.
    #[test]
    fn unused_plugin_folders_are_found() {
        let dir = gay_test_tmp::dir().join(format!("gay-lint-unused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plugins/used")).unwrap();
        std::fs::create_dir_all(dir.join("plugins/idle")).unwrap();
        std::fs::write(dir.join("plugins/used/05-used.ys"), "!ys-0\ndefn used-a(): 1\n").unwrap();
        std::fs::write(dir.join("plugins/idle/05-idle.ys"), "!ys-0\ndefn idle-a(): 1\n").unwrap();
        std::fs::write(dir.join("main.ys"), "!ys-0\ndefn config():: {requires: [used]}\ndefn init(env): used-a()\ndefn update(s i): s\ndefn view(s): vector()\n").unwrap();
        let ps = check(&dir, false, None, &serde_json::Map::new()).unwrap();
        let got: Vec<String> = ps.iter().map(|p| format!("{}:{}:{}", p["file"].as_str().unwrap(), p["line"], p["rule"].as_str().unwrap())).collect();
        assert_eq!(got, ["main.ys:2:unused-plugin"], "{ps:?}");
        assert!(ps[0]["msg"].as_str().unwrap().contains("plugins/idle/"), "{ps:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plugin_public_names_take_its_prefix() {
        let dir = gay_test_tmp::dir().join(format!("gay-lint-prefix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plugins/trail")).unwrap();
        std::fs::create_dir_all(dir.join("plugins/ase-tool")).unwrap();
        let trail = "!ys-0\ndefn trail/push(t p): conj(t p)\ndefn trail-len(t): count(t)\ndefn- helper(t): t\ntrail/max =: 8\nlimit =: 9\ndefn push(t): t\n";
        std::fs::write(dir.join("plugins/trail/05-trail.ys"), trail).unwrap();
        std::fs::write(dir.join("plugins/ase-tool/plugin.yaml"), "prefix: [ase, ed-ase]\n").unwrap();
        std::fs::write(dir.join("plugins/ase-tool/60-ase.ys"), "!ys-0\ndefn ase-a(): 1\ndefn ed-ase-view(s): s\ndefn tool-b(): 2\n").unwrap();
        let main = "!ys-0\ndefn config():: {requires: [trail, ase-tool]}\ndefn init(env): vector(trail/push([] 1) trail-len([]) trail/max limit push(1) ase-a() ed-ase-view(1) tool-b())\ndefn update(s i): s\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), main).unwrap();
        let ps = check(&dir, false, None, &serde_json::Map::new()).unwrap();
        let got: Vec<String> =
            ps.iter().filter(|p| p["rule"] == "plugin-prefix").map(|p| format!("{}:{}:{}", p["file"].as_str().unwrap(), p["line"], p["col"])).collect();
        assert_eq!(got, ["plugins/ase-tool/60-ase.ys:4:6", "plugins/trail/05-trail.ys:6:1", "plugins/trail/05-trail.ys:7:6"], "{ps:?}");
        assert!(ps.iter().any(|p| p["rule"] == "plugin-prefix" && p["msg"].as_str().unwrap().contains("trail/limit")), "{ps:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// plugin-seed is about a plugin's code: the game rolls on its own seed.
    #[test]
    fn plugins_that_roll_on_the_games_seed_are_found() {
        let dir = gay_test_tmp::dir().join(format!("gay-lint-seed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plugins/trail")).unwrap();
        let trail = "!ys-0\ndefn trail/add(s): first(roll-int(s 1 6))\ndefn trail/own(s): first(roll-on(s \"trail\" roll-int 1 6))\n# lint: allow(plugin-seed)\ndefn trail/level(s):\n  first: roll(s)\n";
        std::fs::write(dir.join("plugins/trail/05-trail.ys"), trail).unwrap();
        let main = "!ys-0\ndefn config():: {requires: [trail]}\ndefn init(env): hash-map(\"seed\" env.seed)\ndefn update(s i):\n  n s =: roll-int(s 1 6)\n  =>: assoc(s \"n\" vector(n trail/add(s) trail/own(s) trail/level(s)))\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), main).unwrap();
        let ps = check(&dir, false, None, &serde_json::Map::new()).unwrap();
        let got: Vec<String> = ps.iter().map(|p| format!("{}:{}:{}:{}", p["file"].as_str().unwrap(), p["line"], p["rule"].as_str().unwrap(), p["severity"].as_str().unwrap())).collect();
        assert_eq!(got, ["plugins/trail/05-trail.ys:2:plugin-seed:warning"], "{ps:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fix_rewrites_and_keeps_the_meaning() {
        let dir = gay_test_tmp::dir().join(format!("gay-lint-fix-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let main = "defn init(env): 0\ndefn view(s):\n  xs =: vec(map(inc s))\n  =>: vector(first(xs) str(\"a\") if(s true false))\n";
        std::fs::write(dir.join("main.ys"), main).unwrap();
        let none = serde_json::Map::new();
        let n = fix_game(&dir, true, None, &none).unwrap();
        let got = std::fs::read_to_string(dir.join("main.ys")).unwrap();
        assert_eq!(got, "defn init(env): 0\ndefn view(s):\n  xs =: mapv(inc s)\n  =>: vector(first(xs) \"a\" boolean(s))\n");
        assert_eq!(n, 3);
        assert!(check(&dir, true, None, &none).unwrap().iter().all(|p| p["group"] != "style" && p["group"] != "complexity"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_rules_from_lint_yaml() {
        let dir = gay_test_tmp::dir().join(format!("gay-lint-custom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ys"), "defn init(env): 0\ndefn view(s):\n  =>: draw-image(\"hero\" 1 2)\ndefn sprite-at(i x y): draw-image(i x y)\ndefn draw-image(i x y): vector(i x y)\n").unwrap();
        let yaml = "custom:\n  - id: my-game/no-raw-draw\n    group: engine\n    message: draw sprites with sprite-at\n    pattern: draw-image($IMG $$$)\n    not-inside: defn sprite-at\n    fix: sprite-at($IMG $$$)\n";
        std::fs::write(dir.join("lint.yaml"), yaml).unwrap();
        let none = serde_json::Map::new();
        let ps = check(&dir, false, None, &none).unwrap();
        let got: Vec<String> = ps.iter().map(|p| line(std::path::Path::new("g"), p)).collect();
        assert_eq!(got, ["g/main.ys:3:7: warning my-game/no-raw-draw: draw sprites with sprite-at"], "{ps:?}");
        assert_eq!(ps[0]["group"], "engine");
        assert_eq!(ps[0]["fix"]["text"], "sprite-at(\"hero\" 1 2)");
        // --fix leaves a custom fix to the author; -D makes it an error.
        assert_eq!(fix_game(&dir, false, None, &none).unwrap(), 0);
        let d: serde_json::Map<String, Value> = [("my-game/no-raw-draw".to_string(), json!("error"))].into_iter().collect();
        assert_eq!(check(&dir, false, None, &d).unwrap()[0]["severity"], "error");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rule_functions_lint_as_and_a_plugin_s_rules() {
        let dir = gay_test_tmp::dir().join(format!("gay-lint-fns-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("lint")).unwrap();
        std::fs::create_dir_all(dir.join("plugins/fx")).unwrap();
        std::fs::write(dir.join("main.ys"), "defmacro defsys [sig & body]: nil\ndefsys tick(s):\n  nosuch(s)\ndefn init(env): vector(1 2 3 4 5 6)\ndefn update(s in): fx-burst(s)\ndefn config():: {requires: [fx]}\n").unwrap();
        std::fs::write(dir.join("plugins/fx/05-fx.ys"), "defn fx-burst(s): s\n").unwrap();
        std::fs::write(dir.join("plugins/fx/lint.yaml"), "custom:\n  - id: no-burst-in-update\n    pattern: fx-burst($$$)\n    inside: defn update\n    message: burst from draw\n").unwrap();
        std::fs::write(dir.join("lint/rules.ys"), "defn lint-long(form ctx): count(form) > 5\n").unwrap();
        let yaml = "lint-as: {defsys: defn}\ncustom:\n  - id: g/long\n    pattern: vector($$$)\n    function: lint-long\n    message: a long vector\n";
        std::fs::write(dir.join("lint.yaml"), yaml).unwrap();
        let ps = check(&dir, false, None, &serde_json::Map::new()).unwrap();
        let got: Vec<String> = ps.iter().map(|p| format!("{}:{}", p["line"], p["rule"].as_str().unwrap())).collect();
        assert_eq!(got, ["3:unknown-name", "4:g/long", "5:fx/no-burst-in-update"], "{ps:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn docs_list_every_rule_and_group() {
        let doc = include_str!("../../../docs/lint.md");
        for id in rules::RULES.iter().map(|r| r.id).chain(rules::GROUPS.iter().map(|g| g.id)) {
            assert!(doc.contains(&format!("| `{id}` |")), "docs/lint.md lacks {id}");
        }
    }

    #[test]
    fn effect_keys_match_the_docs() {
        // docs/game-api.md's table under `update`: each row's first key names an effect.
        let readme = include_str!("../../../docs/game-api.md");
        let table = readme.split("| Effect | Meaning |").nth(1).expect("the effects table");
        let mut listed: Vec<&str> = table
            .lines()
            .skip(2)
            .take_while(|l| l.starts_with('|'))
            .filter_map(|l| l.strip_prefix("| `{\"")?.split('"').next())
            .collect();
        listed.sort();
        listed.dedup();
        let known = gay_ys_host::effects::EFFECTS;
        for k in &listed {
            assert!(known.contains(k), "docs/game-api.md lists the {k} effect, which crates/gay-ys-host/src/effects.rs doesn't know");
        }
        // Documented elsewhere: mesh-free beside mesh-make, locale in docs/prelude/lang.md.
        for k in known {
            assert!(listed.contains(k) || ["mesh-free", "locale"].contains(k), "effects.rs knows {k}, which docs/game-api.md's table doesn't list");
        }
    }

    #[test]
    fn the_example_games_have_no_errors() {
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        for g in ["pong", "delve"] {
            let ps = check(&root.join("examples/games").join(g), true, None, &serde_json::Map::new()).unwrap();
            let errs: Vec<&Value> = ps.iter().filter(|p| p["severity"] == "error").collect();
            assert!(errs.is_empty(), "{g}: {errs:?}");
        }
    }
}
