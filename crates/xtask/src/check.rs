//! `cargo xtask check [--full] [--base REF]`: everything before a push or a merge (the
//! usage in main.rs). CI runs it on every pull request and push to main, and with --full
//! nightly (.github/workflows/ci.yml); the release workflow runs --full first.

use crate::steps::{Log, Steps, cmd};
use crate::util::{cores, files_ending, has, is_executable, npm_root, output, subdirs, succeeds, which};
use crate::{parse_guard, server};
use std::fs;
use std::path::Path;
use std::process::Command;

struct Options {
    full: bool,
    base: String,
}

fn options(args: &[String]) -> Result<Options, String> {
    let mut o = Options { full: false, base: "origin/main".into() };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--full" => o.full = true,
            "--base" => o.base = it.next().ok_or("--base needs a REF")?.clone(),
            other => return Err(format!("check: unknown argument: {other} (cargo xtask help)")),
        }
    }
    Ok(o)
}

pub fn run(args: &[String]) -> Result<bool, String> {
    let o = options(args)?;
    let mut s = Steps::new().map_err(|e| format!("making {}: {e}", crate::steps::LOGS))?;

    // --- File sizes: a second, so it runs first.
    s.run("file-sizes", xtask(&["file-sizes"]));

    // --- Build
    s.run("build", cmd(&["cargo", "build", "--release"]));
    if !is_executable(Path::new("target/release/gay")) {
        // Nothing after this can run without the engine.
        println!("no binary, stopping");
        s.summary();
        return Ok(false);
    }

    // --- Rust tests. With --full they build in the `checked` profile (Cargo.toml): release
    // speed with debug_assert! and overflow checks on (its own build in target/checked/).
    let profile: &[&str] = if o.full { &["--profile", "checked"] } else { &["--release"] };
    // Every package in the workspace in one cargo call: one build with all their features
    // together, so the engine's tests also run with gay-server's json-order (#714): tests must
    // not lean on key order. ysc with its `cli` feature, as its tests always have, and the
    // engine with the video plugin (off by default), so its drawn frames are tested too.
    s.run(
        "rust-tests",
        with(cmd(&["cargo", "test"]), profile).args(["--workspace", "--features", "gay-ys/cli,gay-engine/video", "--no-fail-fast"]),
    );
    // With --full, each crate once more on its own, so no crate's features leak into another's
    // build (about 10 minutes of building).
    if o.full {
        s.step("crate-tests", |log| crate_tests(log, profile));
    }

    s.step("server-apps", server::apps);
    // The engine's relay checks against examples/server/relay (server-apps built gay-server).
    s.step("relay-conformance", |log| server::relay_conformance(log, profile));

    // The game core (crates/gay-core/src/game/ and the modules it needs) builds for the browser (web-unify G1).
    let wasm32 = output("rustup", &["target", "list", "--installed"])
        .is_some_and(|t| t.lines().any(|l| l.trim() == "wasm32-unknown-unknown"));
    if wasm32 {
        s.run(
            "core-wasm",
            cmd(&["cargo", "check", "-p", "gay-core", "--target", "wasm32-unknown-unknown"]),
        );
    } else {
        s.skip("core-wasm", "no wasm32 target (rustup target add wasm32-unknown-unknown)");
    }

    if o.full {
        s.run("clippy", cmd(&["cargo", "clippy", "--release", "--quiet"]));
        s.step("parse-guard", parse_guard::run);
        s.run(
            "ysc-clippy",
            cmd(&["cargo", "clippy", "--release", "--quiet", "-p", "gay-ys", "--features", "cli", "--", "-D", "warnings"]),
        );
    }

    // --- Web unit tests
    if has("node") {
        s.step("web-unit", |log| {
            let mut ok = true;
            for t in files_ending("web", ".test.mjs") {
                log.line(&format!("== {}", t.display()));
                ok &= log.run(Command::new("node").arg(&t));
            }
            ok
        });
    } else {
        s.skip("web-unit", "no node");
    }

    // --- The leaderboard built for Workers, under `wrangler dev` (WRANGLER=path or PATH)
    if o.full {
        let wrangler = std::env::var_os("WRANGLER").filter(|w| !w.is_empty()).or_else(|| which("wrangler").map(Into::into));
        match wrangler {
            _ if !has("node") => s.skip("leaderboard-workers", "no node"),
            Some(w) => {
                // SAFETY: single-threaded here; the e2e script and wrangler read it.
                unsafe { std::env::set_var("WRANGLER", w) };
                s.step("leaderboard-workers", server::leaderboard_workers);
            }
            None => s.skip("leaderboard-workers", "no wrangler (WRANGLER=path)"),
        }
    }

    // --- Game and editor tests (gay test)
    let suites = suites(&o);
    if suites.is_empty() {
        s.skip("game-tests", "no changed game has tests");
    } else {
        println!("game tests: {}", suites.join(" "));
        s.step("game-tests", |log| game_tests(log, &suites));
    }

    // Built-in plugins (plugins/<name>/): their tests in a throwaway game, and vendored
    // copies in examples/games/*/plugins/ must match. Quick, so always all of them.
    if !subdirs("plugins").is_empty() {
        s.run("package-tests", cmd(&["scripts/test-packages.sh"]));
    }

    if o.full {
        full_only(&mut s);
    }

    // Every SKIP line the steps' logs hold, in out/check/skips.tsv; under CI, one that
    // scripts/ci-skips.txt doesn't list fails (crate::skips).
    s.step("skips", crate::skips::report);

    s.summary();
    Ok(s.failures.is_empty())
}

