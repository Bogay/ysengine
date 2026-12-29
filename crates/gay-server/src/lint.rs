//! `gay-server lint <app>...`: the engine's lint (crates/gay-ys-host/src/code.rs,
//! the same rules and lint.yaml as `gay lint`) for a server app. It
//! knows what an isolate loads before the app (gay-server-core code.rs):
//! the server prelude, and the built-in plugins app.yaml `requires:`, in
//! place of the game prelude, so `html`, `redirect` or `content-file` are
//! not "unknown". Only the app's own program is reported on.

use serde_json::{Value, json};
use std::path::Path;
use gay_server_core::{code, config::AppConfig, isolate};
use gay_ys_host::rules;

pub const USAGE: &str = "usage: gay-server lint <app>... [-D|-W|-A RULE-OR-GROUP]... [--max-line N] [--no-layout] [--strict] [--json]
  Check each app's main program (app.yaml `main`, main.ys by default) without running it,
  against the server prelude and the packages app.yaml requires, with the rule levels in
  the app's lint.yaml. The rules are gay lint's: gay lint --rules lists them.
  Prints one line per problem (app/file:line:col: severity rule: message).
  -D NAME        make a rule or a group an error (-W a warning, -A off), over lint.yaml
  --max-line N   also flag lines longer than N characters
  --no-layout    only the code checks, not the layout ones
  --strict       warnings fail too
  --json         one JSON object per app ({dir, problems}) instead
  Exits 1 when an error is found (any problem with --strict), else 0.";

/// The options after `lint`.
#[derive(Default)]
pub struct Options {
    pub max_line: Option<u64>,
    pub no_layout: bool,
    pub strict: bool,
    pub json: bool,
    pub overrides: serde_json::Map<String, Value>,
}

/// Parse `lint`'s arguments: the app folders and the options.
pub fn parse(args: &[String]) -> Result<(Vec<std::path::PathBuf>, Options), String> {
    let mut o = Options::default();
    let mut dirs = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--max-line" => {
                let n = it.next().and_then(|n| n.parse::<u64>().ok()).filter(|&n| n > 0);
                o.max_line = Some(n.ok_or(format!("--max-line needs a number above 0\n{USAGE}"))?);
            }
            "-D" | "--deny" | "-W" | "--warn" | "-A" | "--allow" => {
                let name = it.next().ok_or(format!("{a} needs a rule or group\n{USAGE}"))?;
                if rules::rule(name).is_none() && rules::group(name).is_none() && !name.contains('/') {
                    return Err(format!("{a}: no rule or group is called {name} (gay lint --rules lists them)"));
                }
                let level = match a.as_str() {
                    "-D" | "--deny" => "error",
                    "-W" | "--warn" => "warning",
                    _ => "off",
                };
                o.overrides.insert(name.clone(), json!(level));
            }
            "--no-layout" => o.no_layout = true,
            "--strict" => o.strict = true,
            "--json" => o.json = true,
            "-h" | "--help" => return Err(USAGE.to_string()),
            s if s.starts_with('-') => return Err(format!("unknown option {s}\n{USAGE}")),
            _ => dirs.push(a.into()),
        }
    }
    if dirs.is_empty() {
        return Err(format!("lint needs an app folder\n{USAGE}"));
    }
    Ok((dirs, o))
}

