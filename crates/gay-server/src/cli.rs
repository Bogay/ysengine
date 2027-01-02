//! The commands of `gay-server`, and of `gay server`, which links this crate (docs/server.md).
//!
//!   gay-server dev <app> [--port N] [--host ADDR] [--isolates N] [--db FILE] [--tls CERT KEY] [--metrics ADDR] [--test-scheduled] [--fetch-also HOST] [--secrets-dir DIR] [--lag MS [--jitter MS] [--lag-seed N]] [--quiet] [--log json]
//!   gay-server run <app> (the same options)
//!   gay-server static <folder> [--port N] [--host ADDR] [--quiet]
//!   gay-server test <app> [NAME] [--db]
//!   gay-server routes <app>
//!   gay-server db backup <app> OUT [--db FILE]
//!   gay-server db restore <app> IN [--db FILE]
//!   gay-server jobs <app> [retry ID | cancel ID] [--db FILE]
//!   gay-server export <app> [--out DIR] [--no-crawl] [--strict-anchors] [--db FILE]
//!   gay-server build <app> [--out FILE]
//!   gay-server build <app> --target workers [--out DIR] [--wasm FILE] [--var KEY=VALUE]...
//!   gay-server --version

use crate::isolate::{App, Isolate};
use crate::server::{start, Options};
use crate::storage::data_dir;
use std::path::{Path, PathBuf};
use std::process::exit;

