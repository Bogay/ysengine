//! Write every kind's seeds into a corpus folder, one subfolder per fuzz
//! target: `cargo run -p gay-fuzz-cases --example seed -- fuzz/corpus`
//! (`cargo xtask fuzz` does it before the first run). With target names after
//! the folder, only those. It also lists the targets: `--list`.
//!
//! Run from the repo root, it adds two more kinds of seed: the reader gets the
//! Clojure the front end makes of the repo's YS, and front and eval get the small
//! YS cases of the front end's golden tests.

use gay_fuzz_cases::{seed_inputs, InputKind};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--list") {
        for k in InputKind::ALL {
            println!("{}", k.name());
        }
        return;
    }
    let Some(dir) = args.first() else {
        eprintln!("usage: seed CORPUS_DIR [TARGET...] | --list");
        std::process::exit(2);
    };
    let only = &args[1..];
    let wanted = |name: &str| only.is_empty() || only.iter().any(|t| t == name);
    let dir = Path::new(dir);
    for k in InputKind::ALL {
        if !wanted(k.name()) {
            continue;
        }
        let out = dir.join(k.name());
        std::fs::create_dir_all(&out).unwrap();
        let seeds = seed_inputs(*k);
        for (name, bytes) in &seeds {
            std::fs::write(out.join(name), bytes).unwrap();
        }
        println!("{:<14} {} seeds", k.name(), seeds.len());
    }
    if wanted("reader") {
        // Deep YS nests deeply: a big stack, as the engine gives the front end.
        let out = dir.join("reader");
        let n = std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(move || compiled_ys(&out))
            .unwrap()
            .join()
            .unwrap();
        println!("{:<14} +{n} from the repo's YS", "reader");
    }
    for t in ["front", "eval"] {
        if wanted(t) {
            println!("{t:<14} +{} golden cases", golden(&dir.join(t)));
        }
    }
}

/// The YS files of the games, the prelude, the editor and the front end's tests.
fn repo_ys() -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut add = |dir: &Path| {
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut found: Vec<PathBuf> =
                rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "ys")).collect();
            found.sort();
            files.extend(found);
        }
    };
    let mut games: Vec<PathBuf> =
        std::fs::read_dir("examples/games").map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).collect()).unwrap_or_default();
    games.sort();
    for g in &games {
        add(g);
        add(&g.join("src"));
    }
    for d in ["crates/gay-core/prelude", "editor/src", "src", "crates/gay-ys-front/tests"] {
        add(Path::new(d));
    }
    files
}

fn compiled_ys(out: &Path) -> usize {
    std::fs::create_dir_all(out).unwrap();
    let mut n = 0;
    for path in repo_ys() {
        let Ok(src) = std::fs::read_to_string(&path) else { continue };
        if let Ok(code) = gay_ys_front::compile(&src) {
            let name = path.to_string_lossy().replace(['/', '\\'], "_");
            std::fs::write(out.join(format!("{name}.clj")), code).unwrap();
            n += 1;
        }
    }
    n
}

/// The `src` of each case in the front end's golden test files.
fn golden(out: &Path) -> usize {
    std::fs::create_dir_all(out).unwrap();
    let mut n = 0;
    for g in ["crates/gay-ys-front/tests/upstream.json", "crates/gay-ys-front/tests/compile.json"] {
        let Ok(text) = std::fs::read_to_string(g) else { continue };
        // The repo's own test files, not outside input.
        let Ok(data) = gay_formats::load::trusted_json(&text) else { continue };
        let items: Vec<&serde_json::Value> = match &data {
            serde_json::Value::Array(a) => a.iter().collect(),
            serde_json::Value::Object(m) => m.values().collect(),
            _ => Vec::new(),
        };
        for it in items {
            let src = ["ys", "src", "input"].iter().find_map(|k| it.get(k).and_then(|v| v.as_str()));
            if let Some(src) = src {
                let hash = Sha256::digest(src.as_bytes());
                let name: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
                std::fs::write(out.join(format!("golden-{name}")), src).unwrap();
                n += 1;
            }
        }
    }
    n
}
