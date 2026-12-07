//! gay-server: run a YS app that answers HTTP (docs/server.md).
//!
//!   gay-server dev <app> [--port N] [--host ADDR] [--isolates N] [--db FILE] [--tls CERT KEY] [--metrics ADDR] [--test-scheduled] [--fetch-also HOST] [--quiet]
//!   gay-server run <app> (the same options)
//!   gay-server test <app> [NAME] [--db]
//!   gay-server routes <app>
//!   gay-server export <app> [--out DIR] [--no-crawl] [--db FILE]
//!   gay-server build <app> [--out FILE]
//!   gay-server build <app> --target workers [--out DIR] [--wasm FILE]
//!   gay-server --version

use gay_server::isolate::{App, Isolate};
use gay_server::server::{start, Options};
use std::path::{Path, PathBuf};
use std::process::exit;

// Counts allocations for each isolate's memory limit (app.yaml limits.memory-mb).
#[global_allocator]
static GLOBAL: ysc::mem::Counting<std::alloc::System> = ysc::mem::Counting(std::alloc::System);

const USAGE: &str = "usage:
  gay-server dev <app> [options]       reload on save, errors in replies
  gay-server run <app> [options]       production: SIGHUP reloads, SIGTERM drains then stops
      --port N  --host ADDR  --isolates N  --db FILE  --quiet
      --tls CERT KEY                   HTTPS with these PEM files (or app.yaml tls)
      --metrics ADDR                   Prometheus metrics at http://ADDR/metrics (or app.yaml metrics)
      --test-scheduled                 GET /__scheduled?cron=.. runs scheduled(event) now (always on in dev)
      --fetch-also HOST                the app may fetch HOST too (a fake provider on localhost; repeatable)
  gay-server test <app> [NAME] [--db]       run <app>/test/*.yaml (--db: storage and crypto asks for real)
  gay-server lint <app>... [-D|-W|-A RULE] [--strict] [--json]          check the app's YS without running it
  gay-server routes <app>                                                  print the route table
  gay-server export <app> [--out DIR] [--no-crawl] [--db FILE]   the app as a static site (in <app>/dist/site)
  gay-server build <app> [--out FILE]  one file to deploy: this binary with the app inside (<app>/dist/<name>)
  gay-server build <app> --target workers [--out DIR] [--wasm FILE]   a Cloudflare Worker (in <app>/dist)
  gay-server --version";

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
            "--tls" => {
                let key = rest.get(i + 2).cloned().unwrap_or_else(|| die("--tls wants two files: CERT KEY"));
                opts.tls = Some((PathBuf::from(val()), PathBuf::from(key)));
                i += 3;
                continue;
            }
            "--isolates" => opts.isolates = Some(val().parse().unwrap_or_else(|_| die("--isolates wants a number"))),
            "--test-scheduled" => {
                opts.test_scheduled = true;
                i += 1;
                continue;
            }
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
    eprintln!("[gay-server] {label} on {scheme}://{}", running.addr);
    running.wait();
}

/// A binary `gay-server build` made, with an app inside: run it.
fn bundled(bundle: &gay_server::load::ServerBundle, args: &[String]) {
    if matches!(args.first().map(String::as_str), Some("-h" | "--help")) {
        println!("usage: {} [--port N] [--host ADDR] [--isolates N] [--db FILE] [--tls CERT KEY] [--metrics ADDR] [--test-scheduled] [--quiet]\n\
                  an app built with gay-server {}; its database is app.yaml db, from the working directory",
                 std::env::args().next().unwrap_or_default(), env!("CARGO_PKG_VERSION"));
        return;
    }
    if matches!(args.first().map(String::as_str), Some("-V" | "--version")) {
        println!("gay-server {} ({})", env!("CARGO_PKG_VERSION"), ysc_host::version());
        return;
    }
    let dir = gay_server::bundle::unpack(bundle).unwrap_or_else(|e| {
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
        opts.db = Some(std::env::current_dir().unwrap_or_default().join(db));
    }
    let name = std::env::current_exe().ok().and_then(|e| e.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    serve(&dir, &name, opts)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Ok(exe) = std::env::current_exe() {
        match gay_server::bundle::inside(&exe) {
            Ok(Some((bundle, _))) => return bundled(&bundle, &args),
            Ok(None) => {}
            Err(e) => die(e),
        }
    }
    let cmd = args.first().map(String::as_str).unwrap_or("");
    if cmd == "--version" || cmd == "-V" {
        println!("gay-server {} ({})", env!("CARGO_PKG_VERSION"), ysc_host::version());
        return;
    }
    if matches!(cmd, "" | "-h" | "--help" | "help") {
        println!("{USAGE}");
        return;
    }
    if cmd == "lint" {
        exit(gay_server::lint::run(&args[1..]));
    }
    let Some(dir) = args.get(1).filter(|a| !a.starts_with("--")).map(PathBuf::from) else { die(USAGE) };
    let rest = &args[2..];
    match cmd {
        "dev" | "run" => serve(&dir, &dir.display().to_string(), options(cmd == "dev", rest)),
        "test" => {
            let db = rest.iter().any(|a| a == "--db");
            let filter = rest.iter().find(|a| !a.starts_with("--")).map(String::as_str);
            match gay_server::testrun::run(&dir, filter, db) {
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
            let (mut target, mut out, mut wasm) = (None, None, gay_server::workers::Wasm::Build);
            let mut i = 0;
            while i < rest.len() {
                let val = || rest.get(i + 1).cloned().unwrap_or_else(|| die(format!("{} wants a value", rest[i])));
                match rest[i].as_str() {
                    "--target" => target = Some(val()),
                    "--out" => out = Some(PathBuf::from(val())),
                    "--wasm" => wasm = gay_server::workers::Wasm::File(PathBuf::from(val())),
                    other => die(format!("unknown option {other}\n{USAGE}")),
                }
                i += 2;
            }
            let r = match target.as_deref() {
                None | Some("exe") => {
                    let out = out.unwrap_or_else(|| dir.join("dist").join(gay_server::workers::worker_name(&dir)));
                    gay_server::bundle::build(&dir, &out)
                }
                Some("workers") => gay_server::workers::build(&dir, &out.unwrap_or_else(|| dir.join("dist")), wasm),
                Some(t) => die(format!("build --target wants exe (one file, the default) or workers, not {t}")),
            };
            if let Err(e) = r {
                eprintln!("{e}");
                exit(1)
            }
        }
        "export" => {
            let mut opts = gay_server::export::Options { crawl: true, db: None };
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
                    other => die(format!("unknown option {other}\n{USAGE}")),
                }
                i += 2;
            }
            let out = out.unwrap_or_else(|| dir.join("dist").join("site"));
            match gay_server::export::export(&dir, &out, &opts) {
                Ok(r) => {
                    for l in &r.skipped {
                        eprintln!("[gay-server] left alone (has a query): {l}");
                    }
                    for (from, path, why) in &r.broken {
                        let at = if from.is_empty() { "export-paths".to_string() } else { from.clone() };
                        eprintln!("[gay-server] broken: {path} (linked from {at}): {why}");
                    }
                    eprintln!("[gay-server] {} pages and {} static files in {}", r.pages.len(), r.copied, out.display());
                    if !r.broken.is_empty() {
                        eprintln!("[gay-server] {} broken link(s)", r.broken.len());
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
            let app = App::read(&dir).unwrap_or_else(|e| {
                eprintln!("{e}");
                exit(1)
            });
            let iso = Isolate::load(&app).unwrap_or_else(|e| {
                eprintln!("{e}");
                exit(1)
            });
            for r in iso.rows() {
                let mw = if r.middleware.is_empty() { String::new() } else { format!("  [{}]", r.middleware.join(" ")) };
                let up = if r.upload { "  {upload: true}" } else { "" };
                println!("{:<7} {:<30} {}{mw}{up}", r.method, r.path, r.handler);
            }
        }
        _ => die(USAGE),
    }
}
