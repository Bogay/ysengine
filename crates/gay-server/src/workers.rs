//! `gay-server build <app> --target workers`: the app as a Cloudflare Worker.
//!
//! The output folder holds:
//!
//! - `worker.js`: the Worker (crates/gay-server/workers/worker.js), the same
//!   for every app: it reads requests and does the asks (fetch, sleep, D1).
//!   `channels.js` is its part for channels,
//!   `plugin-calls.js` calls the app's own plugins for it, and `util.js` is
//!   what they share.
//! - `gay-server.wasm`: crates/gay-server/workers/wasm, gay-server-core as a
//!   wasm module: routes, YS, crypto, the fetch allow-list.
//! - `app.js`: the app as data: app.yaml, main.ys, the `content:` folders'
//!   files, and migrations/*.sql split into statements (D1 runs a migration
//!   as one batch; gay-server-core's [`split_sql`]).
//! - `plugins.js` and a `plugin-NAME.wasm` for each of the app's own
//!   WebAssembly plugins: Cloudflare compiles only modules that are imported,
//!   as they are deployed.
//! - `public/`: the `static:` folder, as Cloudflare's static assets.
//! - `wrangler.toml`, written only when the folder has none, so edits stay
//!   (app.yaml `cron` becomes its `[triggers] crons`).

use crate::isolate::{App, Isolate};
use crate::storage::migrations;
use crate::wasm::read_app;
use base64::Engine;
use gay_server_core::config::MailTo;
use gay_server_core::sql::split_sql;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const WORKER_JS: &str = include_str!("../workers/worker.js");
/// The files beside it that it imports.
const WORKER_PARTS: [(&str, &str); 3] = [("channels.js", include_str!("../workers/channels.js")), ("plugin-calls.js", include_str!("../workers/plugin-calls.js")), ("util.js", include_str!("../workers/util.js"))];

/// Where the wasm module comes from.
pub enum Wasm {
    /// The gay-server.wasm next to this program, as a release ships it, or one built from
    /// crates/gay-server/workers/wasm (in a source checkout).
    Default,
    /// A module built before.
    File(PathBuf),
}

/// app.yaml `workers`, with GAY_WORKERS_NAME, GAY_WORKERS_D1 and
/// GAY_WORKERS_R2 from the environment over it (checked the same way), so a
/// deploy script can name the resources of an app it doesn't own.
fn workers_settings(app: &App, vars: &[(String, String)]) -> Result<gay_server_core::config::WorkersConfig, String> {
    let mut w = app.config.workers.clone();
    // A variable is in wrangler.toml and the dashboard for anyone to read.
    if let Some((k, _)) = vars.iter().find(|(k, _)| app.config.secrets.contains(k)) {
        return Err(format!("--var {k}: {k} is a secret (app.yaml secrets), and a variable is plain text in wrangler.toml; set it with `npx wrangler secret put {k}`"));
    }
    if let Some((k, _)) = vars.iter().find(|(k, _)| !app.config.env.contains(k)) {
        return Err(format!("--var {k}: {k} isn't in app.yaml env, so the app wouldn't see it"));
    }
    w.vars.extend(vars.iter().cloned());
    let mut env = serde_json::Map::new();
    for (key, var) in [("name", "GAY_WORKERS_NAME"), ("d1", "GAY_WORKERS_D1"), ("r2", "GAY_WORKERS_R2")] {
        if let Ok(v) = std::env::var(var)
            && !v.trim().is_empty()
        {
            env.insert(key.into(), serde_json::Value::String(v));
        }
    }
    let from_env = gay_server_core::config::workers_config(&serde_json::Value::Object(env)).map_err(|e| {
        let e = e.replace("app.yaml: workers.name", "GAY_WORKERS_NAME").replace("app.yaml: workers.d1", "GAY_WORKERS_D1");
        e.replace("app.yaml: workers.r2", "GAY_WORKERS_R2")
    })?;
    w.name = from_env.name.or(w.name);
    w.d1 = from_env.d1.or(w.d1);
    w.r2 = from_env.r2.or(w.r2);
    Ok(w)
}

/// The longest a job may run on Workers.
const JOB_MS: u64 = 14 * 60_000;
/// The Cron Trigger that looks after jobs (worker.js `tend`).
const EACH_MINUTE: &str = "* * * * *";

