//! `gay test <dir> --coverage`: which of the game's functions the tests call. Each test file runs
//! on a game with a mark at the start of every function (gay_ys_host::probe). What the game's
//! load calls (`init` and a first `view`) doesn't count.

use gay_core::game::Game;
use gay_ys_host::probe::{take_functions, take_reached};
use std::collections::BTreeMap;

/// The functions of main.ys and src/*.ys (not of plugins, which have tests of their own): the
/// line of each by (file, name), and whether a test called it. `config` is left out: it is read
/// when the game loads, and tests have no reason to call it.
#[derive(Default)]
pub struct Called(BTreeMap<(String, String), (i64, bool)>);

impl Called {
    /// Add what GAME, loaded with `Plan::MarkFunctions`, ran since its load.
    pub fn collect(&mut self, game: &Game) {
        let reached = take_reached();
        for (i, f) in take_functions().into_iter().enumerate() {
            let Some((file, line)) = game.source_place(i64::from(f.line)) else { continue };
            if file.starts_with("plugins/") {
                continue;
            }
            // The last definition of a name counts, as it does in the game.
            let e = self.0.entry((file.to_string(), f.name)).or_default();
            e.0 = line;
            e.1 |= reached.binary_search(&i).is_ok();
        }
    }

    /// How many of the functions were called, and the others by file.
    pub fn report(&self) -> String {
        let all = self.0.len();
        let mut missed: Vec<(&str, i64, &str)> =
            self.0.iter().filter(|(_, (_, called))| !called).map(|((file, name), (line, _))| (file.as_str(), *line, name.as_str())).collect();
        missed.sort_unstable();
        let hit = all - missed.len();
        let percent = (hit * 100).checked_div(all).unwrap_or(100);
        let mut out = format!("coverage: the tests call {hit} of {all} functions ({percent}%)\n");
        if !missed.is_empty() {
            out.push_str("not called:\n");
        }
        for (file, line, name) in missed {
            out.push_str(&format!("  {file}:{line}: {name}\n"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_what_the_tests_dont_call() {
        let dir = std::env::temp_dir().join(format!("gay-coverage-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        write("main.ys", "!ys-0\ndefn config(): hash-map()\ndefn init(env): hash-map()\ndefn update(s in): step(s)\ndefn view(s): vector()\n");
        write("src/a.ys", "!ys-0\ndefn step(s): assoc(s 'n' mapv(\\(twice(_)) [1 2]))\ndefn twice(n): n * 2\ndefn lost(n): n\n");
        write("tests/a.ys", "!ys-0\ns =: test-step(hash-map() {})\n=>: check(expect(\"n\" s.n [2 4]))\n");
        let mut called = Called::default();
        let r = crate::testrun::run_file_counting(&dir, &dir.join("tests/a.ys"), 60_000.0, Some(&mut called)).unwrap();
        assert_eq!(r.failures, Vec::<String>::new());
        assert_eq!(
            called.report(),
            "coverage: the tests call 3 of 6 functions (50%)\nnot called:\n  main.ys:3: init\n  main.ys:5: view\n  src/a.ys:4: lost\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