/// This program again with ARGS (its output then goes to the step's log).
fn xtask(args: &[&str]) -> Command {
    let mut c = Command::new(std::env::current_exe().unwrap_or_else(|_| "target/debug/xtask".into()));
    c.args(args);
    c
}

fn with(mut c: Command, args: &[&str]) -> Command {
    c.args(args);
    c
}

/// Each crate in crates/ on its own.
fn crate_tests(log: &mut Log, profile: &[&str]) -> bool {
    let mut failed = Vec::new();
    for dir in subdirs("crates") {
        let Ok(toml) = fs::read_to_string(dir.join("Cargo.toml")) else { continue };
        let Some(name) = package_name(&toml) else { continue };
        log.line(&format!("== {name}"));
        let mut c = with(cmd(&["cargo", "test"]), profile);
        c.args(["-p", &name]);
        if name == "gay-ys" {
            c.args(["--features", "cli"]);
        }
        if !log.run(&mut c) {
            failed.push(name);
        }
    }
    // Name the crates that failed last: the log's tail is the last crate, which may have passed.
    for name in &failed {
        log.line(&format!("FAIL cargo test -p {name}"));
    }
    failed.is_empty()
}

/// The first `name = "..."` line of a Cargo.toml.
fn package_name(toml: &str) -> Option<String> {
    toml.lines().find_map(|l| {
        let rest = l.strip_prefix("name")?.trim_start().strip_prefix('=')?.trim();
        Some(rest.strip_prefix('"')?.strip_suffix('"')?.to_string())
    })
}

/// Which game folders to test: all with --full. Otherwise only the games changed since the
/// base, or all of them when the engine side (src/, editor/, sketch/, the build) changed.
fn suites(o: &Options) -> Vec<String> {
    let all = || -> Vec<String> {
        let mut dirs: Vec<String> =
            subdirs("examples/games").iter().filter(|d| d.join("tests").is_dir()).map(|d| crate::util::slash(d)).collect();
        for d in ["editor", "sketch"] {
            if Path::new(d).join("tests").is_dir() {
                dirs.push(d.into());
            }
        }
        dirs
    };
    if o.full {
        return all();
    }
    if !succeeds("git", &["rev-parse", "--verify", "-q", &o.base]) {
        println!("note: no {} to compare with: testing every game", o.base);
        return all();
    }
    let mut changed: Vec<String> = Vec::new();
    for args in [
        &["diff", "--name-only", &format!("{}...HEAD", o.base)][..],
        &["diff", "--name-only", "HEAD"],
        &["ls-files", "--others", "--exclude-standard"],
    ] {
        let args: Vec<&str> = args.iter().map(|a| a.as_ref()).collect();
        changed.extend(output("git", &args).unwrap_or_default().lines().map(String::from));
    }
    let engine = ["crates/", "build/", "editor/", "sketch/", "Cargo."];
    if changed.iter().any(|f| engine.iter().any(|p| f.starts_with(p))) {
        return all();
    }
    let mut games: Vec<String> = changed
        .iter()
        .filter_map(|f| {
            let rest = f.strip_prefix("examples/games/")?;
            Some(format!("examples/games/{}", rest.split('/').next()?))
        })
        .filter(|d| Path::new(d).join("tests").is_dir())
        .collect();
    games.sort();
    games.dedup();
    games
}