/// The Cron Triggers a Worker needs: app.yaml `cron`, and one for jobs.
fn crons(app: &App) -> Vec<&str> {
    let mut l: Vec<&str> = app.config.cron.iter().map(|c| c.expr.as_str()).collect();
    if !app.config.jobs.is_empty() && !l.contains(&EACH_MINUTE) {
        l.push(EACH_MINUTE);
    }
    l
}

/// Does this YS source use the app's files: `blob-put` and the rest, `plugin-file`, or a kept file
/// in a `"multipart"` (`{"blob" key}`)? A map key or a word in a comment that is only "blob" doesn't.
fn keeps_files(src: &str) -> bool {
    let calls = |name: &str| {
        src.match_indices(name).any(|(i, _)| {
            let before = src.get(..i).and_then(|s| s.chars().next_back());
            !before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '/'))
        })
    };
    calls("blob-") || calls("plugin-file") || (src.contains("multipart") && (src.contains("\"blob\"") || src.contains("'blob'")))
}

/// The `EMAIL` binding for app.yaml `workers.mail`, if it has one. Without the address that
/// `env:NAME` names there is no binding: one with no address could send to more people.
fn mail_binding(w: &gay_server_core::config::WorkersConfig) -> Option<String> {
    let one = |to: &str| format!("destination_address = {}\n", serde_json::Value::String(to.into()));
    let (note, to) = match w.mail.as_ref()? {
        MailTo::Any => ("to any address that Cloudflare lets this account send to", String::new()),
        MailTo::One(a) => ("to this address alone", one(a)),
        MailTo::Env(n) => match w.vars.iter().rev().find(|(k, _)| k == n).map(|(_, v)| v.trim()) {
            Some(a) if gay_server_core::config::address_ok(a) => ("to this address alone", one(a)),
            _ => {
                eprintln!("[gay-server] note: app.yaml workers.mail is env:{n}, and {n} has no e-mail address (workers.vars or --var {n}=ADDRESS), so the Worker can't send mail");
                return Some(format!("\n# app.yaml workers.mail: set {n} to an e-mail address when building, or add it here:\n# [[send_email]]\n# name = \"EMAIL\"\n# destination_address = \"\"\n"));
            }
        },
    };
    Some(format!("\n# Mail (mail-send), {note} (app.yaml workers.mail).\n# `wrangler dev` writes what it would send to files.\n[[send_email]]\nname = \"EMAIL\"\n{to}"))
}

