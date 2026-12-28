//! `cargo xtask check [--full [--crate-tests] [--part PARTS]]`: everything before a push or a merge (the
//! usage in main.rs). CI runs it on every pull request and push to main
//! (.github/workflows/ci.yml), and with --full nightly and before a release (then with
//! --crate-tests too), its parts side by side (.github/workflows/full-check.yml, crate::parts).

use crate::parts::{self, Part};
use crate::steps::{Log, Steps, cmd};
use crate::util::{cores, files_ending, has, is_executable, npm_root, output, subdirs, succeeds, which};
use crate::{parse_guard, server, temp_files};
use std::fs;
use std::path::Path;
use std::process::Command;

struct Options {
    full: bool,
    /// With --full: each crate's tests on its own, not only its build (crate_alone).
    crate_tests: bool,
    /// With --full: only the steps of these parts (all of them without --part).
    parts: Vec<Part>,
}

fn options(args: &[String]) -> Result<Options, String> {
    let mut o = Options { full: false, crate_tests: false, parts: Vec::new() };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--full" => o.full = true,
            "--crate-tests" => o.crate_tests = true,
            "--part" => o.parts = parts::read(it.next().ok_or("check: --part needs a part's name")?)?,
            other => return Err(format!("check: unknown argument: {other} (cargo xtask help)")),
        }
    }
    if o.crate_tests && !o.full {
        return Err("check: --crate-tests goes with --full".into());
    }
    if !o.parts.is_empty() && !o.full {
        return Err("check: --part goes with --full".into());
    }
    if o.parts.is_empty() {
        o.parts = parts::ALL.to_vec();
    }
    Ok(o)
}