const USAGE: &str = "usage:
  gay-server dev <app> [options]       reload on save, errors in replies
  gay-server run <app> [options]       production: SIGHUP reloads, SIGTERM drains then stops
      --port N  --host ADDR  --isolates N  --db FILE  --quiet
      --log json                       one JSON object per line (request, its asks, bytes and app log), not text
      --tls CERT KEY                   HTTPS with these PEM files (or app.yaml tls)
      --metrics ADDR                   Prometheus metrics at http://ADDR/metrics (or app.yaml metrics)
      --test-scheduled                 GET /__scheduled?cron=.. runs scheduled(event) now (always on in dev)
      --fetch-also HOST                the app may fetch HOST too (a fake provider on localhost; repeatable)
      --secrets-dir DIR                a file per app.yaml env name (Docker and Kubernetes secrets; systemd's folder by default)
      --lag MS [--jitter MS] [--lag-seed N]   hold what actors' sockets are sent, to try netcode on a slow network
  gay-server static <folder> [--port N] [--host ADDR] [--quiet]   a folder's files as they are, with no app
  gay-server test <app> [NAME] [--db]       run <app>/test/*.yaml (--db: storage and crypto asks for real)
  gay-server lint <app>... [-D|-W|-A RULE] [--strict] [--json]          check the app's YS without running it
  gay-server routes <app>                                                  print the route table
  gay-server db backup <app> OUT [--db FILE]     a consistent copy of the app's database, safe while it runs
  gay-server db restore <app> IN [--db FILE]     replace the database with a copy (the server must be stopped)
  gay-server jobs <app> [retry ID | cancel ID] [--db FILE]   the background jobs waiting, running or failed; run one again, or call it off
  gay-server export <app> [--out DIR] [--no-crawl] [--strict-anchors] [--db FILE]   the app as a static site (in <app>/dist/site)
  gay-server build <app> [--out FILE]  one file to deploy: this binary with the app inside (<app>/dist/<name>)
  gay-server build <app> --target workers [--out DIR] [--wasm FILE] [--var KEY=VALUE]...   a Cloudflare Worker (in <app>/dist)
  (GAY_SERVER_DATA=DIR in the environment: app.yaml's relative db and blobs are in DIR, not in <app>)
  gay-server licenses [--self]         the licences of what this program is made from (--self: its own)
  gay-server --version";

/// What the program and gay-server.wasm are made from (build/notices.rs; `just notices`).
const NOTICES: &str = include_str!("../THIRD_PARTY_NOTICES.txt");

fn licenses(own: bool) {
    use std::io::Write as _;
    let text = if own { include_str!("../../../LICENSE") } else { NOTICES };
    // An error is a reader that stopped reading (`| head`).
    let _ = std::io::stdout().write_all(text.as_bytes());
}

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("{msg}");
    exit(2)
}

/// dev and run's options.
fn options(dev: bool, rest: &[String]) -> Options {
    let mut opts = Options { dev, ..Options::default() };
    let mut i = 0;
    while i < rest.len() {
        let val = || rest.get(i + 1).cloned().unwrap_or_else(|| die(format!("{} wants a value", rest[i])));
        match rest[i].as_str() {
            "--port" => opts.port = Some(val().parse().unwrap_or_else(|_| die("--port wants a number"))),
            "--host" => opts.host = Some(val()),
            "--db" => opts.db = Some(PathBuf::from(val())),
            "--metrics" => opts.metrics = Some(val()),
            "--fetch-also" => opts.fetch_also.push(val()),
            "--secrets-dir" => opts.secrets_dir = Some(PathBuf::from(val())),
            "--tls" => {
                let key = rest.get(i + 2).cloned().unwrap_or_else(|| die("--tls wants two files: CERT KEY"));
                opts.tls = Some((PathBuf::from(val()), PathBuf::from(key)));
                i += 3;
                continue;
            }
            "--lag" | "--jitter" | "--lag-seed" => {
                let n: u64 = val().parse().unwrap_or_else(|_| die(format!("{} wants a number", rest[i])));
                match rest[i].as_str() {
                    "--lag" => opts.lag.ms = n,
                    "--jitter" => opts.lag.jitter = n,
                    _ => opts.lag.seed = n,
                }
                if opts.lag.capped() != opts.lag {
                    die(format!("--lag and --jitter take at most {} ms", gay_server_core::lag::MAX_LAG_MS));
                }
            }
            "--isolates" => opts.isolates = Some(val().parse().unwrap_or_else(|_| die("--isolates wants a number"))),
            "--test-scheduled" => {
                opts.test_scheduled = true;
                i += 1;
                continue;
            }
            "--log" => match val().as_str() {
                "json" => opts.log_json = true,
                "text" => opts.log_json = false,
                other => die(format!("--log wants json or text, not {other}")),
            },
            "--quiet" => {
                opts.quiet = true;
                i += 1;
                continue;
            }
            other => die(format!("unknown option {other}\n{USAGE}")),
        }
        i += 2;
    }
    opts
}

fn serve(dir: &Path, label: &str, opts: Options) {
    let running = start(dir, opts).unwrap_or_else(|e| {
        eprintln!("{e}");
        exit(1)
    });
    let scheme = if running.https { "https" } else { "http" };
    crate::log::server(&format!("{label} on {scheme}://{}", running.addr));
    running.wait();
}

/// `gay-server static <folder> [--port N] [--host ADDR] [--quiet]`.
fn folder(dir: &Path, args: &[String]) {
    let (mut host, mut port, mut quiet) = ("127.0.0.1".to_string(), 8787, false);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let mut val = || args.next().cloned().unwrap_or_else(|| die(format!("{flag} wants a value")));
        match flag.as_str() {
            "--port" => port = val().parse().unwrap_or_else(|_| die("--port wants a number")),
            "--host" => host = val(),
            "--quiet" => quiet = true,
            other => die(format!("unknown option {other}\n{USAGE}")),
        }
    }
    let serving = crate::folder::start(dir, &host, port, quiet).unwrap_or_else(|e| {
        eprintln!("{e}");
        exit(1)
    });
    crate::log::server(&format!("{} on http://{}", dir.display(), serving.addr));
    serving.wait()
}

/// A binary `gay-server build` made, with an app inside: run it.
fn bundled(bundle: &crate::load::ServerBundle, args: &[String]) {
    if matches!(args.first().map(String::as_str), Some("-h" | "--help")) {
        println!("usage: {} [--port N] [--host ADDR] [--isolates N] [--db FILE] [--tls CERT KEY] [--metrics ADDR] [--test-scheduled] [--quiet] [--log json]\n       {0} --version | --licenses\n\
                  an app built with gay-server {}; its database is app.yaml db, from the working directory",
                 std::env::args().next().unwrap_or_default(), env!("CARGO_PKG_VERSION"));
        return;
    }
    if matches!(args.first().map(String::as_str), Some("-V" | "--version")) {
        println!("gay-server {} ({})", env!("CARGO_PKG_VERSION"), gay_ys_host::version());
        return;
    }
    if args.first().is_some_and(|a| a == "--licenses") {
        licenses(false);
        return;
    }
    let dir = crate::bundle::unpack(bundle).unwrap_or_else(|e| {
        eprintln!("{e}");
        exit(1)
    });
    let mut opts = options(false, args);
    if opts.db.is_none() {
        // The database lives where the binary runs, not in the unpacked copy.
        let db = App::read(&dir).map(|a| a.config.db).unwrap_or_else(|e| {
            eprintln!("{e}");
            exit(1)
        });
        opts.db = Some(data_dir(&std::env::current_dir().unwrap_or_default()).join(db));
    }
    let name = std::env::current_exe().ok().and_then(|e| e.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    serve(&dir, &name, opts)
}

/// The app's app.yaml.
fn config(dir: &Path) -> crate::config::AppConfig {
    let p = dir.join("app.yaml");
    match std::fs::read_to_string(&p) {
        Ok(t) => gay_server_core::isolate::config_from_text(&t).unwrap_or_else(|e| die(e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(e) => die(format!("{}: {e}", p.display())),
    }
}

/// `gay-server jobs <app> [retry ID | cancel ID] [--db FILE]`.
fn jobs(args: &[String]) {
    let Some(dir) = args.first().map(Path::new) else { die(USAGE) };
    let (rest, over) = match args[1..].iter().position(|a| a == "--db") {
        None => (args[1..].to_vec(), None),
        Some(i) => {
            let mut rest = args[1..].to_vec();
            let file = rest.get(i + 1).cloned().unwrap_or_else(|| die("--db wants a value"));
            rest.drain(i..=i + 1);
            (rest, Some(PathBuf::from(file)))
        }
    };
    let config = config(dir);
    let db = over.unwrap_or_else(|| data_dir(dir).join(&config.db));
    if !db.is_file() {
        eprintln!("{}: no such database (the app makes it when it first runs)", db.display());
        exit(1)
    }
    let r = crate::storage::Store::open(&db, &[]).and_then(|s| crate::jobs::command(&s, &config, &rest));
    match r {
        Ok(text) => print!("{text}"),
        Err(e) => {
            eprintln!("{e}");
            exit(1)
        }
    }
}

/// `gay-server db backup|restore <app> FILE [--db FILE]`.
fn db(args: &[String]) {
    let (Some(what), Some(dir), Some(file)) = (args.first(), args.get(1), args.get(2)) else { die(USAGE) };
    let over = match &args[3..] {
        [] => None,
        [flag, f] if flag == "--db" => Some(PathBuf::from(f)),
        _ => die(USAGE),
    };
    let dir = Path::new(dir);
    let db = over.unwrap_or_else(|| data_dir(dir).join(config(dir).db));
    let file = Path::new(file);
    let r = match what.as_str() {
        "backup" => crate::storage::backup(&db, file).map(|n| eprintln!("[gay-server] {} -> {} ({n} bytes)", db.display(), file.display())),
        "restore" => crate::storage::restore(&db, file).map(|()| eprintln!("[gay-server] {} restored from {}", db.display(), file.display())),
        other => die(format!("gay-server db wants backup or restore, not {other}")),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        exit(1)
    }
}

/// Where `build` takes the program it puts an app in from, or why there is none.
pub type Base = fn() -> Result<PathBuf, String>;

/// Run the program `gay-server` with its arguments: the app inside it when `build` put one there.
pub fn program(args: &[String]) {
    if let Ok(exe) = std::env::current_exe() {
        match crate::bundle::inside(&exe) {
            Ok(Some((bundle, _))) => return bundled(&bundle, args),
            Ok(None) => {}
            Err(e) => die(e),
        }
    }
    run(args, || std::env::current_exe().map_err(|e| format!("finding this binary: {e}")))
}

/// Run one command. The program's allocator has to be `gay_ys::mem::Counting`, or
/// app.yaml's `limits.memory-mb` stops nothing.
pub fn run(args: &[String], base: Base) {
    let cmd = args.first().map(String::as_str).unwrap_or("");
    if cmd == "--version" || cmd == "-V" {
        println!("gay-server {} ({})", env!("CARGO_PKG_VERSION"), gay_ys_host::version());
        return;
    }
    if matches!(cmd, "" | "-h" | "--help" | "help") {
        println!("{USAGE}");
        return;
    }
    if cmd == "licenses" {
        match args.get(1).map(String::as_str) {
            None => licenses(false),
            Some("--self") => licenses(true),
            Some(other) => die(format!("unknown option {other}\n{USAGE}")),
        }
        return;
    }
    if cmd == "lint" {
        exit(crate::lint::run(&args[1..]));
    }
    if cmd == "jobs" {
        jobs(&args[1..]);
        return;
    }
    if cmd == "db" {
        db(&args[1..]);
        return;
    }
    let Some(dir) = args.get(1).filter(|a| !a.starts_with("--")).map(PathBuf::from) else { die(USAGE) };
    let rest = &args[2..];
    match cmd {
        "dev" | "run" => serve(&dir, &dir.display().to_string(), options(cmd == "dev", rest)),
        "static" => folder(&dir, rest),
        "test" => {
            let db = rest.iter().any(|a| a == "--db");
            let filter = rest.iter().find(|a| !a.starts_with("--")).map(String::as_str);
            match crate::testrun::run(&dir, filter, db) {
                Ok(o) => {
                    println!("{} passed, {} failed", o.passed, o.failed.len());
                    if !o.failed.is_empty() {
                        exit(1);
                    }
                }
                Err(e) => {
                    eprintln!("{e}");
                    exit(1)
                }
            }
        }
        "build" => {
            let (mut target, mut out, mut wasm) = (None, None, crate::workers::Wasm::Default);
            let mut vars = Vec::new();
            let mut i = 0;
            while i < rest.len() {
                let val = || rest.get(i + 1).cloned().unwrap_or_else(|| die(format!("{} wants a value", rest[i])));
                match rest[i].as_str() {
                    "--target" => target = Some(val()),
                    "--out" => out = Some(PathBuf::from(val())),
                    "--wasm" => wasm = crate::workers::Wasm::File(PathBuf::from(val())),
                    "--var" => match val().split_once('=') {
                        Some((k, v)) if !k.is_empty() => vars.push((k.to_string(), v.to_string())),
                        _ => die("--var wants KEY=VALUE"),
                    },
                    other => die(format!("unknown option {other}\n{USAGE}")),
                }
                i += 2;
            }
            let r = match target.as_deref() {
                None | Some("exe") => {
                    let out = out.unwrap_or_else(|| dir.join("dist").join(crate::workers::worker_name(&dir)));
                    base().and_then(|exe| crate::bundle::build(&dir, &exe, &out))
                }
                Some("workers") => crate::workers::build(&dir, &out.unwrap_or_else(|| dir.join("dist")), wasm, &vars),
                Some(t) => die(format!("build --target wants exe (one file, the default) or workers, not {t}")),
            };
            if let Err(e) = r {
                eprintln!("{e}");
                exit(1)
            }
        }
        "export" => {
            let mut opts = crate::export::Options::new();
            let mut strict_anchors = false;
            let mut out = None;
            let mut i = 0;
            while i < rest.len() {
                let val = || rest.get(i + 1).cloned().unwrap_or_else(|| die(format!("{} wants a value", rest[i])));
                match rest[i].as_str() {
                    "--out" => out = Some(PathBuf::from(val())),
                    "--db" => opts.db = Some(PathBuf::from(val())),
                    "--no-crawl" => {
                        opts.crawl = false;
                        i += 1;
                        continue;
                    }
                    "--strict-anchors" => {
                        strict_anchors = true;
                        i += 1;
                        continue;
                    }
                    other => die(format!("unknown option {other}\n{USAGE}")),
                }
                i += 2;
            }
            let out = out.unwrap_or_else(|| dir.join("dist").join("site"));
            match crate::export::export(&dir, &out, &opts) {
                Ok(r) => {
                    for l in &r.skipped {
                        eprintln!("[gay-server] left alone (has a query): {l}");
                    }
                    for (from, path, why) in &r.broken {
                        let at = if from.is_empty() { "export-paths".to_string() } else { from.clone() };
                        eprintln!("[gay-server] broken: {path} (linked from {at}): {why}");
                    }
                    for (from, path, name) in &r.missing_anchors {
                        eprintln!("[gay-server] missing anchor: {path}#{name} (linked from {from}): the page has no id {name:?}");
                    }
                    eprintln!("[gay-server] {} pages and {} static files in {}", r.pages.len(), r.copied, out.display());
                    if !r.broken.is_empty() {
                        eprintln!("[gay-server] {} broken link(s)", r.broken.len());
                    }
                    if !r.missing_anchors.is_empty() {
                        eprintln!("[gay-server] {} missing anchor(s){}", r.missing_anchors.len(), if strict_anchors { "" } else { " (warnings; --strict-anchors fails on them)" });
                    }
                    if !r.broken.is_empty() || (strict_anchors && !r.missing_anchors.is_empty()) {
                        exit(1);
                    }
                }
                Err(e) => {
                    eprintln!("{e}");
                    exit(1)
                }
            }
        }
        "routes" => {
            let app = crate::wasm::read_app(&dir).unwrap_or_else(|e| {
                eprintln!("{e}");
                exit(1)
            });
            let iso = Isolate::load(&app).unwrap_or_else(|e| {
                eprintln!("{e}");
                exit(1)
            });
            for r in iso.rows() {
                let mw = if r.middleware.is_empty() { String::new() } else { format!("  [{}]", r.middleware.join(" ")) };
                let options: Vec<String> = [r.upload.any_body.then(|| "upload: true".into()), r.upload.max_mb.map(|n| format!("upload-mb: {n}"))].into_iter().flatten().collect();
                let up = if options.is_empty() { String::new() } else { format!("  {{{}}}", options.join(", ")) };
                let behind = r.behind.map(|n| format!("  (never reached: row {n} takes its requests)")).unwrap_or_default();
                println!("{:<7} {:<30} {}{mw}{up}{behind}", r.method, r.path, r.handler);
            }
        }
        _ => die(USAGE),
    }
}