fn wrangler_toml(name: &str, app: &App, w: &gay_server_core::config::WorkersConfig, has_migrations: bool) -> String {
    let name = w.name.as_deref().unwrap_or(name);
    let mut t = format!(
        "# The Worker for {name} (gay-server build --target workers; docs/server.md).
# `gay-server build` writes this file only when there is none: edit it freely.
name = \"{name}\"
main = \"worker.js\"
compatibility_date = \"2026-11-01\"
# request.signal: a channel stream sees its client leave at once.
compatibility_flags = [\"enable_request_signal\"]
"
    );
    let db = match &w.d1 {
        Some(id) => format!(
            "
# The app's database (sql and kv asks): app.yaml workers.d1.
# `wrangler dev` uses a local one either way.
[[d1_databases]]
binding = \"DB\"
database_name = \"{name}\"
database_id = \"{id}\"
"
        ),
        None => format!(
            "
# The app's database (sql and kv asks), by name: wrangler 4.45 or later finds
# it, or makes it on the first deploy (the API token needs D1 permission). To
# bind one by id instead, set app.yaml workers.d1 (or GAY_WORKERS_D1), or add
#   database_id = \"<the id npx wrangler d1 create {name} prints>\"
# `wrangler dev` uses a local one either way.
[[d1_databases]]
binding = \"DB\"
database_name = \"{name}\"
"
        ),
    };
    if has_migrations {
        t.push_str(&db);
    } else {
        t.push_str("\n# For sql and kv asks, bind a D1 database as DB:\n");
        for line in db.lines().skip(1).filter(|l| !l.starts_with('#') && (l.starts_with('[') || l.contains(" = "))) {
            t.push_str(&format!("# {line}\n"));
        }
    }
    // Always there: worker.js exports the class, and an app that never asks
    // for a channel never makes an object.
    t.push_str(
        "
# Channels (subscribe, publish, ...): a Durable Object per channel name.
[[durable_objects.bindings]]
name = \"CHANNELS\"
class_name = \"Channel\"

[[migrations]]
tag = \"channels-v1\"
new_sqlite_classes = [\"Channel\"]

# Actors (app.yaml actors): a Durable Object per actor (kind and key).
[[durable_objects.bindings]]
name = \"ACTORS\"
class_name = \"Actor\"

[[migrations]]
tag = \"actors-v1\"
new_sqlite_classes = [\"Actor\"]
",
    );
    // Files (blob asks): an R2 bucket. Bound when app.yaml names one or main.ys uses blobs; a
    // binding to a bucket that doesn't exist yet would stop a deploy.
    let bucket = w.r2.clone().unwrap_or_else(|| format!("{name}-blobs"));
    let r2 = format!(
        "
# Files (blob asks): an R2 bucket. Make it once with
#   npx wrangler r2 bucket create {bucket}
# `wrangler dev` uses a local one either way.
[[r2_buckets]]
binding = \"BLOBS\"
bucket_name = \"{bucket}\"
"
    );
    // The packages it requires count too: the registry package keeps files.
    let package_blobs = gay_server_core::packages::files_for(&app.config.requires)
        .map(|fs| fs.iter().any(|(_, _, src)| keeps_files(src)))
        .unwrap_or(false);
    if w.r2.is_some() || keeps_files(&app.main_src) || package_blobs {
        t.push_str(&r2);
    } else {
        t.push_str("\n# For blob asks, bind an R2 bucket as BLOBS:\n");
        for line in r2.lines().skip(1).filter(|l| l.starts_with('[') || l.contains(" = ")) {
            t.push_str(&format!("# {line}\n"));
        }
    }
    t.push_str(&mail_binding(w).unwrap_or_default());
    if app.config.static_dir.is_some() {
        t.push_str(
            "\n# app.yaml static: the folder's files, copied to public/ by gay-server build.\n# Cloudflare serves them before the Worker runs; static-cache and static-headers\n# go into public/_headers.\n[assets]\ndirectory = \"./public\"\n",
        );
    }
    if !app.config.jobs.is_empty() {
        let most = if app.config.jobs_at_once > 0 { format!("max_concurrency = {}\n", app.config.jobs_at_once.min(250)) } else { String::new() };
        t.push_str(&format!(
            "\n# Background jobs (app.yaml jobs): a queue that wakes the Worker when there is one\n# (the jobs themselves are in the database). Make it once with\n#   npx wrangler queues create {name}-jobs\n# `wrangler dev` uses a local one.\n[[queues.producers]]\nbinding = \"JOBS\"\nqueue = \"{name}-jobs\"\n\n[[queues.consumers]]\nqueue = \"{name}-jobs\"\nmax_batch_size = 1\nmax_batch_timeout = 0\n{most}\n# A call's CPU time is at most 30 s; the Paid plan allows up to 5 minutes:\n# [limits]\n# cpu_ms = 300000\n"
        ));
    }
    let crons: Vec<String> = crons(app).iter().map(|c| format!("\"{c}\"")).collect();
    if !crons.is_empty() {
        t.push_str(&format!(
            "\n# app.yaml cron: when Cloudflare calls main.ys's scheduled(event) (UTC). Keep\n# the two lists the same (app.yaml jobs need \"* * * * *\" too); `wrangler dev --test-scheduled` runs one at /__scheduled.\n[triggers]\ncrons = [{}]\n",
            crons.join(", ")
        ));
    }
    if !app.config.env.is_empty() {
        t.push_str("\n# app.yaml env: set each as a variable here (app.yaml workers.vars, or\n# build --var), or as a secret (npx wrangler secret put NAME; .dev.vars for\n# wrangler dev).\n[vars]\n");
        for n in &app.config.env {
            match w.vars.iter().rev().find(|(k, _)| k == n) {
                // A JSON string is a TOML basic string too.
                Some((_, v)) => t.push_str(&format!("{n} = {}\n", serde_json::Value::String(v.clone()))),
                None => t.push_str(&format!("# {n} = \"\"\n")),
            }
        }
    }
    if !app.config.secrets.is_empty() {
        t.push_str("\n# app.yaml secrets: never variables. Set each with `npx wrangler secret put NAME`\n# (.dev.vars for wrangler dev):\n");
        for n in &app.config.secrets {
            t.push_str(&format!("#   {n}\n"));
        }
    }
    if w.logs != Some(false) {
        t.push_str("\n# Workers Logs: each request with its CPU time (app.yaml workers.logs: false\n# turns them off).\n[observability]\nenabled = true\n");
    }
    t
}

/// Cloudflare's `_headers` file for the static assets: app.yaml's
/// `static-cache` and `static-headers` for every file, then the static
/// folder's own `_headers` (Cloudflare joins the rules that match), or None
/// when there is nothing to say.
fn assets_headers(app: &App) -> Option<String> {
    let own = app.statics.files.get("/_headers").map(|f| String::from_utf8_lossy(&f.body).into_owned());
    let cache = app.config.static_cache.as_ref().map(|c| ("cache-control".to_string(), c.clone()));
    let lines: Vec<String> = cache.iter().chain(&app.config.static_headers).map(|(k, v)| format!("  {k}: {v}\n")).collect();
    if lines.is_empty() {
        return own;
    }
    let mut t = format!("# Written by gay-server build from app.yaml static-cache and static-headers.\n/*\n{}", lines.concat());
    if let Some(own) = own {
        t.push_str("\n# The static folder's own _headers:\n");
        t.push_str(&own);
    }
    Some(t)
}

/// A Worker's (or a one-file build's) name from the app folder's: lower case, letters, digits and dashes.
pub fn worker_name(dir: &Path) -> String {
    let base = std::fs::canonicalize(dir).ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    let mut n: String = base.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    n = n.trim_matches('-').to_string();
    if n.is_empty() { "gay-server-app".into() } else { n }
}

/// The release's module beside the program EXE: built from the same commit, so it fits the
/// worker.js in the program (a checkout this one was built in may have moved on).
fn wasm_beside(exe: &Path) -> Option<PathBuf> {
    let p = exe.canonicalize().ok()?.with_file_name("gay-server.wasm");
    p.is_file().then_some(p)
}

fn build_wasm() -> Result<PathBuf, String> {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("workers/wasm");
    if !crate_dir.join("Cargo.toml").exists() {
        return Err(format!(
            "{} isn't here (gay-server was built elsewhere) and there is no gay-server.wasm next to this program: pass --wasm FILE, the release's gay-server-<version>.wasm",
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

/// The app's own plugins as app.js has them (`{"name", "yaml"}` with its
/// `"functions"`, or with its module in base64 as `"wasm"` when it runs on
/// wasmi inside gay-server.wasm, app.yaml `same-as-game:`), and the files
/// for the others: each module, and the plugins.js that imports them.
fn own_plugins(dir: &Path, app: &App) -> Result<(Vec<serde_json::Value>, Vec<(String, Vec<u8>)>), String> {
    let (mut out, mut files) = (Vec::new(), Vec::new());
    let (mut imports, mut list) = (String::new(), Vec::new());
    for (i, p) in app.plugins.iter().enumerate() {
        let path = dir.join("plugins").join(&p.name).join("plugin.yaml");
        let yaml = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if p.runtime.is_none() {
            let wasm = base64::engine::general_purpose::STANDARD.encode(&p.wasm);
            out.push(json!({"name": p.name, "yaml": yaml, "wasm": wasm}));
            list.push("null".to_string());
            continue;
        }
        let (functions, module) = crate::wasm::for_workers(p)?;
        out.push(json!({"name": p.name, "yaml": yaml, "functions": functions}));
        let file = format!("plugin-{}.wasm", p.name);
        imports.push_str(&format!("import m{i} from './{file}';\n"));
        list.push(format!("m{i}"));
        files.push((file, module));
    }
    let js = format!(
        "// The app's own WebAssembly plugins, for worker.js, in the order of app.js `plugins`\n// (null: one that runs inside gay-server.wasm): written by gay-server build.\n{imports}export default [{}];\n",
        list.join(", ")
    );
    files.push(("plugins.js".into(), js.into_bytes()));
    Ok((out, files))
}

/// Build the Worker for the app in `dir` into `out`.
/// `vars` (`--var KEY=VALUE`) go into a new wrangler.toml's `[vars]` over
/// app.yaml `workers.vars`.
pub fn build(dir: &Path, out: &Path, wasm: Wasm, vars: &[(String, String)]) -> Result<(), String> {
    let app = read_app(dir)?;
    // Fail here, not on the first request: the app must load.
    Isolate::load(&app)?;
    if !app.config.jobs.is_empty() {
        // A queue's consumer has 15 minutes, and what comes after the job takes a moment.
        if let Some((name, j)) = app.config.jobs.iter().find(|(_, j)| j.deadline_ms > JOB_MS) {
            return Err(format!("app.yaml: jobs.{name}.deadline-ms is {} ms, but a job may run for at most {JOB_MS} ms (14 minutes) on Cloudflare Workers", j.deadline_ms));
        }
    }
    let (plugins, plugin_files) = own_plugins(dir, &app)?;
    let migs: Vec<_> = migrations(dir, &app.config.requires)?.into_iter().map(|(name, sql)| json!([name, split_sql(&sql)])).collect();
    let tables = if app.config.jobs.is_empty() { Vec::new() } else { split_sql(gay_server_core::jobs::TABLES) };
    let config_text = match std::fs::read_to_string(dir.join("app.yaml")) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("app.yaml: {e}")),
    };
    let wasm_path = match wasm {
        Wasm::File(p) => p,
        Wasm::Default => match std::env::current_exe().ok().as_deref().and_then(wasm_beside) {
            Some(p) => p,
            None => build_wasm()?,
        },
    };
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let write = |name: &str, bytes: &[u8]| std::fs::write(out.join(name), bytes).map_err(|e| format!("{}: {e}", out.join(name).display()));
    let data = json!({"config": config_text, "main": app.main_name, "src": app.main_src, "migrations": migs, "tables": tables, "content": *app.content, "plugins": plugins});
    // The static: folder, as Cloudflare's static assets: served before the
    // Worker runs, with their own ETags and caching.
    let assets = out.join("public");
    if let Ok(a) = assets.canonicalize() {
        // `--out` the app folder itself (or above it) would make public/ one
        // of the app's own folders: never delete those.
        let own = std::iter::once(dir.to_path_buf()).chain(app.config.static_dir.iter().chain(&app.config.content).map(|f| dir.join(f)));
        if let Some(f) = own.filter_map(|f| f.canonicalize().ok()).find(|f| f.starts_with(&a)) {
            return Err(format!("{} would replace {}: build into another --out folder", assets.display(), f.display()));
        }
        std::fs::remove_dir_all(&assets).map_err(|e| format!("{}: {e}", assets.display()))?;
    }
    if app.config.static_dir.is_some() {
        for (url, f) in &app.statics.files {
            let p = assets.join(&url[1..]);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            std::fs::write(&p, &f.body).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        if let Some(h) = assets_headers(&app) {
            let p = assets.join("_headers");
            std::fs::create_dir_all(&assets).map_err(|e| format!("{}: {e}", assets.display()))?;
            std::fs::write(&p, h).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    write(
        "app.js",
        format!("// The app, for worker.js: written by gay-server build from {}.\nexport default {data};\n", dir.display()).as_bytes(),
    )?;
    for (name, bytes) in &plugin_files {
        write(name, bytes)?;
    }
    write("worker.js", WORKER_JS.as_bytes())?;
    for (name, js) in WORKER_PARTS {
        write(name, js.as_bytes())?;
    }
    let module = std::fs::read(&wasm_path).map_err(|e| format!("{}: {e}", wasm_path.display()))?;
    write("gay-server.wasm", &module)?;
    if !out.join("wrangler.toml").exists() {
        write("wrangler.toml", wrangler_toml(&worker_name(dir), &app, &workers_settings(&app, vars)?, !migs.is_empty() || !tables.is_empty()).as_bytes())?;
    } else {
        let t = std::fs::read_to_string(out.join("wrangler.toml")).unwrap_or_default();
        if !t.contains("CHANNELS") {
            eprintln!("[gay-server] note: {} binds no CHANNELS Durable Object, so channel asks fail (see docs/server.md)", out.join("wrangler.toml").display());
        }
        if app.config.workers.mail.is_some() && !t.contains("[[send_email]]") {
            eprintln!("[gay-server] note: {} has no [[send_email]] named EMAIL, so app.yaml workers.mail can't send (see docs/server.md)", out.join("wrangler.toml").display());
        }
        if !app.config.actors.is_empty() && !t.contains("ACTORS") {
            eprintln!("[gay-server] note: {} binds no ACTORS Durable Object, so app.yaml actors can't run (see docs/server.md)", out.join("wrangler.toml").display());
        }
        if app.config.static_dir.is_some() && !t.contains("[assets]") {
            eprintln!("[gay-server] note: {} has no [assets] directory = \"./public\", so app.yaml static isn't served", out.join("wrangler.toml").display());
        }
        if !app.config.jobs.is_empty() && !t.contains("JOBS") {
            eprintln!("[gay-server] note: {} binds no JOBS queue, so app.yaml jobs can't run (see docs/server-jobs.md)", out.join("wrangler.toml").display());
        }
        if let Some(c) = crons(&app).into_iter().find(|c| !t.contains(&format!("\"{c}\""))) {
            eprintln!("[gay-server] note: {} needs the cron {c:?} in {}'s [triggers] crons", if c == EACH_MINUTE { "app.yaml jobs" } else { "app.yaml cron" }, out.join("wrangler.toml").display());
        }
    }
    if let Some((kind, _)) = app.config.actors.iter().find(|(_, a)| a.webtransport) {
        eprintln!("[gay-server] note: Workers have no WebTransport: actors.{kind} takes WebSockets alone there");
    }
    eprintln!("[gay-server] {} as a Worker in {} (gay-server.wasm {} KB)", dir.display(), out.display(), module.len() >> 10);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bucket_is_bound_only_for_an_app_that_keeps_files() {
        for uses in [
            "defn a(req): ask(blob-put('k' req.upload.handle) json)",
            "defn a(req): blob-reply('k')",
            "  ask plugin-file('shrink' from to):",
            "  ask fetch(url {'multipart' {'f' {'blob' key}}}):",
            r#"  ask fetch(url {"multipart" {"f" {"blob" key}}}):"#,
        ] {
            assert!(keeps_files(uses), "{uses}");
        }
        for not in ["get(file 'blob')", "# its name and its blob", "[GET, /blob-page, page]", "my-blob-name =: 1", "... on Blob {text}"] {
            assert!(!keeps_files(not), "{not}");
        }
        // The merge queue asks GitHub about git's blobs and keeps no files of its own.
        assert!(!keeps_files(include_str!("../../../examples/server/gaytekeeper/main.ys")));
        assert!(keeps_files(include_str!("../../../examples/server/level-hub/main.ys")));
    }

    #[test]
    fn mail_goes_where_app_yaml_says() {
        let toml = |mail: &str, vars: serde_json::Value| mail_binding(&gay_server_core::config::workers_config(&json!({"mail": mail, "vars": vars})).unwrap()).unwrap();
        assert!(toml("ann@example.com", json!({})).ends_with("\n[[send_email]]\nname = \"EMAIL\"\ndestination_address = \"ann@example.com\"\n"));
        assert!(toml("env:ADMIN", json!({"ADMIN": "ann@example.com"})).ends_with("\ndestination_address = \"ann@example.com\"\n"));
        assert!(toml("any", json!({})).ends_with("\n[[send_email]]\nname = \"EMAIL\"\n"));
        // No address: no binding, not one that sends to anyone.
        for vars in [json!({}), json!({"ADMIN": ""}), json!({"ADMIN": "ann"})] {
            assert!(toml("env:ADMIN", vars).lines().all(|l| l.is_empty() || l.starts_with('#')));
        }
        assert_eq!(mail_binding(&Default::default()), None);
        for bad in ["ann", "env:", "env:A B", "a@b.c, d@e.f", ""] {
            assert!(gay_server_core::config::workers_config(&json!({"mail": bad})).unwrap_err().contains("workers.mail wants"), "{bad}");
        }
    }

    #[test]
    fn finds_the_wasm_module_next_to_the_program() {
        let dir = gay_test_tmp::dir().join(format!("gay-server-beside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("gay-server");
        std::fs::write(&exe, "").unwrap();
        assert_eq!(wasm_beside(&exe), None);
        std::fs::write(dir.join("gay-server.wasm"), "").unwrap();
        assert_eq!(wasm_beside(&exe), Some(dir.canonicalize().unwrap().join("gay-server.wasm")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
