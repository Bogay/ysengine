//! The gay-server steps of `cargo xtask check` (docs/server.md).

use crate::steps::{Log, cmd};
use crate::util::{has, subdirs};
use std::path::{Path, PathBuf};

/// Every gay-server app with a test/ folder: each examples/server/*/ and apps/*/, and the website
/// (storage and crypto asks for real), the built-in plugins' test apps, the fake GitHub
/// and the asks test app.
fn app_tests() -> Vec<PathBuf> {
    let mut tests = Vec::new();
    tests.extend(subdirs("examples/server").into_iter().map(|d| d.join("test")));
    tests.extend(subdirs("apps").into_iter().map(|d| d.join("test")));
    tests.push(PathBuf::from("website/test"));
    tests.extend(subdirs("plugins").into_iter().map(|d| d.join("test-app/test")));
    tests.push(PathBuf::from("plugins/auth/fake-github/test"));
    tests.push(PathBuf::from("crates/gay-server/tests/asks-app/test"));
    tests.retain(|t| t.is_dir());
    tests
}

/// The e2e tests written in YS, run with `gay script` (tests/server/harness.ys is what they share).
const YS_E2E: &[&str] = &[
    "tests/server/server-leaderboard.e2e.ys",
    "tests/server/cloud-saves.e2e.ys",
    "tests/server/auth.e2e.ys",
    "tests/server/registry.e2e.ys",
    "tests/server/cart-shelf.e2e.ys",
    "tests/server/docs-colours.e2e.ys",
    "tests/server/quick-match.e2e.ys",
    "tests/server/live-board.e2e.ys",
    "crates/gay-server/tests/actors.e2e.ys",
    "tests/server/relay.e2e.ys",
    "tests/server/relay-inputs.e2e.ys",
    "tests/server/share-relay.e2e.ys",
    "tests/server/creation-links.e2e.ys",
    "tests/server/admin.e2e.ys",
    "tests/server/admin-passkeys.e2e.ys",
    "tests/server/shelf-authors.e2e.ys",
    "tests/server/players.e2e.ys",
    "tests/server/cloud-save.e2e.ys",
    "tests/server/reports.e2e.ys",
    "tests/server/github-sign-in.e2e.ys",
    "tests/server/level-hub.e2e.ys",
];

/// The apps' tests on both targets, the website's export (every link between the docs),
/// and the e2e tests against a running gay-server, with wrangler (on PATH or in WRANGLER)
/// also as a Cloudflare Worker. In YS: the leaderboard's 42 HTTP checks, the cloud-saves
/// flows, signing in with the fake GitHub, a package registry with gay pkg, a cartridge
/// shelf, the website's code colours, the quick-match queue, channels over real streams,
/// actors and the game relay over WebSockets, the share relay with a fake Discord, works
/// shared by a link, the operator's page, and level-hub, github-sign-in and
/// the operator's passkeys in a browser (chromedriver). In
/// JavaScript: the website's docs search on its wasm module, the merge queue with a fake
/// GitHub, and every kind of ask.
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
    // Its API reference (/doc/) comes from `gay doc`; without the engine built, the page says so.
    if Path::new("target/release/gay").exists() {
        log.line("== website: API reference");
        ok &= log.run_quiet(&mut cmd(&["scripts/website-api.sh"]));
    }
    log.line("== website: export");
    ok &= log.run_quiet(&mut cmd(&["target/release/gay-server", "export", "website", "--out", "out/website", "--strict-anchors"]));
    for script in YS_E2E {
        log.line(&format!("== {script}"));
        ok &= log.run(&mut cmd(&["target/release/gay", "script", script]));
    }
    if has("node") {
        let server = "target/release/gay-server";
        let e2e: &[(&str, &[(&str, &str)])] = &[
            ("tests/server/docs-search.e2e.mjs", &[]),
            ("tests/server/gaytekeeper.e2e.mjs", &[("GAY_SERVER", server)]),
            ("crates/gay-server/workers/e2e.mjs", &[]),
        ];
        for (script, env) in e2e {
            log.line(&format!("== {script}"));
            ok &= log.run(cmd(&["node", script]).envs(env.iter().copied()));
        }
    } else {
        log.line("SKIP node: no node: the JavaScript e2e scripts against gay-server");
        ok &= crate::skips::may_skip("node");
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
        cmd(&["target/release/gay", "script", "tests/server/server-leaderboard.e2e.ys"]).env("LEADERBOARD_DIR", "out/leaderboard-worker"),
    )
}

/// One examples/server/relay on a free port, stopped when dropped.
struct Relay {
    child: std::process::Child,
    url: String,
    /// The folder its database is in, removed with it.
    temp: std::path::PathBuf,
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.temp);
    }
}

fn start_relay(env: &[(&str, &str)]) -> Result<Relay, String> {
    let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
    let temp = std::env::temp_dir().join(format!("gay-relay-check-{port}"));
    std::fs::create_dir_all(&temp).map_err(|e| format!("making {}: {e}", temp.display()))?;
    let child = std::process::Command::new("target/release/gay-server")
        .args(["run", "examples/server/relay", "--host", "127.0.0.1", "--port", &port.to_string(), "--quiet", "--db"])
        .arg(temp.join("relay.sqlite"))
        .envs(env.iter().copied())
        .stdout(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("starting the relay: {e}"))?;
    let relay = Relay { child, url: format!("ws://127.0.0.1:{port}"), temp };
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Ok(relay);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err("the relay didn't start".into())
}

/// The engine's relay checks (crates/gay/src/network/net.rs, `external_relay*`) against
/// examples/server/relay on gay-server: the protocol, WebTransport, and accounts (on a
/// second relay with a JWT key). `profile` is the Rust tests' (their build is reused).
pub fn relay_conformance(log: &mut Log, profile: &[&str]) -> bool {
    let test = |url: &str, filters: &[&str], env: &[(&str, &str)]| {
        let mut c = cmd(&["cargo", "test"]);
        // One at a time: together they pass the relay's limit on connections from one address.
        c.args(profile).args(["--workspace", "--features", "gay-ys/cli", "--bins", "--", "--ignored", "--exact", "--test-threads=1"]);
        c.args(filters.iter().map(|f| format!("network::net::tests::{f}")));
        c.env("GAY_RELAY_URL", url).envs(env.iter().copied());
        c
    };
    let open = match start_relay(&[("RELAY_TOKEN", ""), ("JWT_KEY", "")]) {
        Ok(r) => r,
        Err(e) => {
            log.line(&e);
            return false;
        }
    };
    let mut ok = log.run(&mut test(&open.url, &["external_relay_follows_the_protocol", "external_relay_webtransport"], &[]));
    drop(open);
    let key = "hs256:the-relay-check-secret-is-long-enough";
    match start_relay(&[("RELAY_TOKEN", ""), ("JWT_KEY", key)]) {
        Ok(accounts) => ok &= log.run(&mut test(&accounts.url, &["external_relay_accounts"], &[("GAY_JWT_KEY", key)])),
        Err(e) => {
            log.line(&e);
            ok = false;
        }
    }
    ok
}
