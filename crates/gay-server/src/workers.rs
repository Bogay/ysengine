//! `gay-server build <app> --target workers`: the app as a Cloudflare Worker.
//!
//! The output folder holds:
//!
//! - `worker.js`: the Worker (crates/gay-server/workers/worker.js), the same
//!   for every app: it reads requests and does the asks (fetch, sleep, D1).
//! - `gay-server.wasm`: crates/gay-server/workers/wasm, ys-server-core as a
//!   wasm module: routes, YS, crypto, the fetch allow-list.
//! - `app.js`: the app as data: app.yaml, main.ys, and migrations/*.sql
//!   split into statements (D1 runs a migration as one batch).
//! - `wrangler.toml`, written only when the folder has none, so edits stay.

use crate::isolate::{App, Isolate};
use crate::storage::migrations;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const WORKER_JS: &str = include_str!("../workers/worker.js");

/// Where the wasm module comes from.
pub enum Wasm {
    /// Build crates/gay-server/workers/wasm (from a source checkout).
    Build,
    /// A module built before.
    File(PathBuf),
}

/// Split SQL text into statements: at `;` outside quotes and comments, and
/// not inside a CREATE TRIGGER's BEGIN ... END. Comments are dropped.
pub fn split_sql(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    // The statement so far, and the same without its quoted parts (for
    // finding a trigger's END: not one in a string or a name).
    let mut cur = String::new();
    let mut bare = String::new();
    let mut chars = text.chars().peekable();
    let flush = |cur: &mut String, bare: &mut String, out: &mut Vec<String>| {
        let s = cur.trim();
        if !s.is_empty() {
            out.push(s.to_string());
        }
        cur.clear();
        bare.clear();
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' | '`' | '[' => {
                let close = if c == '[' { ']' } else { c };
                cur.push(c);
                bare.push(' ');
                while let Some(d) = chars.next() {
                    cur.push(d);
                    if d == close {
                        // '' inside a string is a quote, not the end.
                        if close != ']' && chars.peek() == Some(&close) {
                            cur.push(chars.next().unwrap_or(close));
                            continue;
                        }
                        break;
                    }
                }
            }
            '-' if chars.peek() == Some(&'-') => {
                for d in chars.by_ref() {
                    if d == '\n' {
                        cur.push('\n');
                        bare.push(' ');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for d in chars.by_ref() {
                    if last == '*' && d == '/' {
                        break;
                    }
                    last = d;
                }
                cur.push(' ');
                bare.push(' ');
            }
            ';' => {
                if in_trigger(&bare) {
                    cur.push(';');
                    bare.push(';');
                } else {
                    flush(&mut cur, &mut bare, &mut out);
                }
            }
            c => {
                cur.push(c);
                bare.push(c);
            }
        }
    }
    flush(&mut cur, &mut bare, &mut out);
    out
}

/// A CREATE TRIGGER whose body hasn't reached its END yet: its BEGIN and
/// each CASE inside it take an END. `stmt` has no quoted parts.
fn in_trigger(stmt: &str) -> bool {
    let words: Vec<String> = stmt.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).map(str::to_ascii_uppercase).collect();
    let trigger = match words.as_slice() {
        [a, b, ..] if a == "CREATE" && b == "TRIGGER" => true,
        [a, b, c, ..] if a == "CREATE" && (b == "TEMP" || b == "TEMPORARY") && c == "TRIGGER" => true,
        _ => false,
    };
    if !trigger {
        return false;
    }
    let count = |w: &str| words.iter().filter(|x| *x == w).count();
    count("BEGIN") == 0 || count("END") < count("BEGIN") + count("CASE")
}

fn wrangler_toml(name: &str, app: &App, has_migrations: bool) -> String {
    let mut t = format!(
        "# The Worker for {name} (gay-server build --target workers; docs/server.md).
# `gay-server build` writes this file only when there is none: edit it freely.
name = \"{name}\"
main = \"worker.js\"
compatibility_date = \"2026-11-01\"
"
    );
    let db = format!(
        "
# The app's database (sql and kv asks). Make it once with
#   npx wrangler d1 create {name}
# and put the id it prints here. `wrangler dev` uses a local one either way.
[[d1_databases]]
binding = \"DB\"
database_name = \"{name}\"
database_id = \"00000000-0000-0000-0000-000000000000\"
"
    );
    if has_migrations {
        t.push_str(&db);
    } else {
        t.push_str("\n# For sql and kv asks, bind a D1 database as DB:\n");
        for line in db.lines().skip(1).filter(|l| l.starts_with('[') || l.contains(" = ")) {
            t.push_str(&format!("# {line}\n"));
        }
    }
    if !app.config.env.is_empty() {
        t.push_str("\n# app.yaml env: set each as a variable here, or as a secret\n# (npx wrangler secret put NAME; .dev.vars for wrangler dev).\n[vars]\n");
        for n in &app.config.env {
            t.push_str(&format!("# {n} = \"\"\n"));
        }
    }
    t
}

/// A Worker's name from the app folder's: lower case, letters, digits and dashes.
fn worker_name(dir: &Path) -> String {
    let base = std::fs::canonicalize(dir).ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    let mut n: String = base.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    n = n.trim_matches('-').to_string();
    if n.is_empty() { "gay-server-app".into() } else { n }
}

fn build_wasm() -> Result<PathBuf, String> {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("workers/wasm");
    if !crate_dir.join("Cargo.toml").exists() {
        return Err(format!(
            "{} isn't here (gay-server was built elsewhere): pass --wasm FILE, a gay-server.wasm built before",
            crate_dir.display()
        ));
    }
    eprintln!("[gay-server] building the wasm module (crates/gay-server/workers/wasm)");
    let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["build", "--release", "--quiet", "--target", "wasm32-unknown-unknown"])
        .current_dir(&crate_dir)
        .status()
        .map_err(|e| format!("running cargo: {e}"))?;
    if !status.success() {
        return Err("building the wasm module failed (rustup target add wasm32-unknown-unknown?)".into());
    }
    Ok(crate_dir.join("target/wasm32-unknown-unknown/release/gay_server_worker.wasm"))
}

/// Build the Worker for the app in `dir` into `out`.
pub fn build(dir: &Path, out: &Path, wasm: Wasm) -> Result<(), String> {
    let app = App::read(dir)?;
    // Fail here, not on the first request: the app must load.
    Isolate::load(&app)?;
    let migs: Vec<_> = migrations(dir)?.into_iter().map(|(name, sql)| json!([name, split_sql(&sql)])).collect();
    let config_text = match std::fs::read_to_string(dir.join("app.yaml")) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("app.yaml: {e}")),
    };
    let wasm_path = match wasm {
        Wasm::File(p) => p,
        Wasm::Build => build_wasm()?,
    };
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let write = |name: &str, bytes: &[u8]| std::fs::write(out.join(name), bytes).map_err(|e| format!("{}: {e}", out.join(name).display()));
    let data = json!({"config": config_text, "main": app.main_name, "src": app.main_src, "migrations": migs});
    write(
        "app.js",
        format!("// The app, for worker.js: written by gay-server build from {}.\nexport default {data};\n", dir.display()).as_bytes(),
    )?;
    write("worker.js", WORKER_JS.as_bytes())?;
    let module = std::fs::read(&wasm_path).map_err(|e| format!("{}: {e}", wasm_path.display()))?;
    write("gay-server.wasm", &module)?;
    if !out.join("wrangler.toml").exists() {
        write("wrangler.toml", wrangler_toml(&worker_name(dir), &app, !migs.is_empty()).as_bytes())?;
    }
    eprintln!("[gay-server] {} as a Worker in {} (gay-server.wasm {} KB)", dir.display(), out.display(), module.len() >> 10);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_sql() {
        let sql = "-- a table; with a comment\nCREATE TABLE a (x TEXT DEFAULT 'a;b', \"c;d\" INT);\n/* ; */ INSERT INTO a VALUES ('it''s; ok', 1);\n\
                   CREATE TRIGGER t AFTER INSERT ON a BEGIN UPDATE a SET x = 'y'; DELETE FROM a WHERE 0; END;\nSELECT 1";
        assert_eq!(
            split_sql(sql),
            vec![
                "CREATE TABLE a (x TEXT DEFAULT 'a;b', \"c;d\" INT)",
                "INSERT INTO a VALUES ('it''s; ok', 1)",
                "CREATE TRIGGER t AFTER INSERT ON a BEGIN UPDATE a SET x = 'y'; DELETE FROM a WHERE 0; END",
                "SELECT 1",
            ]
        );
        assert!(split_sql("-- nothing\n;;").is_empty());
        // An END in a CASE, a string or a name doesn't end the trigger.
        let t = "CREATE TRIGGER t AFTER INSERT ON a BEGIN UPDATE a SET x = CASE WHEN 1 THEN 'end' ELSE \"end\" END; DELETE FROM a; END";
        assert_eq!(split_sql(&format!("{t};SELECT 2;")), vec![t.to_string(), "SELECT 2".to_string()]);
    }
}
