//! The repo's own tasks, run with `cargo xtask TASK` (an alias in .cargo/config.toml) or
//! through the justfile (`just check`). Only the standard library, so it builds in a few
//! seconds; it runs cargo, node and the other tools as child processes.
//!
//! ```text
//!   cargo xtask check [--full [--crate-tests] [--part PARTS]]   build, tests, lints; logs in out/check/
//!   cargo xtask file-sizes [--update]         no code file over its line limit
//!   cargo xtask paths                         the files that comments and docs name are there
//!   cargo xtask comments [--update]           comments are short and don't excuse the code
//!   cargo xtask stale-comments [BASE]         the comments a change may have left behind
//!   cargo xtask pr-size [BASE]                how many lines of code a branch gives to read
//!   cargo xtask wasm-sizes                    the browser's wasm packages within their gzipped sizes
//!   cargo xtask release VERSION [options]     prepare a release commit (never tags or pushes)
//!   cargo xtask release-rebase                remake release/vX.Y.Z on main (CHANGELOG sorted out)
//!   cargo xtask fuzz [TARGET [SECS] | --all [SECS] ...]   cargo-fuzz on every kind of outside input
//!   cargo xtask mutants [--since WHEN | --base REF] [--weekly] [--engine N]   cargo-mutants report
//! ```

