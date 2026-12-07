//! `gay-server lint <app>...`: the engine's lint (crates/ysc-host/src/code.rs,
//! the same rules and lint.yaml as `gay-engine lint`) for a server app. It
//! knows what an isolate loads before the app (ys-server-core isolate.rs):
//! the server prelude, and the built-in packages app.yaml `requires:`, in
//! place of the game prelude, so `html`, `redirect` or `content-file` are
//! not "unknown". Only the app's own program is reported on.

use serde_json::{Value, json};
use std::path::Path;
use ys_server_core::{config::AppConfig, isolate, packages};
use ysc_host::rules;

pub const USAGE: &str = "usage: gay-server lint <app>... [-D|-W|-A RULE-OR-GROUP]... [--max-line N] [--no-layout] [--strict] [--json]
  Check each app's main program (app.yaml `main`, main.ys by default) without running it,
  against the server prelude and the packages app.yaml requires, with the rule levels in
  the app's lint.yaml. The rules are gay-engine lint's: gay-engine lint --rules lists them.
  Prints one line per problem (app/file:line:col: severity rule: message).
  -D NAME        make a rule or a group an error (-W a warning, -A off), over lint.yaml
  --max-line N   also flag lines longer than N characters
  --no-layout    only the code checks, not the layout ones
  --strict       warnings fail too
  --json         one JSON object per app ({dir, problems}) instead
  Exits 1 when an error is found (any problem with --strict), else 0.";

/// The server prelude's answers an app may define for itself
/// (isolate.rs `Isolate::load`).
const HOOKS: &[&str] = &["not-found", "not-allowed"];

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
                    return Err(format!("{a}: no rule or group is called {name} (gay-engine lint --rules lists them)"));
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

/// What an isolate has loaded when the app's program runs, as one YS file:
/// the prelude files, the server prelude, and the names it defines natively.
fn prelude() -> String {
    let mut p = String::from("!ys-0\n");
    for (_, src) in isolate::PRELUDE {
        p.push_str(src);
        p.push('\n');
    }
    p.push_str(isolate::SERVER_PRELUDE.strip_prefix("!ys-0\n").unwrap_or(isolate::SERVER_PRELUDE));
    p.push('\n');
    // Isolate::load defines these natively (the content: folders, url-encode, base64-encode).
    p.push_str("app-content =: hash-map()\n");
    p.push_str("defn url-encode(text): str(text)\n");
    p.push_str("defn base64-encode(text): str(text)\n");
    p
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
    // The lint reads a folder as a game's: the program is main.ys, and the
    // packages come before it as packages/<name>/<file>.
    let mut disk = vec![("main.ys".to_string(), src)];
    for (file, text) in packages::files_for(&config.requires)? {
        let name = packages::PACKAGES.iter().find(|p| p.files.iter().any(|f| f.0 == file)).map_or("package", |p| p.name);
        disk.push((format!("packages/{name}/{file}"), packages::as_ys(text)));
    }
    let mut req = json!({"op": "lint", "only": ["main.ys"], "layout": !o.no_layout});
    if let Some(n) = o.max_line {
        req["max-line"] = json!(n);
    }
    if !o.overrides.is_empty() {
        req["overrides"] = Value::Object(o.overrides.clone());
    }
    if let Ok(text) = std::fs::read_to_string(dir.join(ysc_host::code::LINT_FILE)) {
        req["config"] = ys_server_core::load::lint_config(&text);
    }
    let a = ysc_host::code::answer(&req, &disk, &prelude()).map_err(|e| e.to_string())?;
    let mut problems = a["problems"].as_array().cloned().unwrap_or_default();
    // The prelude's not-found and not-allowed are there to be replaced
    // (docs/server.md), so defining them is not shadowing.
    problems.retain(|p| !(p["rule"] == "shadow-prelude" && HOOKS.iter().any(|h| p["msg"].as_str().is_some_and(|m| m.starts_with(&format!("{h} replaces "))))));
    if config.main != "main.ys" {
        for p in &mut problems {
            if p["file"] == "main.ys" {
                p["file"] = json!(config.main);
            }
        }
    }
    Ok(problems)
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
                let p = std::env::temp_dir().join(format!("gay-server-lint-{}-{n}", std::process::id()));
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
defn home(req): html(html-string([\"p\" \"hi\"]))\n\
defn go(req): redirect(\"/\")\n\
defn page(req): text(content-file(\"a.md\") clamp(1 0 2))\n\
defn bad(req): jsn(1)\n\
defn game(req): draw-rect(0 0 1 1)\n\
defn not-found(req): text(404 \"none\")\n\
routes =:: [[GET, /, home]]\n";
        let d = app(&[("main.ys", main), ("app.yaml", "requires: [html]\n")]);
        assert_eq!(found(&d), vec![("main.ys".into(), "unknown-name".into(), 5), ("main.ys".into(), "unknown-name".into(), 6)]);
        // Without requires, html-string is unknown.
        let d = app(&[("main.ys", main)]);
        assert_eq!(found(&d).len(), 3);
    }

    /// app.yaml `main` names the program, and problems name that file.
    #[test]
    fn reads_the_main_app_yaml_names() {
        let d = app(&[("app.ys", "!ys-0\ndefn home(req): nosuch(req)\nroutes =:: [[GET, /, home]]\n"), ("app.yaml", "main: app.ys\n")]);
        assert_eq!(found(&d), vec![("app.ys".into(), "unknown-name".into(), 2)]);
    }

    /// Every app in backend/ lints without errors.
    #[test]
    fn the_backend_apps_have_no_errors() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../backend");
        let mut seen = 0;
        for e in std::fs::read_dir(&root).unwrap().flatten() {
            let dir = e.path();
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