pub fn run(args: &[String]) -> Result<bool, String> {
    let o = options(args)?;
    let mut s = Steps::new(&o.parts).map_err(|e| format!("making {}: {e}", crate::steps::LOGS))?;

    // --- File sizes: a second, so it runs first.
    s.run("file-sizes", xtask(&["file-sizes"]));
    s.run("paths", xtask(&["paths"]));
    // changelog.d/'s entries are named and written so the release can put them in CHANGELOG.md.
    s.step("changelog", |log| crate::changelog_d::check(&mut |t| log.line(t)));

    // --- Build
    s.run("build", cmd(&["cargo", "build", "--release"]));
    if s.takes("build") && !is_executable(Path::new("target/release/gay")) {
        // Nothing after this can run without the engine.
        println!("no binary, stopping");
        s.summary();
        return Ok(false);
    }

    // The steps of the rust, fuzz and web parts that run gay-server each need it: its own
    // cargo call, as in server-apps, so gay's features stay its own.
    if o.full {
        s.run("build-server", cmd(&["cargo", "build", "--release", "--quiet", "-p", "gay-server"]));
    }

    // --- Rust tests. With --full they build in the `checked` profile (Cargo.toml): release
    // speed with debug_assert! and overflow checks on (its own build in target/checked/).
    let profile: &[&str] = if o.full { &["--profile", "checked"] } else { &["--release"] };
    // Every package in the workspace in one cargo call: one build with all their features
    // together, so the engine's tests also run with gay-server's json-order (#714): tests must
    // not lean on key order. ysc with its `cli` feature, as its tests always have, and the
    // engine with the video plugin (off by default), so its drawn frames are tested too.
    // They get a temporary folder of their own, and the step after them fails when they
    // leave files there.
    if s.takes("rust-tests") {
        let temp = temp_files::start().map_err(|e| format!("making a temporary folder: {e}"))?;
        s.run(
            "rust-tests",
            with(cmd(&["cargo", "test"]), profile)
                .args(["--workspace", "--features", "gay-ys/cli,gay-engine/video", "--no-fail-fast"])
                .env("TMPDIR", &temp),
        );
        s.step("temp-files", |log| temp_files::check(&temp, log));
    }
    // With --full, each crate once more on its own, so a crate that leans on a feature or a
    // dependency only another crate turns on is caught: its tests built (crate-check), or with
    // --crate-tests built and run again (about 20 minutes on a runner, for releases).
    if o.crate_tests {
        s.step("crate-tests", |log| crate_alone(log, &["test"], profile, &o.parts));
    } else if o.full {
        s.step("crate-check", |log| crate_alone(log, &["check", "--tests"], profile, &o.parts));
    }

    s.step("server-apps", server::apps);
    // The engine's relay checks against examples/server/relay.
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

    // The WebAssembly plugins kept in git are what their Rust source builds, and its tests pass.
    if has("rustup") {
        s.run("wasm-plugins", cmd(&["scripts/wasm-plugins.sh", "--check"]));
    } else {
        s.skip("wasm-plugins", "no rustup, which gets the Rust version they are built with");
    }

    // The comments' links and markup, private items' too: a link to what isn't there, or a
    // <name> outside backticks, which rustdoc reads as HTML. The release profile, so build
    // scripts and macros come from the build above.
    s.run(
        "docs",
        cmd(&["cargo", "doc", "--release", "--workspace", "--no-deps", "--document-private-items"])
            .args(["--features", "gay-ys/cli,gay-engine/video"])
            .env("RUSTDOCFLAGS", "-D warnings"),
    );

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
    // The browser JS's types (web/jsconfig.json: the `// @ts-check` files), in seconds:
    // catches a field that hides a method, a misspelt property, a wrong argument.
    if has("tsc") {
        s.run("web-types", cmd(&["tsc", "-p", "web/jsconfig.json"]));
    } else {
        s.skip("web-types", "no tsc (npm install -g typescript@7)");
    }
    // Chrome compiles the sample games' shaders (seconds): it refuses WGSL that naga, and so
    // the desktop, takes. Without Playwright the script itself prints the skip.
    if has("node") {
        s.run("web-shaders", with(cmd(&["env"]), &[&format!("NODE_PATH={}", npm_root()), "node", "web/shaders.e2e.mjs"]));
    } else {
        s.skip("web-shaders", "no node");
    }

    // The browser's wasm packages within their gzipped sizes (scripts/wasm-sizes.txt).
    if Path::new("web/engine/pkg/gay_engine_web_bg.wasm").exists() {
        s.run("wasm-sizes", xtask(&["wasm-sizes"]));
    } else {
        s.skip("wasm-sizes", "no web/engine/pkg (scripts/build-web.sh)");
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

    // The games' and the editor's tests ran in rust-tests (gay's all_game_tests_pass).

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

/// `cargo ACTION -p NAME` for each crate in crates/ on its own: those of the halves in PARTS.
fn crate_alone(log: &mut Log, action: &[&str], profile: &[&str], parts: &[Part]) -> bool {
    let mut failed = Vec::new();
    for dir in subdirs("crates") {
        let Ok(toml) = fs::read_to_string(dir.join("Cargo.toml")) else { continue };
        let Some(name) = package_name(&toml) else { continue };
        if !parts.contains(&parts::half(&name)) {
            continue;
        }
        log.line(&format!("== {name}"));
        let mut c = with(with(cmd(&["cargo"]), action), profile);
        c.args(["-p", &name]);
        if name == "gay-ys" {
            c.args(["--features", "cli"]);
        }
        if !log.run_timed(&name, &mut c) {
            failed.push(name);
        }
    }
    // Name the crates that failed last: the log's tail is the last crate, which may have passed.
    for name in &failed {
        log.line(&format!("FAIL cargo {} -p {name}", action.join(" ")));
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

/// The steps only --full runs last: fuzzing, proofs, Miri, the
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

    // A hub trying a new version of a signed world beside the old one, with saves on disk:
    // the version floor moves only on confirm, one rollback (about 10 s, under Xvfb).
    if has("xvfb-run") {
        s.run("world-trial", cmd(&["scripts/world-trial-test.sh"]));
    } else {
        s.skip("world-trial", "needs xvfb-run");
    }

    // An agent and a person play a game in a window through gay mcp, and on a linked device
    // (about 15 s, under Xvfb).
    if has("xvfb-run") && has("xdotool") {
        s.run("mcp-remote", cmd(&["scripts/mcp-remote-test.py"]));
    } else {
        s.skip("mcp-remote", "needs xvfb-run and xdotool");
    }

    browser_e2e_ys(s);
    browser_e2e(s);
}

/// The browser e2e tests written in YS (web/*.e2e.ys, with web/browser.ys): `gay script` drives
/// Chrome with chromedriver. Without one the script itself prints the skip.
fn browser_e2e_ys(s: &mut Steps) {
    let script = |file: &str| cmd(&["target/release/gay", "script", file]);
    // The audio buses' effects and ducking on Chrome's Web Audio, rendered offline: only
    // web/audio-bus.js, so it needs no wasm build.
    s.run("web-audio-bus", script("web/audio-bus.e2e.ys"));
    if !Path::new("web/engine/pkg/gay_engine_web_bg.wasm").is_file() {
        return s.skip("web-e2e-ys", "no web/engine/pkg (scripts/build-web.sh)");
    }
    // A game's other windows: frames on the page and popups (web/desk.js).
    s.run("web-desk", script("web/desk.e2e.ys"));
    // The pages without WebGPU and WebGL2 say so; with them, wgpu draws.
    s.run("web-no-renderer", script("web/no-renderer.e2e.ys"));
    // ysc's stack and memory limits hold in Chrome.
    s.run("web-limits", script("web/limits.e2e.ys"));
    // The http effect through fetch, against the leaderboard app on gay-server.
    s.run("web-http", script("web/http.e2e.ys"));
    // The secret effect: sealed in page storage, the key in IndexedDB.
    s.run("web-secrets", script("web/secrets.e2e.ys"));
}

/// The browser e2e tests in JavaScript (web/*.e2e.mjs) in Playwright's Chromium.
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
    if !Path::new("web/engine/pkg/gay_engine_web_bg.wasm").is_file() {
        return s.skip("web-e2e", "no web/engine/pkg (scripts/build-web.sh)");
    }
    s.run("web-e2e", node(&["web/input.e2e.mjs"]));
    // play.html (the game on the game core, web/core-game.js) against ?core=0 (engine.js's own game flow):
    // the same state and the same frame after the same events.
    s.run("web-core", node(&["web/core.e2e.mjs"]));
    // An agent plays games on a page (`gay mcp --listen`, docs/mcp.md), on both kinds of page.
    s.run("web-mcp", node(&["web/mcp.e2e.mjs"]));
    s.run("web-mcp-old", node(&["web/mcp.e2e.mjs", "old"]));
    // A cartridge loaded with http "as" "pack" in cartshell (a shelf on port 8765).
    s.run("web-cart", node(&["web/cart.e2e.mjs"]));
    s.run("web-cart-old", node(&["web/cart.e2e.mjs", "old"]));
    // The wgpu renderer on WebGPU against WebGL2, every game, pixels read back.
    s.run("web-render", node(&["web/render.e2e.mjs"]));
    // The studio (web/edit.html): the Games dialog, copies and zips.
    s.run("web-edit", node(&["web/edit.e2e.mjs"]));
    s.run("web-edit-old", node(&["web/edit.e2e.mjs", "old"]));
    // The sketch (web/sketch.html): Live, Run and a shared link.
    s.run("web-sketch", node(&["web/sketch.e2e.mjs"]));
    s.run("web-sketch-old", node(&["web/sketch.e2e.mjs", "old"]));
    // Hosted games: files in memory, the time limit and game-relative folders.
    s.run("web-host", node(&["web/host.e2e.mjs"]));
    // The same on play.html?core=0: the hosting and the hosted game on engine.js's own game flow.
    s.run("web-host-old", node(&["web/host.e2e.mjs", "old"]));
    // Game packages downloaded in the page and hosted from memory (a server on port 8766).
    s.run("web-game-pack", node(&["web/game-pack.e2e.mjs"]));
    s.run("web-game-pack-old", node(&["web/game-pack.e2e.mjs", "old"]));
    // A kept game package updated by Range requests, and the whole download where the server ignores Range.
    s.run("web-game-pack-delta", node(&["web/game-pack-delta.e2e.mjs"]));
    // A game in a launcher's sandboxed frame: no storage of its own, saves over the port, the allow list.
    s.run("web-frame", node(&["web/frame.e2e.mjs"]));
    // Games in windows (launch): the frame under the page's strip, input.games, hostile port messages (a server on port 8767).
    s.run("web-launch", node(&["web/launch.e2e.mjs"]));
    // Two pages meet in a relay's lobby and play (the hand-over from the lobby).
    s.run("web-lobby", node(&["web/lobby.e2e.mjs"]));
    s.run("web-lobby-old", node(&["web/lobby.e2e.mjs", "old"]));
    // Open seats (#485): a desktop player alone, browsers dropping in and out; spectators.
    if !has("Xvfb") || !has("xdotool") || !has("import") {
        s.skip("web-open-seats", "no Xvfb, xdotool or ImageMagick import");
    } else {
        s.run("web-open-seats", node(&["web/open-seats.e2e.mjs"]));
        s.run("web-open-seats-rollback", node(&["web/open-seats.e2e.mjs", "--netcode", "rollback"]));
        // The same on play.html?core=0: the browser players' game is engine.js's own flow.
        s.run("web-open-seats-old", node(&["web/open-seats.e2e.mjs", "--core", "0"]));
        s.run("web-open-seats-rollback-old", node(&["web/open-seats.e2e.mjs", "--netcode", "rollback", "--core", "0"]));
        s.run("web-watch", node(&["web/watch.e2e.mjs"]));
        s.run("web-watch-lockstep", node(&["web/watch.e2e.mjs", "--netcode", "lockstep"]));
        s.run("web-watch-old", node(&["web/watch.e2e.mjs", "--core", "0"]));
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
        // The same two with the browser on engine.js's own game flow (web/physics).
        s.run("net-physics-old", with(node(&match_), &["lockstep", "--core", "0"]));
        s.run("net-rollback-old", with(node(&match_), &["rollback", "--lag", "80", "--jitter", "30", "--core", "0"]));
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
        let o = options(&args(&["--full", "--crate-tests"])).unwrap();
        assert!(o.full && o.crate_tests);
        assert!(!options(&args(&["--full"])).unwrap().crate_tests);
        assert!(options(&args(&["--crate-tests"])).is_err());
        assert_eq!(options(&args(&["--full"])).unwrap().parts, parts::ALL);
        assert_eq!(options(&args(&["--full", "--part", "rust"])).unwrap().parts, [Part::Rust]);
        assert!(options(&args(&["--part", "rust"])).is_err());
        assert!(options(&args(&["--full", "--part"])).is_err());
        assert!(options(&args(&["--nope"])).is_err());
    }
}
