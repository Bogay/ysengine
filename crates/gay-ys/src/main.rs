//! ysc command line: run Clojure programs (the Clojure YS compiles to) the
//! way the engine runs a game, for hashing runs and benchmarks.
//!
//!   ysc run A.clj B.clj ... [--env env.json] [--inputs inputs.jsonl]
//!                           [--hashes OUT] [--outs OUT] [--every N] [--bench] [--quiet]
//!   ysc eval A.clj B.clj ...
//!
//! `run` loads the files in order, defines `engine-env` from env.json and
//! calls `engine-start` with it (as the engine does), then `engine-tick`
//! for each line of inputs. It writes one line per tick (or every N ticks):
//! `TICK STATE-HASH OUT-HASH`, hashes of the canonical text of the state
//! and of the tick's `{fx view}` (see `gay_ys::value::canon`); line 0 has the
//! state after init. `--outs` writes each tick's canonical `{fx view}` text,
//! one line per tick. `--bench` skips hashing and times the ticks as the
//! engine would run them (JSON out).
//!
//! `eval` loads the files in order and prints the last value as JSON
//! (test files end with `check(...)`, a list of failures).
#![allow(clippy::disallowed_methods, reason = "a developer tool reading files it is pointed at, not outside input")]

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::time::Instant;
use gay_ys::{Runtime, sha, value};

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("{msg}");
    std::process::exit(1);
}

fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| die(format!("{p}: {e}")))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: gay-ys run FILE.clj... [--env env.json] [--inputs inputs.jsonl] [--hashes OUT] [--every N] [--bench] [--quiet]\n       gay-ys eval FILE.clj...";
    let Some(cmd) = args.first() else { die(usage) };
    let mut files = Vec::new();
    let mut opts = std::collections::HashMap::new();
    let mut flags = std::collections::HashSet::new();
    let mut i = 1;
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "--bench" | "--quiet" => {
                flags.insert(a.clone());
            }
            _ if a.starts_with("--") => {
                let v = args
                    .get(i + 1)
                    .unwrap_or_else(|| die(format!("{a} needs a value")));
                opts.insert(a.clone(), v.clone());
                i += 1;
            }
            _ => files.push(a.clone()),
        }
        i += 1;
    }
    let mut rt = Runtime::new();
    let t0 = Instant::now();
    let mut last = value::Value::Nil;
    for f in &files {
        let name = std::path::Path::new(f)
            .file_name()
            .map_or(f.clone(), |n| n.to_string_lossy().to_string());
        match rt.load_named(&name, &read(f)) {
            Ok(v) => last = v,
            Err(e) if cmd == "unbound" => eprintln!("{f}: {}", e.message),
            Err(e) => die(format!("{f}: {e}")),
        }
    }
    let t_load = t0.elapsed();
    match cmd.as_str() {
        "eval" => println!("{}", value::to_json(&last)),
        "unbound" => println!("{}", rt.unbound().join("\n")),
        "run" => run(&mut rt, &opts, &flags, t_load.as_secs_f64() * 1000.0),
        _ => die(usage),
    }
}

fn run(
    rt: &mut Runtime,
    opts: &std::collections::HashMap<String, String>,
    flags: &std::collections::HashSet<String>,
    load_ms: f64,
) {
    let quiet = flags.contains("--quiet");
    let bench = flags.contains("--bench");
    let every: usize = opts
        .get("--every")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .max(1);
    let env: serde_json::Value = opts
        .get("--env")
        .map(|p| serde_json::from_str(&read(p)).unwrap_or_else(|e| die(format!("{p}: {e}"))))
        .unwrap_or(serde_json::json!({"seed": 1}));
    let inputs: Vec<serde_json::Value> = opts
        .get("--inputs")
        .map(|p| {
            read(p)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| serde_json::from_str(l).unwrap_or_else(|e| die(format!("{p}: {e}"))))
                .collect()
        })
        .unwrap_or_default();
    let print_log = |rt: &mut Runtime| {
        for l in rt.take_log() {
            if !quiet {
                eprintln!("[log] {l}");
            }
        }
    };

    if let Err(e) = rt.start(&env) {
        die(format!("engine-start: {e}"));
    }
    print_log(rt);
    let mut hashes = vec![format!(
        "0 {}",
        sha(&rt.state_canon().unwrap_or_else(|e| die(e)))
    )];
    let mut times = Vec::new();
    let mut outs = Vec::new();
    for (i, inp) in inputs.iter().enumerate() {
        let t = Instant::now();
        if bench {
            let out = rt
                .tick(inp)
                .unwrap_or_else(|e| die(format!("tick {}: {e}", i + 1)));
            let _text = out.to_string();
            times.push(t.elapsed().as_secs_f64() * 1000.0);
            continue;
        }
        let (_, out) = rt
            .tick_canon(inp)
            .unwrap_or_else(|e| die(format!("tick {}: {e}", i + 1)));
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        if std::env::var("DUMP_TICK").ok() == Some((i + 1).to_string()) {
            println!("{out}");
        }
        if (i + 1) % every == 0 {
            let state = rt.state_canon().unwrap_or_else(|e| die(e));
            hashes.push(format!("{} {} {}", i + 1, sha(&state), sha(&out)));
            outs.push(out);
        }
        print_log(rt);
    }
    if let Some(p) = opts.get("--outs") {
        std::fs::write(p, outs.join("\n") + "\n").unwrap_or_else(|e| die(format!("{p}: {e}")));
    }
    if let Some(p) = opts.get("--hashes") {
        std::fs::write(p, hashes.join("\n") + "\n").unwrap_or_else(|e| die(format!("{p}: {e}")));
    } else if !bench {
        for h in &hashes {
            println!("{h}");
        }
    }
    times.sort_by(|a, b| a.total_cmp(b));
    let med = times.get(times.len() / 2).copied().unwrap_or(0.0);
    let p90 = times.get(times.len() * 9 / 10).copied().unwrap_or(0.0);
    eprintln!(
        "gay-ys: load {load_ms:.1} ms ({} forms); {} ticks, median {med:.3} ms, p90 {p90:.3} ms",
        rt.forms,
        times.len()
    );
}
