//! gay-server: run a YS app that answers HTTP (docs/server.md).
//!
//!   gay-server dev <app> [--port N] [--host ADDR] [--isolates N] [--db FILE] [--quiet]
//!   gay-server run <app> [--port N] [--host ADDR] [--isolates N] [--db FILE] [--quiet]
//!   gay-server test <app> [NAME] [--db]
//!   gay-server routes <app>
//!   gay-server build <app> --target workers [--out DIR] [--wasm FILE]
//!   gay-server --version

use gay_server::isolate::{App, Isolate};
use gay_server::server::{start, Options};
use std::path::PathBuf;
use std::process::exit;

const USAGE: &str = "usage:
  gay-server dev <app> [--port N] [--host ADDR] [--isolates N] [--db FILE] [--quiet]   reload on save, errors in replies
  gay-server run <app> [--port N] [--host ADDR] [--isolates N] [--db FILE] [--quiet]   production (SIGHUP reloads)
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
            eprintln!("[gay-server] {} on http://{}", dir.display(), running.addr);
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
