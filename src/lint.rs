//! `gay-engine lint <game-dir>...`: check games' YS without running them and
//! exit non-zero on a problem, for CI and scripts. The checks are the
//! editor's Code tool's and `gay-engine lsp`'s (crates/ysc-host/src/code.rs),
//! plus the `layout` ones (trailing whitespace, line ends, the final newline,
//! and with `--max-line` long lines).

use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::path::PathBuf;

const USAGE: &str = "usage: gay-engine lint <game-dir>... [--max-line N] [--no-layout] [--strict] [--json]
  Check each game's main.ys, src/*.ys and plugins/<name>/*.ys without running them.
  Prints one line per problem (dir/file:line:col: severity rule: message).
  --max-line N   also flag lines longer than N characters
  --no-layout    only the code checks, not the layout ones
  --strict       warnings fail too
  --json         one JSON object per game ({dir, problems}) instead
  Exits 1 when an error is found (any problem with --strict), else 0.";

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let (mut max_line, mut layout, mut strict, mut as_json) = (None, true, false, false);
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
            "--no-layout" => layout = false,
            "--strict" => strict = true,
            "--json" => as_json = true,
            s if s.starts_with('-') => bail!("unknown option {s}\n{USAGE}"),
            _ => dirs.push(PathBuf::from(a)),
        }
    }
    if dirs.is_empty() {
        bail!("lint needs a game folder\n{USAGE}");
    }
    let (mut errors, mut warnings) = (0, 0);
    for dir in &dirs {
        let problems = check(dir, layout, max_line)?;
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
                println!("{}", line(dir, p));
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
fn check(dir: &std::path::Path, layout: bool, max_line: Option<u64>) -> Result<Vec<Value>> {
    if !dir.join("main.ys").is_file() {
        bail!("{}: no main.ys here, so it is not a game folder", dir.display());
    }
    let mut req = json!({"fs": "code", "op": "lint", "only": crate::files::code_paths(dir), "layout": layout});
    if let Some(n) = max_line {
        req["max-line"] = json!(n);
    }
    let a = crate::files::code_answer(dir, &req).map_err(anyhow::Error::msg)?;
    Ok(a["problems"].as_array().cloned().unwrap_or_default())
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
        let dir = std::env::temp_dir().join(format!("gay-lint-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("main.ys"), "defn init(env): helper(1)  \n").unwrap();
        std::fs::write(dir.join("src/util.ys"), "defn helper(x): nosuch(x)\n").unwrap();
        let ps = check(&dir, true, None).unwrap();
        let got: Vec<String> = ps.iter().map(|p| line(std::path::Path::new("g"), p)).collect();
        assert!(got.iter().any(|l| l.starts_with("g/src/util.ys:1:") && l.contains("error unknown-name: unknown name nosuch")), "{got:?}");
        assert!(got.iter().any(|l| l.starts_with("g/main.ys:1:") && l.contains("warning trailing-whitespace: trailing whitespace")), "{got:?}");
        let plain = check(&dir, false, None).unwrap();
        assert!(plain.iter().all(|p| p["kind"] != "layout"), "{plain:?}");
        assert!(check(&dir.join("src"), true, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_example_games_have_no_errors() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for g in ["pong", "delve"] {
            let ps = check(&root.join("games").join(g), true, None).unwrap();
            let errs: Vec<&Value> = ps.iter().filter(|p| p["severity"] == "error").collect();
            assert!(errs.is_empty(), "{g}: {errs:?}");
        }
    }
}
