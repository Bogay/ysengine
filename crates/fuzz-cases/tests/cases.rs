//! Every kind of outside input has a fuzz target, seeds, and passes its case
//! on the seeds and on every crash saved in fuzz/regressions/<target>/.
//! These run on stable with `cargo test -p gay-fuzz-cases`.

use gay_fuzz_cases::{InputKind, run, seed_inputs, seeds};
use std::path::Path;

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// The cases run ysc, which wants a big native stack (as the engine gives it).
fn on_big_thread(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn every_kind_has_a_fuzz_target() {
    let manifest = std::fs::read_to_string(root().join("fuzz/Cargo.toml")).unwrap();
    let mut missing = Vec::new();
    for k in InputKind::ALL {
        let name = k.name();
        let bin = format!("name = \"{name}\"\npath = \"fuzz_targets/{name}.rs\"");
        if !manifest.contains(&bin)
            || !root()
                .join(format!("fuzz/fuzz_targets/{name}.rs"))
                .is_file()
        {
            missing.push(name);
        }
    }
    assert!(
        missing.is_empty(),
        "no target in fuzz/Cargo.toml and fuzz/fuzz_targets/ for {missing:?}"
    );
}

#[test]
fn every_target_runs_its_own_kind() {
    for k in InputKind::ALL {
        let path = root().join(format!("fuzz/fuzz_targets/{}.rs", k.name()));
        let Ok(src) = std::fs::read_to_string(&path) else {
            continue;
        };
        assert!(
            src.contains(&format!("InputKind::{k:?}")),
            "{} doesn't run InputKind::{k:?}",
            path.display()
        );
    }
}

#[test]
fn every_kind_has_seeds() {
    let empty: Vec<_> = InputKind::ALL
        .iter()
        .filter(|k| seeds(**k).is_empty())
        .map(|k| k.name())
        .collect();
    assert!(
        empty.is_empty(),
        "no seeds for {empty:?} (add some to fuzz/seeds/<target>/)"
    );
}

#[test]
fn the_seeds_pass() {
    on_big_thread(|| {
        let mut failed = Vec::new();
        for k in InputKind::ALL {
            // A handful of each: the long runs are scripts/fuzz.sh's job.
            for (name, bytes) in seed_inputs(*k).into_iter().take(12) {
                match std::panic::catch_unwind(|| run(*k, &bytes)) {
                    Ok(Ok(())) => {}
                    Ok(Err(f)) => failed.push(format!("{} {name}: {f}", k.name())),
                    Err(_) => failed.push(format!("{} {name}: panicked", k.name())),
                }
            }
        }
        assert!(
            failed.is_empty(),
            "seeds that fail their case:\n{}",
            failed.join("\n")
        );
    });
}

/// Crashes the fuzzer found, kept once fixed (fuzz/README.md): each must now
/// pass its case.
#[test]
fn the_saved_crashes_stay_fixed() {
    on_big_thread(|| {
        let mut failed = Vec::new();
        for k in InputKind::ALL {
            let dir = root().join("fuzz/regressions").join(k.name());
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in entries.filter_map(|e| e.ok()) {
                let bytes = std::fs::read(e.path()).unwrap();
                match std::panic::catch_unwind(|| run(*k, &bytes)) {
                    Ok(Ok(())) => {}
                    Ok(Err(f)) => failed.push(format!("{}: {f}", e.path().display())),
                    Err(_) => failed.push(format!("{}: panicked", e.path().display())),
                }
            }
        }
        assert!(
            failed.is_empty(),
            "saved crashes that fail again:\n{}",
            failed.join("\n")
        );
    });
}
