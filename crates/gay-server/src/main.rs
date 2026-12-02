//! gay-server: run a YS app that answers HTTP (docs/server.md).
//!
//!   gay-server dev <app> [--port N] [--host ADDR] [--isolates N] [--db FILE] [--tls CERT KEY] [--metrics ADDR] [--quiet]
//!   gay-server run <app> (the same options)
//!   gay-server test <app> [NAME] [--db]
//!   gay-server routes <app>
//!   gay-server build <app> --target workers [--out DIR] [--wasm FILE]
//!   gay-server --version

use gay_server::isolate::{App, Isolate};
use gay_server::server::{start, Options};
use std::path::PathBuf;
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
  gay-server test <app> [NAME] [--db]       run <app>/test/*.yaml (--db: storage and crypto asks for real)
  gay-server routes <app>                                                  print the route table
  gay-server build <app> --target workers [--out DIR] [--wasm FILE]        a Cloudflare Worker (in <app>/dist)
  gay-server --version";

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("{msg}");
    exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("");
    if cmd == "--version" || cmd == "-V" {
        println!("gay-server {} ({})", env!("CARGO_PKG_VERSION"), ysc_host::version());
        return;
    }
    if matches!(cmd, "" | "-h" | "--help" | "help") {
        println!("{USAGE}");
        return;
    }
    let Some(dir) = args.get(1).filter(|a| !a.starts_with("--")).map(PathBuf::from) else { die(USAGE) };
    let rest = &args[2..];
    match cmd {
        "dev" | "run" => {
            let mut opts = Options { dev: cmd == "dev", ..Options::default() };
            let mut i = 0;
            while i < rest.len() {
                let val = || rest.get(i + 1).cloned().unwrap_or_else(|| die(format!("{} wants a value", rest[i])));
                match rest[i].as_str() {
                    "--port" => opts.port = Some(val().parse().unwrap_or_else(|_| die("--port wants a number"))),
                    "--host" => opts.host = Some(val()),
                    "--db" => opts.db = Some(PathBuf::from(val())),
                    "--metrics" => opts.metrics = Some(val()),
                    "--tls" => {
                        let key = rest.get(i + 2).cloned().unwrap_or_else(|| die("--tls wants two files: CERT KEY"));
                        opts.tls = Some((PathBuf::from(val()), PathBuf::from(key)));
                        i += 3;
                        continue;
                    }
                    "--isolates" => opts.isolates = Some(val().parse().unwrap_or_else(|_| die("--isolates wants a number"))),
                    "--quiet" => {
                        opts.quiet = true;
                        i += 1;
                        continue;
                    }
                    other => die(format!("unknown option {other}\n{USAGE}")),
                }
                i += 2;
            }
            let running = start(&dir, opts).unwrap_or_else(|e| {
                eprintln!("{e}");
                exit(1)
            });
            let scheme = if running.https { "https" } else { "http" };
            eprintln!("[gay-server] {} on {scheme}://{}", dir.display(), running.addr);
            running.wait();
        }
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
            let (mut target, mut out, mut wasm) = (None, dir.join("dist"), gay_server::workers::Wasm::Build);
            let mut i = 0;
            while i < rest.len() {
                let val = || rest.get(i + 1).cloned().unwrap_or_else(|| die(format!("{} wants a value", rest[i])));
                match rest[i].as_str() {
                    "--target" => target = Some(val()),
                    "--out" => out = PathBuf::from(val()),
                    "--wasm" => wasm = gay_server::workers::Wasm::File(PathBuf::from(val())),
                    other => die(format!("unknown option {other}\n{USAGE}")),
                }
                i += 2;
            }
            if target.as_deref() != Some("workers") {
                die("build wants --target workers (the only target so far)");
            }
            if let Err(e) = gay_server::workers::build(&dir, &out, wasm) {
                eprintln!("{e}");
                exit(1)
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
                println!("{:<7} {:<30} {}{mw}", r.method, r.path, r.handler);
            }
        }
        _ => die(USAGE),
    }
}
