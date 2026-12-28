//! The parts of `cargo xtask check --full`, for `--part`: CI runs them side by side, a job
//! each (.github/workflows/full-check.yml), and together they are the whole check. Every
//! step belongs to a part here ([`parts_of`]); one nobody placed goes with `web`, so a new
//! step can't be left out of all of them.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The whole workspace's Rust tests, the lints and the proofs.
    Rust,
    /// Fuzzing, the gay-server apps and the game core for wasm32.
    Fuzz,
    /// The browser's and everything else.
    Web,
    /// Each crate on its own, in two halves ([`half`]).
    Crates1,
    Crates2,
}

pub const ALL: [Part; 5] = [Part::Rust, Part::Fuzz, Part::Web, Part::Crates1, Part::Crates2];

impl Part {
    pub fn name(self) -> &'static str {
        match self {
            Part::Rust => "rust",
            Part::Fuzz => "fuzz",
            Part::Web => "web",
            Part::Crates1 => "crates-1",
            Part::Crates2 => "crates-2",
        }
    }
}

/// The parts a `--part` list names (`rust` or `crates-1,crates-2`).
pub fn read(list: &str) -> Result<Vec<Part>, String> {
    list.split(',')
        .map(|n| {
            ALL.into_iter().find(|p| p.name() == n).ok_or_else(|| {
                let names: Vec<&str> = ALL.iter().map(|p| p.name()).collect();
                format!("check: no part {n:?} (one or more of {}, with commas)", names.join(", "))
            })
        })
        .collect()
}

/// The parts that run the step NAME.
pub fn parts_of(name: &str) -> &'static [Part] {
    match name {
        // Built by the parts whose steps run target/release/gay and gay-server.
        "build" | "build-server" => &[Part::Rust, Part::Fuzz, Part::Web],
        // Reads the logs of the part's own steps.
        "skips" => &ALL,
        "crate-tests" | "crate-check" => &[Part::Crates1, Part::Crates2],
        "rust-tests" | "temp-files" | "docs" | "relay-conformance" | "clippy" | "parse-guard" | "ysc-clippy" | "kani" | "miri" => &[Part::Rust],
        "fuzz" | "server-apps" | "leaderboard-workers" | "core-wasm" | "wasm-plugins" => &[Part::Fuzz],
        _ => &[Part::Web],
    }
}

/// The crates of the second half: the ones whose tests take longest beside the rest, so the
/// halves take about as long. A new crate goes in the first half.
const SECOND_HALF: &[&str] = &["gay-engine", "gay-devtools", "gay-mcp", "gay-packages", "gay-desktop"];

/// The half that has the package NAME.
pub fn half(name: &str) -> Part {
    if SECOND_HALF.contains(&name) { Part::Crates2 } else { Part::Crates1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_list_of_parts() {
        assert_eq!(read("rust"), Ok(vec![Part::Rust]));
        assert_eq!(read("crates-1,crates-2"), Ok(vec![Part::Crates1, Part::Crates2]));
        assert!(read("").is_err());
        assert!(read("rust,nope").unwrap_err().contains("nope"));
    }

    /// Every step check.rs names runs in some part, and only the shared ones in several.
    #[test]
    fn every_step_is_in_one_part() {
        let source = include_str!("check.rs");
        let mut names = Vec::new();
        for call in ["s.run(", "s.step(", "s.skip("] {
            for after in source.split(call).skip(1) {
                let name = after.trim_start().strip_prefix('"').and_then(|r| r.split('"').next());
                names.push(name.expect("a step's name is written out in check.rs"));
            }
        }
        assert!(names.len() > 50, "found only {names:?}");
        for n in names {
            let shared = ["build", "build-server", "skips", "crate-tests", "crate-check"].contains(&n);
            assert_eq!(parts_of(n).len() > 1, shared, "{n}");
        }
    }

    /// The workflow's jobs name every part once, with and without --crate-tests.
    #[test]
    fn the_workflow_runs_every_part() {
        let yaml = include_str!("../../../.github/workflows/full-check.yml");
        let line = yaml.lines().find(|l| l.trim_start().starts_with("part: ${{")).expect("the matrix's part line");
        let lists: Vec<&str> = line.split('\'').filter(|s| s.starts_with('[')).collect();
        assert_eq!(lists.len(), 2, "{line}");
        for list in lists {
            let mut parts: Vec<Part> = Vec::new();
            for job in list.trim_matches(['[', ']']).split('"').filter(|s| !s.trim_matches([',', ' ']).is_empty()) {
                parts.extend(read(job).unwrap());
            }
            assert_eq!(parts.len(), ALL.len(), "{list}");
            assert!(ALL.iter().all(|p| parts.contains(p)), "{list}");
        }
    }

    #[test]
    fn the_second_half_names_real_crates() {
        let names: Vec<String> = std::fs::read_dir("..")
            .unwrap()
            .filter_map(|e| std::fs::read_to_string(e.ok()?.path().join("Cargo.toml")).ok())
            .collect();
        for c in SECOND_HALF {
            assert!(names.iter().any(|t| t.contains(&format!("name = \"{c}\""))), "{c}");
        }
    }
}