/// The suites side by side (they are independent processes), one per core, each with the
/// default time limit; each one's
/// output in out/check/test-<folder>.log, and a failing one's FAIL and error lines in the
/// step's log.
fn game_tests(log: &mut Log, suites: &[String]) -> bool {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failures = std::sync::Mutex::new(Vec::<(usize, String)>::new());
    std::thread::scope(|scope| {
        for _ in 0..cores().min(suites.len()) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(suite) = suites.get(i) else { break };
                    let path = Steps::log_path(&format!("test-{}", suite.replace('/', "-")));
                    let (ok, timed_out) = match Log::open(&path) {
                        Ok(mut l) => (l.run(cmd(&["./target/release/gay", "test", suite])), l.timed_out),
                        Err(_) => (false, false),
                    };
                    if !ok {
                        let text = fs::read_to_string(&path).unwrap_or_default();
                        let mut msg = format!("FAIL {suite}");
                        if timed_out {
                            msg.push_str(" (timed out)");
                        }
                        for l in text.lines().filter(|l| l.contains("FAIL") || l.contains("rror")).take(20) {
                            msg.push('\n');
                            msg.push_str(l);
                        }
                        failures.lock().unwrap().push((i, msg));
                    }
                }
            });
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    for (_, msg) in &failures {
        log.line(msg);
    }
    log.timed_out |= failures.iter().any(|(_, m)| m.lines().next().is_some_and(|l| l.ends_with("(timed out)")));
    failures.is_empty()
}

/// The steps only --full runs after the game tests: fuzzing, proofs, Miri, the
/// keychain and the browser e2e tests.
fn full_only(s: &mut Steps) {
    // Every kind of outside input (crates/gay-formats/src/load.rs InputKind) for FUZZ_SECS (30) s, a target per
    // core at a time. A crash is saved in fuzz/regressions/<target>/ (fuzz/README.md).
    if !crate::fuzz::available() {
        s.skip("fuzz", "needs nightly and cargo-fuzz (cargo xtask fuzz installs them)");
    } else {
        let secs = std::env::var("FUZZ_SECS").unwrap_or_else(|_| "30".into());
        s.run("fuzz", xtask(&["fuzz", "--all", &secs, "--jobs", &cores().to_string()]));
    }

    // Kani proofs and Miri on ysc's unsafe code (about a minute each; `just kani` and
    // `just miri` install the tools).
    if succeeds("cargo", &["kani", "--version"]) {
        s.run("kani", cmd(&["cargo", "kani", "-p", "gay-ys", "--lib", "--output-format", "terse"]));
    } else {
        s.skip("kani", "needs Kani (just kani installs it)");
    }
    if succeeds("rustup", &["run", "nightly", "cargo", "miri", "--version"]) {
        s.run("miri", cmd(&["cargo", "+nightly", "miri", "test", "-p", "gay-ys", "--test", "miri"]));
    } else {
        s.skip("miri", "needs nightly with miri (just miri installs it)");
    }
    // The secret effect's keychain on a real Secret Service (gnome-keyring in a private
    // D-Bus session): no bus, locked, unlocked (about 30 s).
    if has("gnome-keyring-daemon") && has("secret-tool") {
        s.run("keychain", cmd(&["scripts/keychain-test.sh"]));
    } else {
        s.skip("keychain", "needs gnome-keyring and libsecret-tools");
    }

    browser_e2e(s);
}

