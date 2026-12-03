//! Write every kind's seeds into a corpus folder, one subfolder per fuzz
//! target: `cargo run -p gay-fuzz-cases --example seed -- fuzz/corpus`
//! (scripts/fuzz.sh does it before the first run). With target names after
//! the folder, only those. It also lists the targets: `--list`.

use gay_fuzz_cases::{seed_inputs, InputKind};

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
    for k in InputKind::ALL {
        if !only.is_empty() && !only.iter().any(|t| t == k.name()) {
            continue;
        }
        let out = std::path::Path::new(dir).join(k.name());
        std::fs::create_dir_all(&out).unwrap();
        let seeds = seed_inputs(*k);
        for (name, bytes) in &seeds {
            std::fs::write(out.join(name), bytes).unwrap();
        }
        println!("{:<14} {} seeds", k.name(), seeds.len());
    }
}
