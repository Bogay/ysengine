//! The gay-server steps of `cargo xtask check` (docs/server.md).

use crate::steps::{Log, cmd};
use crate::util::{has, npm_root, subdirs};
use std::path::{Path, PathBuf};

/// Every gay-server app with a test/ folder: each examples/server/*/ and the website
/// (storage and crypto asks for real), the built-in plugins' test apps, the fake GitHub
/// and the asks test app.
fn app_tests() -> Vec<PathBuf> {
    let mut tests = Vec::new();
    tests.extend(subdirs("examples/server").into_iter().map(|d| d.join("test")));
    tests.push(PathBuf::from("website/test"));
    tests.extend(subdirs("plugins").into_iter().map(|d| d.join("test-app/test")));
    tests.push(PathBuf::from("plugins/auth/fake-github/test"));
    tests.push(PathBuf::from("crates/gay-server/tests/asks-app/test"));
    tests.retain(|t| t.is_dir());
    tests
}

/// The apps' tests on both targets, the website's export (every link between the docs),
/// and the e2e scripts against a running gay-server: the leaderboard's 42 HTTP checks, the
/// cloud-saves flows, channels over real streams, signing in with the fake GitHub (also in
/// a browser: level-hub, github-sign-in), a package registry with gay pkg, a cartridge
/// shelf, the YS relay, the website's docs search on its wasm module, and every kind of ask as a Cloudflare Worker (with wrangler on PATH or in WRANGLER).
pub fn apps(log: &mut Log) -> bool {
    if !log.run(&mut cmd(&["cargo", "build", "--release", "--quiet", "-p", "gay-server"])) {
        return false;
    }
    let mut ok = true;
    for t in app_tests() {
        let app = t.parent().unwrap_or(Path::new("."));
        log.line(&format!("== {}", app.display()));
        ok &= log.run(cmd(&["target/release/gay-server", "test"]).arg(app).arg("--db"));
    }
    log.line("== website: export");
    ok &= log.run_quiet(&mut cmd(&["target/release/gay-server", "export", "website", "--out", "out/website"]));
    if has("node") {
        let server = "target/release/gay-server";
        let e2e: &[(&str, &[(&str, &str)])] = &[
            ("tests/server/server-leaderboard.e2e.mjs", &[("GAY_SERVER", server)]),
            ("tests/server/cloud-saves.e2e.mjs", &[("GAY_SERVER", server)]),
            ("tests/server/live-board.e2e.mjs", &[("GAY_SERVER", server)]),
            ("plugins/auth/e2e.mjs", &[]),
            ("tests/server/level-hub.e2e.mjs", &[("NODE_PATH", npm_root())]),
            ("tests/server/github-sign-in.e2e.mjs", &[("NODE_PATH", npm_root())]),
            ("tests/server/registry.e2e.mjs", &[]),
            ("tests/server/cart-shelf.e2e.mjs", &[]),
            ("tests/server/docs-search.e2e.mjs", &[]),
            ("crates/gay-server/workers/e2e.mjs", &[]),
            ("crates/gay-server/tests/actors-e2e.mjs", &[]),
            ("tests/server/relay.e2e.mjs", &[("GAY_SERVER", server)]),
        ];
        for (script, env) in e2e {
            log.line(&format!("== {script}"));
            ok &= log.run(cmd(&["node", script]).envs(env.iter().copied()));
        }
    }
    ok
}

/// The leaderboard built with `gay-server build --target workers` under `wrangler dev`
/// (WRANGLER, set by the caller), checked by the same e2e script.
pub fn leaderboard_workers(log: &mut Log) -> bool {
    log.run_quiet(&mut cmd(&[
        "target/release/gay-server",
        "build",
        "examples/server/server-leaderboard",
        "--target",
        "workers",
        "--out",
        "out/leaderboard-worker",
    ])) && log.run(
        cmd(&["node", "tests/server/server-leaderboard.e2e.mjs"]).env("LEADERBOARD_DIR", "out/leaderboard-worker"),
    )
}