/// The browser e2e tests (web/*.e2e.mjs) in Playwright's Chromium.
fn browser_e2e(s: &mut Steps) {
    let playwright = Command::new("node")
        .args(["-e", "require('playwright')"])
        .env("NODE_PATH", npm_root())
        .output()
        .is_ok_and(|o| o.status.success());
    if !playwright {
        return s.skip("web-e2e", "no Playwright");
    }
    let node = |args: &[&str]| {
        let mut c = cmd(&["node"]);
        c.args(args).env("NODE_PATH", npm_root());
        c
    };
    // The audio buses' effects and ducking on Chromium's Web Audio, rendered offline: only
    // web/audio-bus.js, so it needs no wasm build.
    s.run("web-audio-bus", node(&["web/audio-bus.e2e.mjs"]));
    if !Path::new("web/engine/pkg/gay_engine_web_bg.wasm").is_file() {
        return s.skip("web-e2e", "no web/engine/pkg (scripts/build-web.sh)");
    }
    s.run("web-e2e", node(&["web/input.e2e.mjs"]));
    // A game's other windows: frames on the page and popups (web/desk.js).
    s.run("web-desk", node(&["web/desk.e2e.mjs"]));
    // The pages without WebGPU and WebGL2 say so; with them, wgpu draws.
    s.run("web-no-renderer", node(&["web/no-renderer.e2e.mjs"]));
    // ysc's stack and memory limits hold in Chromium.
    s.run("web-limits", node(&["web/limits.e2e.mjs"]));
    // The http effect through fetch, against the mock leaderboard (port 8787).
    s.run("web-http", node(&["web/http.e2e.mjs"]));
    // A cartridge loaded with http "as" "pack" in cartshell (a shelf on port 8765).
    s.run("web-cart", node(&["web/cart.e2e.mjs"]));
    // The secret effect: sealed in page storage, the key in IndexedDB (port 8787).
    s.run("web-secrets", node(&["web/secrets.e2e.mjs"]));
    // The wgpu renderer on WebGPU against WebGL2, every game, pixels read back.
    s.run("web-render", node(&["web/render.e2e.mjs"]));
    // The studio (web/edit.html): the Games dialog, copies and zips.
    s.run("web-edit", node(&["web/edit.e2e.mjs"]));
    // The sketch (web/sketch.html): Live, Run and a shared link.
    s.run("web-sketch", node(&["web/sketch.e2e.mjs"]));
    // The classic studio (web/index.html): game list, edits kept in the page and sent to the running game.
    s.run("web-studio", node(&["web/studio.e2e.mjs"]));
    // Hosted games: files in memory, the time limit and game-relative folders.
    s.run("web-host", node(&["web/host.e2e.mjs"]));
    // Game packages downloaded in the page and hosted from memory (a server on port 8766).
    s.run("web-game-pack", node(&["web/game-pack.e2e.mjs"]));
    // Two pages meet in a relay's lobby and play (the hand-over from the lobby).
    s.run("web-lobby", node(&["web/lobby.e2e.mjs"]));
    // Open seats (#485): a desktop player alone, browsers dropping in and out; spectators.
    if !has("Xvfb") || !has("xdotool") || !has("import") {
        s.skip("web-open-seats", "no Xvfb, xdotool or ImageMagick import");
    } else {
        s.run("web-open-seats", node(&["web/open-seats.e2e.mjs"]));
        s.run("web-open-seats-rollback", node(&["web/open-seats.e2e.mjs", "--netcode", "rollback"]));
        s.run("web-watch", node(&["web/watch.e2e.mjs"]));
        s.run("web-watch-lockstep", node(&["web/watch.e2e.mjs", "--netcode", "lockstep"]));
    }
    // A short mixed desktop/browser physics match (scripts/net-physics.sh runs the long
    // ones, every combination).
    if !Path::new("web/physics/pkg").is_dir() {
        s.skip("net-physics", "no web/physics/pkg (scripts/build-web.sh physics)");
    } else if !has("Xvfb") || !has("xdotool") {
        s.skip("net-physics", "no Xvfb or xdotool");
    } else {
        let match_ = ["web/net-physics.e2e.mjs", "--game", "tumble", "--peers", "db", "--ticks", "1200", "--netcode"];
        // Lockstep, desktop and browser in one room.
        s.run("net-physics", with(node(&match_), &["lockstep"]));
        // Rollback (tumble's own) under relay lag: in sync on every settled tick, and they
        // did roll back.
        s.run("net-rollback", with(node(&match_), &["rollback", "--lag", "80", "--jitter", "30"]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_package_name() {
        assert_eq!(package_name("[package]\nname = \"gay-ys\"\nversion = \"1\"\n").as_deref(), Some("gay-ys"));
        assert_eq!(package_name("[package]\nname=\"x\"\n").as_deref(), Some("x"));
        assert_eq!(package_name("[workspace]\n"), None);
    }

    #[test]
    fn reads_options() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let o = options(&args(&["--full", "--base", "HEAD~1"])).unwrap();
        assert!(o.full);
        assert_eq!(o.base, "HEAD~1");
        assert!(options(&args(&["--base"])).is_err());
        assert!(options(&args(&["--nope"])).is_err());
    }
}