mod changelog_d;
mod check;
mod comments;
mod file_sizes;
mod wasm_sizes;
mod fuzz;
mod items;
mod licences;
mod mutants;
mod parse_guard;
mod parts;
mod paths;
mod pr_size;
mod release;
mod release_edits;
mod release_rebase;
mod server;
mod skips;
mod stale_comments;
mod steps;
mod temp_files;
mod util;

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "\
cargo xtask TASK [ARGS]  (or just check, just file-sizes, just release, just fuzz, just mutants)

  check [--full [--crate-tests] [--part PARTS]]
      Check the repo before a push or a merge: build, run the tests, and print one
      summary line per step; exits 1 if any step failed. Without --full: the build,
      Rust tests (every game's, the editor's and the sketch's tests among them),
      the Rust documentation without warnings, gay-server apps and web unit tests. --full runs the Rust tests with debug
      assertions on (the `checked` profile) and adds each crate's tests built on its
      own (with --crate-tests also run again, as releases do), clippy, the parse guard, 30 s of fuzzing per input kind (FUZZ_SECS), Kani, Miri,
      the keychain, the browser e2e tests and a short desktop + browser physics
      match. Steps and tests that need something missing (node, Playwright, wrangler,
      nightly, a GPU adapter, web/engine/pkg) are reported as `skip`, not as a failure;
      under CI (GAY_CI set) a skip fails unless scripts/ci-skips.txt lists it. The last
      step lists every skip in out/check/skips.tsv. A failed step doesn't stop the run
      (only a failed build does): the end lists every failed step. Each command has a
      time limit (15 min, more for the builds and slow steps; CHECK_LIMIT_SCALE=2
      doubles them all): one past it is stopped with its child processes and its step
      fails as timed out. --part runs only some of --full's steps: one or more of rust,
      fuzz, web, crates-1 and crates-2 (with commas), as CI's jobs do side by side. Logs go to out/check/<step>.log, step times to
      out/check/timings.tsv.

  file-sizes [--update]
      No code file (.rs .ys .js .mjs .py .sh, vendored code aside) over 1500 lines,
      except the ones in scripts/file-sizes.txt, which may not grow past their number.
      A line there is `LINES PATH` (a file waiting to be split: a small fix may raise
      it a few lines, said in the pull request) or `LINES PATH  # why` (an exception
      that reads better whole). --update lowers the numbers to the files' sizes now
      and drops the files back under the limit.

  paths
      Every file or folder that a comment or a doc names is there, written from the
      repo's root or from a folder the text's own file is in. Examples are listed in
      scripts/made-up-paths.txt (`PATH  # why`).

  comments [--update]
      Comments explain the code and don't excuse it (vendored code aside):
      - A comment with TODO, FIXME, XXX, HACK, `hack`, `workaround`, `kludge` or `stopgap`
        names its issue right after the word: TODO(#42), or workaround(owner/repo#42)
        for another project's. In backticks a word is only talked about.
      - Every `#[allow(...)]` and `#[expect(...)]` in Rust has a `reason = \"...\"`, and a
        file has no more `allow`s than its line in scripts/comments.txt says.
      - The comment in front of one Rust function or type is at most 8 lines, or the
        number on its line there.
      --update lowers the numbers to what there is now and drops the lines not needed.

  stale-comments [BASE]
      List the functions and types (Rust, WGSL, JavaScript, Python, YS) whose code
      changed since BASE (default: where this branch left origin/main; uncommitted
      changes count) while the comment in front of them didn't, to read again. It
      only lists: it never fails on what it finds.

  pr-size [BASE]
      How many lines of code there are to read since BASE (default: where this branch
      left origin/main; uncommitted changes to tracked files count): added and changed
      lines, comments included. Not counted, but printed: tests, docs, data and vendored
      code, generated files (.gitattributes), moved and removed lines. Blank lines are
      left out. Over 800 it asks for a split, over 1500 for the reason there is none
      (CONTRIBUTING.md, \"The size of a pull request\"); it never fails on the size.

  licences
      Every crate in every Cargo.lock has a licence that deny.toml allows (needs
      cargo-deny).

  wasm-sizes
      The browser's wasm packages (scripts/build-web.sh) no bigger, gzipped, than
      scripts/wasm-sizes.txt allows; a package that isn't built is not checked.

  release <patch|minor|major|X.Y.Z> [options]
      Prepare a release on the current branch: run the full checks, turn changelog.d/'s
      files (deleting them) and CHANGELOG's Unreleased section into the new version's
      section, bump every version number (every
      Cargo.toml [package] at the engine's version and its Cargo.lock entries,
      the built-in plugins' and editor's
      `engine:`, config keys added since the last release), build the engine and the
      browser REPL bundle, and commit. It never tags or pushes; merging the release
      pull request publishes (.github/workflows/release-publish.yml). File formats
      (crates/gay-formats/src/version.rs) are separate numbers and stay as they are.
        --plan-only     check the version, the CHANGELOG and the tag, then stop
        --dry-run       print the plan and the file diffs, then stop
        --skip-checks   don't build the wasm packages and run check --full first
        --no-build      don't build the engine and out/artifact/ afterwards
        --no-commit     leave the changes in the working tree
        --date DATE     the release date in CHANGELOG (default: today, YYYY-MM-DD)
        --allow-dirty   run on a working tree with uncommitted changes

  release-rebase
      On release/vX.Y.Z, when main has moved on: make its one `Release X.Y.Z` commit
      again on top of main, for a force-push. CHANGELOG.md keeps the release's section
      as it is, and the entries main added since stay under Unreleased (or in
      changelog.d/, which the release commit only deletes its own files from); other
      conflicts are left for you. Publish still tags the commit the checks passed on
      (kept on checked/vX.Y.Z by Release: prepare). It never pushes.

  fuzz [TARGET [SECS]] | --all [SECS] [--jobs N] [TARGET...] | --seed-only | --list
      cargo-fuzz (libFuzzer, nightly) on every kind of outside input: one target per
      InputKind (crates/gay-formats/src/load.rs), each a case in crates/fuzz-cases.
      No arguments: every target 60 s. `front 600`: one target 10 minutes. `--all 30
      --jobs 4`: every target 30 s, 4 at a time; names after it pick targets.
      --seed-only (re)builds fuzz/corpus/; --list prints the targets. A crash's input
      stays in fuzz/artifacts/<target>/, and with --all is copied to
      fuzz/regressions/<target>/ (commit it once fixed: cargo test -p gay-fuzz-cases
      keeps it fixed). Logs in out/fuzz/. Installs nightly and cargo-fuzz when missing.

  mutants [--since WHEN | --base REF] [--weekly] [--engine N] [--jobs N]
      Mutation testing (cargo-mutants) of gay-ys and gay-physics, as a report: the
      lines changed in crates/ since WHEN (a git date, default 24 hours ago) or
      REF, with the crates' own tests. --weekly adds all of gay-physics and one
      twentieth of gay-ys (another each week). --engine N runs up to N mutants the
      crate tests missed again against gay-engine's tests (about 4 minutes each).
      Results in out/mutants/<run>/mutants.out, missed mutants in
      out/mutants/summary.md. Fails only when cargo-mutants can't run. Installs
      cargo-mutants when missing. Nightly in .github/workflows/mutants.yml.
";

fn main() -> ExitCode {
    // The repo root: crates/xtask/../..
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if let Err(e) = std::env::set_current_dir(&root) {
        eprintln!("xtask: can't enter the repo root {}: {e}", root.display());
        return ExitCode::FAILURE;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (task, rest) = match args.split_first() {
        Some((t, rest)) => (t.as_str(), rest),
        None => ("help", &[][..]),
    };
    let result = match task {
        "check" => check::run(rest),
        "file-sizes" => file_sizes::run(rest),
        "paths" => paths::run(),
        "comments" => comments::run(rest),
        "stale-comments" => stale_comments::run(rest),
        "pr-size" => pr_size::run(rest),
        "licences" => licences::run(),
        "wasm-sizes" => wasm_sizes::run(rest),
        "release" => release::run(rest),
        "release-rebase" => release_rebase::run(rest),
        "fuzz" => fuzz::run_task(rest),
        "mutants" => mutants::run_task(rest),
        "help" | "-h" | "--help" => {
            print!("{USAGE}");
            Ok(true)
        }
        other => Err(format!("unknown task: {other} (cargo xtask help)")),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::from(2)
        }
    }
}