/// The problems in the app in dir, each with `file` named as in the app
/// folder.
pub fn check(dir: &Path, o: &Options) -> Result<Vec<Value>, String> {
    let config: AppConfig = match std::fs::read_to_string(dir.join("app.yaml")) {
        Ok(text) => isolate::config_from_text(&text)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => AppConfig::default(),
        Err(e) => return Err(format!("{}: {e}", dir.join("app.yaml").display())),
    };
    let main = dir.join(&config.main);
    let src = std::fs::read_to_string(&main).map_err(|e| format!("{}: {e}", main.display()))?;
    let mut req = json!({"op": "lint", "only": [config.main], "layout": !o.no_layout});
    if let Some(n) = o.max_line {
        req["max-line"] = json!(n);
    }
    if !o.overrides.is_empty() {
        req["overrides"] = Value::Object(o.overrides.clone());
    }
    if let Ok(text) = std::fs::read_to_string(dir.join(gay_ys_host::code::LINT_FILE)) {
        req["config"] = gay_server_core::load::lint_config(&text);
    }
    let a = code::answer(&req, &config, Some(&src), &gay_server_core::plugins::manifests(dir, &config.requires))?;
    let mut problems = a["problems"].as_array().cloned().unwrap_or_default();
    // app.yaml's own rule: a secret among the settings.
    let levels = gay_ys_host::rules::Config::from_json(req.get("config"), req.get("overrides"));
    let level = levels.level("app.yaml", "secret-in-env");
    if level != gay_ys_host::rules::Level::Off {
        let text = std::fs::read_to_string(dir.join("app.yaml")).unwrap_or_default();
        for name in config.env.iter().filter(|n| reads_like_a_secret(n)) {
            // Where app.yaml first writes the name, for an editor to jump to.
            let at = text.lines().position(|l| l.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|w| w == name));
            problems.push(json!({
                "file": "app.yaml", "line": at.map_or(1, |i| i + 1), "col": 1, "rule": "secret-in-env", "kind": "engine", "severity": level.name(),
                "msg": format!("{name} is under env:, so its value is in req.env for the app to show; a key, token or password goes under secrets:"),
            }));
        }
    }
    Ok(problems)
}

/// Does an `env:` name read like a key, a token or a password? By its
/// words: SECRET, TOKEN, PASSWORD or PASSWD anywhere, or KEY last
/// (`R2_KEY_ID` is an id).
fn reads_like_a_secret(name: &str) -> bool {
    let words: Vec<String> = name.split('_').map(str::to_ascii_uppercase).collect();
    words.iter().any(|w| matches!(w.as_str(), "SECRET" | "TOKEN" | "PASSWORD" | "PASSWD")) || words.last().is_some_and(|w| w == "KEY")
}

/// `app/main.ys:12:5: error unknown-name: unknown name foo`
pub fn line(dir: &Path, p: &Value) -> String {
    let s = |k: &str| p[k].as_str().unwrap_or("");
    format!("{}:{}:{}: {} {}: {}", dir.join(s("file")).display(), p["line"], p["col"], s("severity"), s("rule"), s("msg"))
}

