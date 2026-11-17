//! ysc CLI (desktop side of the spike).
//!
//!   ysc run PRELUDE.clj GAME.clj --env env.json --inputs inputs.jsonl [--hashes out.txt] [--every N]
//!
//! Loads the prelude and the game (with the driver), calls engine-start with
//! env, then engine-tick for each line of inputs, and prints one hash of the
//! canonical state per tick (or every N ticks) plus timings.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::time::Instant;
use ysc::{sha, take_log, Runtime};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 || args[1] != "run" {
        eprintln!("usage: ysc run PRELUDE.clj GAME.clj --env env.json --inputs inputs.jsonl [--hashes out] [--every N] [--quiet]");
        std::process::exit(2);
    }
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let quiet = args.iter().any(|a| a == "--quiet");
    let every: usize = opt("--every").and_then(|s| s.parse().ok()).unwrap_or(1);
    let prelude = std::fs::read_to_string(&args[2]).expect("prelude");
    let game = std::fs::read_to_string(&args[3]).expect("game");
    let env: serde_json::Value = opt("--env")
        .map(|p| serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap())
        .unwrap_or(serde_json::json!({"seed": 1}));
    let inputs: Vec<serde_json::Value> = opt("--inputs")
        .map(|p| std::fs::read_to_string(p).unwrap().lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).unwrap()).collect())
        .unwrap_or_default();

    let t0 = Instant::now();
    let mut rt = Runtime::new();
    if let Err(e) = rt.load(&prelude) {
        eprintln!("prelude: {e}");
        std::process::exit(1);
    }
    let t_prelude = t0.elapsed();
    let t1 = Instant::now();
    if let Err(e) = rt.load(&game) {
        eprintln!("game: {e}");
        std::process::exit(1);
    }
    let t_game = t1.elapsed();
    let mut hashes = Vec::new();
    match rt.start(&env) {
        Ok(_) => {}
        Err(e) => {
            eprintln!("engine-start: {e}");
            std::process::exit(1);
        }
    }
    hashes.push(format!("0 {}", sha(&rt.state_canon().unwrap())));
    let mut tick_times = Vec::new();
    let mut run_times: Vec<f64> = Vec::new();
    let mut views = 0usize;
    for (i, inp) in inputs.iter().enumerate() {
        let t = Instant::now();
        if every == 0 {
            // Benchmark: what the engine would do, JSON out.
            let inv = ysc::value::from_json(inp);
            let outv = rt.call("engine-tick", &[inv]).unwrap_or_else(|e| panic!("tick {}: {e}", i + 1));
            run_times.push(t.elapsed().as_secs_f64() * 1000.0);
            let out = ysc::value::to_json(&outv);
            let _text = out.to_string();
            tick_times.push(t.elapsed().as_secs_f64() * 1000.0);
            views += out.get("view").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
            continue;
        }
        let (out, out_canon) = match rt.tick_canon(inp) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("tick {}: {e}", i + 1);
                std::process::exit(1);
            }
        };
        tick_times.push(t.elapsed().as_secs_f64() * 1000.0);
        if std::env::var("DUMP_TICK").ok() == Some((i + 1).to_string()) {
            println!("{out_canon}");
        }
        views += out.get("view").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
        if (i + 1) % every == 0 {
            hashes.push(format!("{} {} {}", i + 1, sha(&rt.state_canon().unwrap()), sha(&out_canon)));
        }
        for l in take_log() {
            if !quiet {
                eprintln!("[log] {l}");
            }
        }
    }
    if let Some(p) = opt("--hashes") {
        std::fs::write(p, hashes.join("\n") + "\n").unwrap();
    } else if !quiet {
        for h in &hashes {
            println!("{h}");
        }
    }
    let mut sorted = tick_times.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let med = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    let p90 = sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0);
    eprintln!(
        "load prelude {:.1} ms ({} forms), game {:.1} ms; {} ticks, median {:.3} ms, p90 {:.3} ms; {} draw commands",
        t_prelude.as_secs_f64() * 1000.0,
        rt.forms,
        t_game.as_secs_f64() * 1000.0,
        tick_times.len(),
        med,
        p90,
        views
    );
    if !run_times.is_empty() {
        run_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        eprintln!("  of which update+view (no JSON): median {:.3} ms", run_times[run_times.len() / 2]);
    }
    if let Some(s) = std::env::args().find(|a| a == "--print-state") {
        let _ = s;
        println!("{}", rt.state_canon().unwrap());
    }
}