/// `gay-server lint`: print the problems; the exit code.
pub fn run(args: &[String]) -> i32 {
    let (dirs, o) = match parse(args) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let (mut errors, mut warnings) = (0, 0);
    for dir in &dirs {
        let problems = match check(dir, &o) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{}: {e}", dir.display());
                return 2;
            }
        };
        for p in &problems {
            if p["severity"] == "error" {
                errors += 1;
            } else {
                warnings += 1;
            }
        }
        if o.json {
            println!("{}", json!({"dir": dir.display().to_string(), "problems": problems}));
        } else {
            for p in &problems {
                println!("{}", line(dir, p));
            }
        }
    }
    if !o.json {
        let s = |n: usize| if n == 1 { "" } else { "s" };
        eprintln!("{errors} error{}, {warnings} warning{}", s(errors), s(warnings));
    }
    i32::from(errors > 0 || (o.strict && warnings > 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(files: &[(&str, &str)]) -> tempdir::Dir {
        let d = tempdir::Dir::new();
        for (name, text) in files {
            std::fs::write(d.0.join(name), text).unwrap();
        }
        d
    }

    mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new() -> Dir {
                static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let p = gay_test_tmp::dir().join(format!("gay-server-lint-{}-{n}", std::process::id()));
                let _ = std::fs::remove_dir_all(&p);
                std::fs::create_dir_all(&p).unwrap();
                Dir(p)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    fn found(d: &tempdir::Dir) -> Vec<(String, String, u64)> {
        let o = Options { no_layout: true, ..Default::default() };
        check(&d.0, &o).unwrap().iter().map(|p| (p["file"].as_str().unwrap().to_string(), p["rule"].as_str().unwrap().to_string(), p["line"].as_u64().unwrap())).collect()
    }

    /// Server prelude names, the game prelude's batteries, required
    /// packages and content-file are known; a real typo is still found,
    /// and so is a game-only name.
    #[test]
    fn knows_the_server_prelude_and_required_packages() {
        let main = "!ys-0\n\
defn home(req): html(html/string([\"p\" \"hi\"]))\n\
defn go(req): redirect(\"/\")\n\
defn page(req): text(content-file(\"a.md\") clamp(1 0 2))\n\
defn bad(req): jsn(1)\n\
defn game(req): draw-rect(0 0 1 1)\n\
defn not-found(req): text(404 \"none\")\n\
routes =:: [[GET, /, home]]\n";
        let d = app(&[("main.ys", main), ("app.yaml", "requires: [html]\n")]);
        assert_eq!(found(&d), vec![("main.ys".into(), "unknown-name".into(), 5), ("main.ys".into(), "unknown-name".into(), 6)]);
        // Without requires, html/string is unknown.
        let d = app(&[("main.ys", main)]);
        assert_eq!(found(&d).len(), 3);
    }

    /// A secret compared or read as text is an error; one kept in a name
    /// first, or handed to an ask, is not. A name in env: that reads like
    /// a secret is a warning lint.yaml can turn off.
    #[test]
    fn knows_a_secret_used_the_wrong_way() {
        let main = "!ys-0\n\
defn a(req): if((bearer(req) == req.secrets.KEY) text(\"in\") text(401 \"no\"))\n\
defn b(req): text(str(get(req.secrets \"KEY\") != \"x\"))\n\
defn c(req): text(str(clojure::string/includes?(req.secrets.HOOK \"?\")))\n\
defn d(req): ask(same-secret(req.secrets.KEY str(bearer(req))) \\(json(_)))\n\
defn e(req): if(req.secrets.KEY text(\"set\") text(\"not set\"))\n\
defn f(req): text(str(req.env.MODE == \"demo\"))\n\
routes =:: [[GET, /, a]]\n";
        let yaml = "secrets: [KEY, HOOK]\nenv:\n- MODE\n- R2_KEY_ID\n- API_TOKEN\n- ADMIN_KEY\n";
        let d = app(&[("main.ys", main), ("app.yaml", yaml)]);
        let all = check(&d.0, &Options { no_layout: true, ..Default::default() }).unwrap();
        let got: Vec<(&str, &str, u64, &str)> = all.iter().map(|p| (p["file"].as_str().unwrap(), p["rule"].as_str().unwrap(), p["line"].as_u64().unwrap(), p["severity"].as_str().unwrap())).collect();
        assert_eq!(got, vec![
            ("main.ys", "secret-compare", 2, "error"), ("main.ys", "secret-compare", 3, "error"), ("main.ys", "secret-compare", 4, "error"),
            ("app.yaml", "secret-in-env", 5, "warning"), ("app.yaml", "secret-in-env", 6, "warning"),
        ]);
        std::fs::write(d.0.join("lint.yaml"), "rules:\n  secret-in-env: off\n").unwrap();
        assert_eq!(found(&d).iter().filter(|p| p.0 == "app.yaml").count(), 0);
    }

    /// app.yaml `main` names the program, and problems name that file.
    #[test]
    fn reads_the_main_app_yaml_names() {
        let d = app(&[("app.ys", "!ys-0\ndefn home(req): nosuch(req)\nroutes =:: [[GET, /, home]]\n"), ("app.yaml", "main: app.ys\n")]);
        assert_eq!(found(&d), vec![("app.ys".into(), "unknown-name".into(), 2)]);
    }

    /// Every app in examples/server/ and apps/, and the website, lints without errors.
    #[test]
    fn the_example_apps_and_website_have_no_errors() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let folders = |dir: &str| std::fs::read_dir(repo.join(dir)).unwrap().flatten().map(|e| e.path()).collect::<Vec<_>>();
        let examples = folders("examples/server").into_iter();
        // apps/sketch is a game.
        let apps = folders("apps").into_iter().filter(|d| d.join("app.yaml").is_file());
        let mut seen = 0;
        for dir in examples.chain(apps).chain([repo.join("website")]) {
            let cfg = std::fs::read_to_string(dir.join("app.yaml")).ok();
            let main = cfg.as_deref().map_or(Ok(AppConfig::default()), isolate::config_from_text).unwrap().main;
            if !dir.join(main).is_file() {
                continue;
            }
            seen += 1;
            let errors: Vec<String> = check(&dir, &Options::default()).unwrap().iter().filter(|p| p["severity"] == "error").map(|p| line(&dir, p)).collect();
            assert!(errors.is_empty(), "{errors:#?}");
        }
        assert!(seen >= 5, "only {seen} apps");
    }
}
